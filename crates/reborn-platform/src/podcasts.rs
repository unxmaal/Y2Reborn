//! Fetching podcast feeds and episodes with curl. An address may carry a secret and may lead
//! anywhere: it goes to curl on its standard input, stands in no error, and every redirect is
//! checked (`reach`) before it is followed.
use crate::reach::{config, curl, Trail, MAX_HOPS};
pub use crate::reach::{host, Net};
use reborn_core::subscriptions::Download;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex, PoisonError};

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
    /// The seconds it may take in all; 0: as long as something comes.
    pub within: u32,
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

/// Fetch `wanted` into `body`, telling `progress` the bytes so far.
pub fn fetch(
    net: Net,
    wanted: &Wanted,
    mut body: Body,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<Got, Failure> {
    let mut url = wanted.url.to_owned();
    let mut trail = Trail::new(wanted.typed);
    for _ in 0..=MAX_HOPS {
        let to = trail.step(net.at_home, &net.look_up, &url)?;
        body.restart().map_err(|_| Failure::Storage)?;
        let mut command = curl(net);
        settings(&mut command, wanted);
        let answer = ask(
            command,
            &config(&url, &to, wanted.etag)?,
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
                    home: to.home,
                })
            }
            304 if !wanted.etag.is_empty() => {
                body.restart().map_err(|_| Failure::Storage)?;
                return Ok(Got {
                    unchanged: true,
                    etag: wanted.etag.to_owned(),
                    bytes: 0,
                    home: to.home,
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

fn settings(command: &mut Command, wanted: &Wanted) {
    let answer = "%{stderr}%{http_code}\\n%header{etag}\\n%{redirect_url}\\n";
    command.args(["--fail", "--write-out", answer]);
    if wanted.within > 0 {
        command.args(["--max-time", &wanted.within.to_string()]);
    }
    if wanted.episode {
        command
            .args(["--speed-limit", "500", "--speed-time", "30"])
            .args(["--max-filesize", &wanted.most.to_string()]);
    } else {
        command.arg("--compressed");
    }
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
pub(crate) mod tests;
