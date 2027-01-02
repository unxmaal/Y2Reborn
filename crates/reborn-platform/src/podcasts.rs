//! Fetching podcast feeds and episodes with curl. An address may carry a secret and may lead
//! anywhere: it goes to curl on its standard input, stands in no error, and every redirect is
//! checked here before it is followed.
use reborn_core::{feed::web_address, subscriptions::Download};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

const MAX_HOPS: usize = 5;

/// Why nothing came. It never holds the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    BadAddress,
    /// An address in the home network that the owner did not type.
    Home,
    /// From https to http.
    Unprotected,
    TooManyHops,
    NotFound,
    NoAnswer,
    Certificate,
    Refused(u16),
    TooBig,
    CutOff,
    Cancelled,
    /// It could not be written.
    Storage,
    /// The storage came down to what always stays free.
    Full,
    /// Neither a feed, nor a sound file.
    NoFeed,
    NoSound,
    /// A file of this name is there already, and the player did not write it.
    Exists,
    NoCurl,
}
impl Failure {
    /// For the screen. `clock` says whether the date can be right: with a wrong one no certificate holds.
    pub fn text(self, clock: bool) -> &'static str {
        match self {
            Self::BadAddress => "This isn't a web address.",
            Self::Home => "It leads into your own network. The player doesn't follow that.",
            Self::Unprotected => {
                "It leads to an unprotected address. The player doesn't follow that."
            }
            Self::TooManyHops => "The server keeps sending the player elsewhere.",
            Self::NotFound => "Couldn't find the server. Check Wi-Fi.",
            Self::NoAnswer => "The server didn't answer.",
            Self::Certificate if !clock => {
                "The player's date is wrong, so it can't check the server. Set the date first."
            }
            Self::Certificate => "The server's certificate isn't trusted.",
            Self::Refused(401 | 403) => "The server refused: this feed may need a new address.",
            Self::Refused(404 | 410) => "It isn't there any more.",
            Self::Refused(_) => "The server refused the request.",
            Self::TooBig => "It is too big.",
            Self::CutOff => "The connection was lost.",
            Self::Cancelled => "Cancelled.",
            Self::Storage => "It couldn't be saved.",
            Self::Full => "Not enough space. Delete some episodes first.",
            Self::NoFeed => "There is no podcast at this address.",
            Self::NoSound => "The server sent something that isn't a sound file.",
            Self::Exists => "A file with this name is there already.",
            Self::NoCurl => "The network tool is missing.",
        }
    }
}

/// Where the bytes go; a redirect's own page is thrown away again.
pub enum Body<'a> {
    Memory(&'a mut Vec<u8>),
    File(&'a mut File),
}
impl Body<'_> {
    fn restart(&mut self) -> io::Result<()> {
        match self {
            Self::Memory(bytes) => bytes.clear(),
            Self::File(file) => {
                file.set_len(0)?;
                file.rewind()?;
            }
        }
        Ok(())
    }
    fn add(&mut self, part: &[u8]) -> io::Result<()> {
        match self {
            Self::Memory(bytes) => bytes.extend_from_slice(part),
            Self::File(file) => file.write_all(part)?,
        }
        Ok(())
    }
}

/// Ends a fetch from another thread.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<(bool, Option<Child>)>>);
impl Cancel {
    fn inner(&self) -> std::sync::MutexGuard<'_, (bool, Option<Child>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn cancel(&self) {
        let mut inner = self.inner();
        inner.0 = true;
        if let Some(child) = &mut inner.1 {
            let _ = child.kill();
        }
    }
    pub fn cancelled(&self) -> bool {
        self.inner().0
    }
}

pub struct Wanted<'a> {
    pub url: &'a str,
    /// The host the owner typed: only this one may be in the home network.
    pub typed: Option<&'a str>,
    /// What the server called the last version.
    pub etag: &'a str,
    pub most: u64,
    /// All of it or nothing, however long it takes. Else a feed: its first `most` bytes do.
    pub episode: bool,
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Got {
    /// The version asked about is still the newest: there is no body.
    pub unchanged: bool,
    pub etag: String,
    pub bytes: u64,
    /// It came from the home network.
    pub home: bool,
}

/// How names are looked up, which addresses are at home, and curl; replaced in tests.
#[derive(Clone, Copy)]
pub struct Net {
    pub look_up: fn(&str, u16) -> Result<Vec<IpAddr>, Failure>,
    pub at_home: fn(IpAddr) -> bool,
    pub curl: Option<&'static str>,
}
impl Default for Net {
    fn default() -> Self {
        Self {
            look_up,
            at_home,
            curl: None,
        }
    }
}
fn look_up(host: &str, port: u16) -> Result<Vec<IpAddr>, Failure> {
    let host = host.trim_matches(['[', ']']);
    let found = (host, port).to_socket_addrs();
    Ok(found
        .map_err(|_| Failure::NotFound)?
        .map(|a| a.ip())
        .collect())
}

