//! The little HTTP that Wi-Fi Share speaks: one request a connection, a body with a stated length.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HEAD_LIMIT: usize = 16 * 1024;
/// A browser sends its request at once; whoever is silent this long gives up the place.
const HEAD_TIME: Duration = Duration::from_secs(4);
/// A body whose next bytes take longer than this is given up.
const IDLE: Duration = Duration::from_secs(30);

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    /// Bytes of body that follow the head.
    pub length: u64,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }
    pub fn param(&self, name: &str) -> &str {
        let found = self.query.iter().find(|(n, _)| n == name);
        found.map_or("", |(_, value)| value.as_str())
    }
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie")?.split(';').find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
    }
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// `%41` and `+` as a browser writes them in a query.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                at += 1;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query(text: &str) -> Vec<(String, String)> {
    let pairs = text.split('&').filter(|pair| !pair.is_empty());
    pairs
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name), decode(value))
        })
        .collect()
}

/// One line of the head, within what is left of its size and time.
fn line(stream: &mut BufReader<TcpStream>, left: &mut usize, until: Instant) -> io::Result<String> {
    let mut line = vec![];
    loop {
        let wait = until.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            return Err(bad("head too slow"));
        }
        stream.get_ref().set_read_timeout(Some(wait))?;
        let ready = stream.fill_buf()?;
        let end = ready.iter().position(|b| *b == b'\n');
        let taken = end.map_or(ready.len(), |at| at + 1);
        *left = left
            .checked_sub(taken)
            .ok_or_else(|| bad("head too long"))?;
        line.extend_from_slice(&ready[..taken]);
        stream.consume(taken);
        if end.is_some() || taken == 0 {
            return String::from_utf8(line).map_err(|_| bad("head is not text"));
        }
    }
}

/// The head of one request. A body sent in chunks is refused: browsers send files with a length.
pub fn read(stream: &mut BufReader<TcpStream>) -> io::Result<Request> {
    let (mut left, until) = (HEAD_LIMIT, Instant::now() + HEAD_TIME);
    let first = line(stream, &mut left, until)?;
    let mut parts = first.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err(bad("request line"));
    };
    let (path, rest) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method: method.to_owned(),
        path: decode(path),
        query: query(rest),
        headers: vec![],
        length: 0,
    };
    loop {
        let header = line(stream, &mut left, until)?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            request
                .headers
                .push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
    if request.header("transfer-encoding").is_some() {
        return Err(bad("chunked body"));
    }
    let length = request.header("content-length").map(str::parse);
    request.length = length.transpose().map_err(|_| bad("length"))?.unwrap_or(0);
    Ok(request)
}

/// The body of one request: it ends when the sharing does, or when nothing more comes.
pub struct Body<'a> {
    stream: BufReader<TcpStream>,
    left: u64,
    stop: &'a AtomicBool,
}

impl<'a> Body<'a> {
    pub fn new(stream: BufReader<TcpStream>, left: u64, stop: &'a AtomicBool) -> io::Result<Self> {
        let look = Duration::from_millis(500);
        stream.get_ref().set_read_timeout(Some(look))?;
        Ok(Self { stream, left, stop })
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    fn next(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        use io::ErrorKind::{ConnectionAborted, Interrupted, TimedOut, WouldBlock};
        let began = Instant::now();
        loop {
            if self.stopped() {
                return Err(ConnectionAborted.into());
            }
            match self.stream.read(buffer) {
                Err(error) if matches!(error.kind(), WouldBlock | TimedOut | Interrupted) => {
                    if began.elapsed() >= IDLE {
                        return Err(error);
                    }
                }
                other => return other,
            }
        }
    }
    /// Read and drop what is left, so the answer reaches a browser that is still sending.
    pub fn drain(&mut self) {
        let _ = io::copy(self, &mut io::sink());
    }
    /// The same for someone who has not entered the code: not much of it, and not for long.
    pub fn drain_stranger(&mut self) {
        let (mut buffer, until) = (vec![0; 64 * 1024], Instant::now() + IDLE);
        self.left = self.left.min(64 << 20);
        while Instant::now() < until && matches!(self.read(&mut buffer), Ok(1..)) {}
    }
}

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let want = self.left.min(buffer.len() as u64) as usize;
        if want == 0 {
            return Ok(0);
        }
        let got = self.next(&mut buffer[..want]);
        // Nothing follows a failure or an early end.
        self.left = match got {
            Ok(1..) => self.left - *got.as_ref().unwrap_or(&0) as u64,
            _ => 0,
        };
        got
    }
}

pub fn head(status: &str, kind: &str, length: u64, extra: &[String]) -> String {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n"
    );
    for line in extra {
        head.push_str(line);
        head.push_str("\r\n");
    }
    head + "\r\n"
}

pub fn answer(out: &mut TcpStream, status: &str, kind: &str, body: &[u8], extra: &[String]) {
    let head = head(status, kind, body.len() as u64, extra);
    let _ = out
        .write_all(head.as_bytes())
        .and_then(|()| out.write_all(body));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_decode_as_a_browser_writes_them() {
        let q = query("root=sd&path=%2FMy%20Music%2FBj%C3%B6rk+1&flag");
        assert_eq!(q[0], ("root".into(), "sd".into()));
        assert_eq!(q[1], ("path".into(), "/My Music/Björk 1".into()));
        assert_eq!(q[2], ("flag".into(), String::new()));
        assert_eq!(decode("100%"), "100%");
    }
}