/// Every address that is not one of the open internet: private, this device, the local link,
/// a provider's inner network, multicast, reserved, and all of it wrapped in IPv6.
pub fn at_home(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            matches!(a, 0 | 10 | 127 | 224..=255)
                || (a, b) == (169, 254)
                || (a, b) == (192, 168)
                || (a, b, c) == (192, 0, 0)
                || a == 172 && (16..32).contains(&b)
                || a == 100 && (64..128).contains(&b)
                || a == 198 && (18..20).contains(&b)
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            let inner = |high: u16, low: u16| {
                let [a, b] = high.to_be_bytes();
                let [c, d] = low.to_be_bytes();
                at_home(IpAddr::V4(Ipv4Addr::new(a, b, c, d)))
            };
            match s {
                [0, 0, 0, 0, 0, 0xffff, h, l] | [0x64, 0xff9b, 0, 0, 0, 0, h, l] => inner(h, l),
                [0x2002, h, l, ..] => inner(h, l),
                // Only 2000::/3 is given out; Teredo hides an address of its own.
                [0x2001, 0, ..] => true,
                _ => s[0] & 0xe000 != 0x2000,
            }
        }
    }
}

/// The parts of an address that decide where it leads. Anything curl could read otherwise is refused.
#[derive(Debug, PartialEq, Eq)]
struct Target {
    secure: bool,
    host: String,
    port: u16,
}
fn target(url: &str) -> Option<Target> {
    if !web_address(url) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let secure = scheme.eq_ignore_ascii_case("https");
    let authority = rest.split(['/', '?', '#']).next()?;
    let place = authority.rsplit_once('@').map_or(authority, |(_, p)| p);
    let (host, port) = if place.starts_with('[') {
        let end = place.find(']')? + 1;
        let (host, port) = place.split_at(end);
        host[1..end - 1].parse::<Ipv6Addr>().ok()?;
        (
            host,
            port.strip_prefix(':').or(port.is_empty().then_some("")),
        )
    } else {
        let (host, port) = place.split_once(':').unwrap_or((place, ""));
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
        if host.is_empty() || host.starts_with('-') || !host.bytes().all(plain) {
            return None;
        }
        (host, Some(port))
    };
    let port = match port? {
        "" if secure => 443,
        "" => 80,
        port => port.parse().ok().filter(|&p| p != 0)?,
    };
    // A backslash or a second @ is where readers of addresses disagree.
    if authority.contains('\\') || authority.matches('@').count() > 1 {
        return None;
    }
    Some(Target {
        secure,
        host: host.to_ascii_lowercase(),
        port,
    })
}
/// The host of an address, as `Wanted::typed` takes it.
pub fn host(url: &str) -> Option<String> {
    target(url).map(|t| t.host)
}

/// Fetch `wanted` into `body`, telling `progress` the bytes so far.
pub fn fetch(
    net: Net,
    wanted: &Wanted,
    mut body: Body,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<Got, Failure> {
    let mut url = wanted.url.to_owned();
    let mut secure = false;
    // Once out in the internet nothing leads back home.
    let mut outside = false;
    for _ in 0..=MAX_HOPS {
        let to = target(&url).ok_or(Failure::BadAddress)?;
        if secure && !to.secure {
            return Err(Failure::Unprotected);
        }
        secure = to.secure;
        let found = (net.look_up)(&to.host, to.port)?;
        let typed = wanted.typed == Some(to.host.as_str()) && !outside;
        let allowed = |ip: &&IpAddr| typed || !(net.at_home)(**ip);
        let mut good: Vec<&IpAddr> = found.iter().filter(allowed).collect();
        good.sort_by_key(|ip| ip.is_ipv6());
        let Some(&&ip) = good.first() else {
            return Err(if found.is_empty() {
                Failure::NotFound
            } else {
                Failure::Home
            });
        };
        let home = (net.at_home)(ip);
        outside |= !home;
        body.restart().map_err(|_| Failure::Storage)?;
        let mut command = Command::new(net.curl.map_or_else(crate::radio::curl, str::to_owned));
        let to = SocketAddr::new(ip, to.port);
        settings(&mut command, wanted);
        let answer = ask(
            command,
            &config(&url, to, wanted.etag)?,
            wanted,
            &mut body,
            cancel,
            progress,
        )?;
        match answer.code {
            200 => {
                return Ok(Got {
                    unchanged: false,
                    etag: answer.etag,
                    bytes: answer.bytes,
                    home,
                })
            }
            304 if !wanted.etag.is_empty() => {
                body.restart().map_err(|_| Failure::Storage)?;
                return Ok(Got {
                    unchanged: true,
                    etag: wanted.etag.to_owned(),
                    bytes: 0,
                    home,
                });
            }
            301 | 302 | 303 | 307 | 308 if !answer.next.is_empty() => url = answer.next,
            code => return Err(Failure::Refused(code)),
        }
    }
    Err(Failure::TooManyHops)
}

struct Answer {
    code: u16,
    etag: String,
    next: String,
    bytes: u64,
}

/// A line of curl's own configuration. A value with a control character could become a second line.
fn setting(out: &mut String, name: &str, value: &str) -> Result<(), Failure> {
    if value.contains(char::is_control) {
        return Err(Failure::BadAddress);
    }
    let value = value.replace('\\', "\\\\").replace('"', "\\\"");
    out.push_str(&format!("{name} = \"{value}\"\n"));
    Ok(())
}

/// What must not stand in the list of processes.
fn config(url: &str, to: SocketAddr, etag: &str) -> Result<String, Failure> {
    let mut config = String::new();
    setting(&mut config, "url", url)?;
    // Whatever the name says now: the address that was checked.
    setting(&mut config, "connect-to", &format!("::{to}"))?;
    if !etag.is_empty() {
        setting(&mut config, "header", &format!("If-None-Match: {etag}"))?;
    }
    Ok(config)
}

fn settings(command: &mut Command, wanted: &Wanted) {
    let answer = "%{stderr}%{http_code}\\n%header{etag}\\n%{redirect_url}\\n";
    command
        .args(["-q", "--silent", "--globoff", "--fail", "--noproxy", "*"])
        .args(["--proto", "=http,https", "--connect-timeout", "10"])
        .args(["--user-agent", crate::radio::USER_AGENT])
        .args(["--write-out", answer]);
    if wanted.episode {
        command
            .args(["--speed-limit", "500", "--speed-time", "30"])
            .args(["--max-filesize", &wanted.most.to_string()]);
    } else {
        command.args(["--max-time", "60", "--compressed"]);
    }
    command
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
}

/// One request to one address, without following anything.
fn ask(
    mut command: Command,
    config: &str,
    wanted: &Wanted,
    body: &mut Body,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<Answer, Failure> {
    let (mut out, mut told) = {
        let mut inner = cancel.inner();
        if inner.0 {
            return Err(Failure::Cancelled);
        }
        let mut child = command.spawn().map_err(|_| Failure::NoCurl)?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        inner.1 = Some(child);
        let (Some(mut stdin), Some(out), Some(told)) = pipes else {
            return Err(Failure::NoCurl);
        };
        // Smaller than a pipe holds; curl gone already shows in its status.
        let _ = stdin.write_all(config.as_bytes());
        (out, told)
    };
    let read = pour(&mut out, wanted.most, body, progress);
    // Curl still says what the server answered when nobody takes the rest.
    drop(out);
    let mut text = String::new();
    let _ = told.by_ref().take(64 * 1024).read_to_string(&mut text);
    drop(told);
    let (stopped, child) = {
        let mut inner = cancel.inner();
        (inner.0, inner.1.take())
    };
    let status = child.and_then(|mut child| child.wait().ok());
    if stopped {
        return Err(Failure::Cancelled);
    }
    let (bytes, cut) = match read {
        Err(Failure::TooBig) if !wanted.episode => (wanted.most, true),
        read => (read?, false),
    };
    let mut lines = text.lines().map(str::trim);
    let mut line = || lines.next().unwrap_or("").to_owned();
    let (code, etag, next) = (line().parse().unwrap_or(0), line(), line());
    match status.and_then(|s| s.code()) {
        Some(0) => {}
        Some(23) if cut => {}
        Some(6) => return Err(Failure::NotFound),
        Some(7) => return Err(Failure::NoAnswer),
        Some(22) => return Err(Failure::Refused(code)),
        Some(28) if bytes == 0 => return Err(Failure::NoAnswer),
        Some(35 | 51 | 58 | 60 | 77 | 83 | 90 | 91) => return Err(Failure::Certificate),
        Some(63) => return Err(Failure::TooBig),
        _ => return Err(Failure::CutOff),
    }
    let etag = if etag.len() <= 200 {
        etag
    } else {
        String::new()
    };
    Ok(Answer {
        code,
        etag,
        next,
        bytes,
    })
}

/// All of `from` into `body`, at most `most` bytes.
fn pour(
    from: &mut impl Read,
    most: u64,
    body: &mut Body,
    progress: &mut dyn FnMut(u64),
) -> Result<u64, Failure> {
    let mut buffer = vec![0; 64 * 1024];
    let mut bytes = 0;
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Failure::CutOff),
        };
        let room = most.saturating_sub(bytes).min(n as u64) as usize;
        body.add(&buffer[..room]).map_err(|_| Failure::Storage)?;
        if room < n {
            return Err(Failure::TooBig);
        }
        bytes += n as u64;
        progress(bytes);
    }
}

/// What an unfinished download is called: hidden, so the library never lists it.
const PART: &str = ".y2part";

/// Fetch an episode into `folder` as `name` and the ending its first bytes ask for.
pub fn save(
    net: Net,
    wanted: &Wanted,
    folder: &Path,
    name: &str,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<Download, Failure> {
    let storage = |_| Failure::Storage;
    std::fs::create_dir_all(folder).map_err(storage)?;
    // What a loss of power left; only one download runs at a time.
    for entry in std::fs::read_dir(folder).map_err(storage)?.flatten() {
        if entry.file_name().to_string_lossy().ends_with(PART) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let part = folder.join(format!(".{name}{PART}"));
    let saved = (|| {
        let mut options = File::options();
        let mut file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&part)
            .map_err(storage)?;
        let got = fetch(net, wanted, Body::File(&mut file), cancel, progress)?;
        let mut first = Vec::new();
        file.rewind().map_err(storage)?;
        (&file).take(64).read_to_end(&mut first).map_err(storage)?;
        let path = folder.join(format!(
            "{name}.{}",
            ending(&first).ok_or(Failure::NoSound)?
        ));
        if path.symlink_metadata().is_ok() {
            return Err(Failure::Exists);
        }
        file.sync_all().map_err(storage)?;
        std::fs::rename(&part, &path).map_err(storage)?;
        Ok(Download {
            path,
            bytes: got.bytes,
            ..Default::default()
        })
    })();
    if saved.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    saved
}

/// The storages there are now.
#[derive(Clone, Debug, Default)]
pub struct Here {
    pub inside: PathBuf,
    /// The card in the slot, and which one it is when that is known.
    pub card: Option<(PathBuf, Option<String>)>,
}
/// Whether the storage of a download is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// It is: a file that is missing was deleted.
    There,
    /// Another card, or none.
    Away,
    /// No card was noted: only the file itself can say that this is the one.
    Unsaid,
}
impl Here {
    pub fn whose(&self, file: &Download) -> Whose {
        if file.card.is_none() && file.path.starts_with(&self.inside) {
            return Whose::There;
        }
        match &self.card {
            Some((root, card)) if file.path.starts_with(root) => match (&file.card, card) {
                (None, _) => Whose::Unsaid,
                (noted, card) if noted == card => Whose::There,
                _ => Whose::Away,
            },
            _ if file.card.is_none() => Whose::Unsaid,
            _ => Whose::Away,
        }
    }
    /// Whether `file` is what the player wrote, on its own storage.
    pub fn has(&self, file: &Download) -> bool {
        self.whose(file) != Whose::Away && is_own(file)
    }
    /// Whether somebody deleted `file`. An empty storage was pulled just now.
    pub fn lacks(&self, file: &Download) -> bool {
        let root = match &self.card {
            Some((root, _)) if file.path.starts_with(root) => root,
            _ => &self.inside,
        };
        let missing = file.path.symlink_metadata();
        self.whose(file) == Whose::There
            && missing.is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            && std::fs::read_dir(root).is_ok_and(|mut d| d.next().is_some())
    }
}
fn is_own(file: &Download) -> bool {
    let now = file.path.symlink_metadata();
    now.is_ok_and(|now| now.is_file() && now.len() == file.bytes)
}

/// Delete `files` as far as they are still what the player wrote; which are gone or belong to
/// somebody else now, so all that need not be remembered.
pub fn delete(files: &[Download], here: &Here) -> Vec<PathBuf> {
    let settled = |file: &&Download| {
        if here.has(file) {
            return std::fs::remove_file(&file.path).is_ok();
        }
        let others = here.whose(file) == Whose::There && file.path.symlink_metadata().is_ok();
        others || here.lacks(file)
    };
    let settled = files.iter().filter(settled);
    settled.map(|file| file.path.clone()).collect()
}

/// The ending of a sound file's name, by its first bytes; `None` for anything else.
pub fn ending(first: &[u8]) -> Option<&'static str> {
    Some(match first {
        [b'I', b'D', b'3', ..] => "mp3",
        [b'O', b'g', b'g', b'S', ..] if first.windows(8).any(|w| w == b"OpusHead") => "opus",
        [b'O', b'g', b'g', b'S', ..] => "ogg",
        [b'f', b'L', b'a', b'C', ..] => "flac",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "m4a",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E', ..] => "wav",
        [0xff, b, ..] if b & 0xf6 == 0xf0 => "aac",
        [0xff, b, ..] if b & 0xe0 == 0xe0 && b & 0x06 != 0 => "mp3",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "podcasts_tests.rs"]
mod tests;
