//! One replaceable pending job and one result; no polling or filesystem access on the UI thread.
use super::online::{Ask, Online};
use reborn_core::{
    lyrics::{self, Key},
    Track,
};
use reborn_ui::lyrics::{Prepared, State};
use std::{
    fs::File,
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
};

struct Job {
    key: Key,
    track: Track,
    music: PathBuf,
    ask: Ask,
    revision: u64,
}
#[derive(Default)]
struct Inbox {
    job: Option<Job>,
    reply: Option<(Key, State)>,
    running: bool,
    closed: bool,
}
pub(super) struct Worker {
    inbox: Arc<(Mutex<Inbox>, Condvar)>,
    revision: Arc<AtomicU64>,
}
impl Worker {
    pub fn spawn(mut online: Online) -> std::io::Result<Self> {
        Self::spawn_using(move |job, revision| load(job, revision, &mut online))
    }
    fn spawn_using(
        mut load: impl FnMut(&Job, &AtomicU64) -> State + Send + 'static,
    ) -> std::io::Result<Self> {
        let inbox = Arc::new((Mutex::new(Inbox::default()), Condvar::new()));
        let revision = Arc::new(AtomicU64::new(0));
        let (state, epoch) = (inbox.clone(), revision.clone());
        thread::Builder::new()
            .name("lyrics-reader".into())
            .spawn(move || loop {
                let job = {
                    let Ok(mut guard) = state.0.lock() else {
                        return;
                    };
                    while guard.job.is_none() && !guard.closed {
                        let Ok(next) = state.1.wait(guard) else {
                            return;
                        };
                        guard = next;
                    }
                    if guard.closed {
                        return;
                    }
                    guard.running = true;
                    guard.job.take()
                };
                let Some(job) = job else {
                    continue;
                };
                let result = load(&job, &epoch);
                let Ok(mut guard) = state.0.lock() else {
                    return;
                };
                guard.running = false;
                if epoch.load(Ordering::Acquire) == job.revision && !guard.closed {
                    guard.reply = Some((job.key, result));
                }
            })?;
        Ok(Self { inbox, revision })
    }
    pub fn request(&mut self, key: Key, track: Track, music: PathBuf, ask: Ask) -> bool {
        let Ok(mut guard) = self.inbox.0.try_lock() else {
            return false;
        };
        let revision = self.revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        guard.job = Some(Job {
            key,
            track,
            music,
            ask,
            revision,
        });
        guard.reply = None;
        self.inbox.1.notify_one();
        true
    }
    pub fn stop(&mut self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut guard) = self.inbox.0.try_lock() {
            guard.job = None;
            guard.reply = None;
        }
    }
    pub fn reply(&mut self) -> Option<(Key, State)> {
        self.inbox.0.try_lock().ok()?.reply.take()
    }
    pub fn quiesce(&mut self) -> bool {
        self.stop();
        self.inbox
            .0
            .try_lock()
            .is_ok_and(|guard| !guard.running && guard.job.is_none())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut guard) = self.inbox.0.lock() {
            guard.closed = true;
            guard.job = None;
        }
        self.inbox.1.notify_one();
    }
}

fn load(job: &Job, revision: &AtomicU64, online: &mut Online) -> State {
    let cancelled = || revision.load(Ordering::Acquire) != job.revision;
    if cancelled() {
        return State::Missing;
    }
    let own = read(job, revision);
    if cancelled() {
        return State::Missing;
    }
    let unusable = match own {
        Ok(document) if !document.lines.is_empty() => {
            return State::Ready(Arc::new(Prepared::new(document)));
        }
        Ok(_) => None,
        Err(Unread::Text(why)) => Some(why),
        Err(Unread::Song(why)) => return State::Failed(why),
    };
    let found = online.find(&job.track, job.ask, &cancelled);
    match (unusable, &found) {
        (None, _) | (_, State::Ready(_) | State::Instrumental) => found,
        (Some(why), _) => State::Failed(why),
    }
}

/// Why there are no lyrics of the song's own.
enum Unread {
    /// The song is not what it was, or its storage.
    Song(String),
    /// Its lyrics cannot be used; others may.
    Text(String),
}
impl From<String> for Unread {
    fn from(why: String) -> Self {
        Self::Text(why)
    }
}
impl From<lyrics::Error> for Unread {
    fn from(why: lyrics::Error) -> Self {
        Self::Text(why.message().into())
    }
}

/// The lyrics beside the song or in its tags; without lines if there are none.
fn read(job: &Job, revision: &AtomicU64) -> Result<lyrics::Lyrics, Unread> {
    let source =
        reborn_platform::storage::pin_track(&job.track, &job.music).map_err(Unread::Song)?;
    if !source.matches_revision(job.track.size, job.track.mtime) {
        let why = "Song changed. Reopen Lyrics after the library updates.";
        return Err(Unread::Song(why.into()));
    }
    // Without times it is still the listener's own text, and comes before anything online.
    let beside = beside(job, &source, revision);
    if !source.is_current() {
        return Err(Unread::Song("Storage changed while reading lyrics".into()));
    }
    if beside.as_ref().is_ok_and(|own| !own.lines.is_empty()) {
        return beside;
    }
    // No .lrc beside it that says anything: the lyrics in the song's own tags, if any. A file
    // whose tags cannot be read just has no lyrics to show.
    let tagged = match reborn_media::embedded_lyrics(source.path(), lyrics::MAX_BYTES) {
        Err(e) if e == "too_large" => Err(lyrics::Error::TooLarge.into()),
        Ok(Some(bytes)) => lyrics::parse_tag(&bytes).map_err(Unread::from),
        Err(_) | Ok(None) => return beside,
    };
    match (&beside, &tagged) {
        (Err(_), Ok(own)) if own.lines.is_empty() => beside,
        (Err(_), Err(_)) => beside,
        _ => tagged,
    }
}

/// The text of the `.lrc` file beside the song, as whatever program wrote it.
fn beside(
    job: &Job,
    source: &reborn_platform::storage::PinnedTrack,
    revision: &AtomicU64,
) -> Result<lyrics::Lyrics, Unread> {
    let mut sidecar = None;
    for extension in ["lrc", "LRC"] {
        let path = job.track.path.with_extension(extension);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| "Invalid lyrics filename".to_owned())?;
        match std::fs::metadata(source.sidecar_directory().join(name)) {
            Ok(meta) if meta.is_file() => {
                sidecar = Some(source.open_sidecar(name)?);
                break;
            }
            Ok(_) => return Err("Lyrics must be a regular local file".to_owned().into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string().into()),
        }
    }
    let Some(sidecar) = sidecar else {
        return Ok(lyrics::Lyrics::default());
    };
    let mut file = File::open(sidecar.path()).map_err(|e| e.to_string())?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    if length > lyrics::MAX_BYTES as u64 {
        return Err(lyrics::Error::TooLarge.into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length as usize)
        .map_err(|_| "Not enough memory for lyrics".to_owned())?;
    let mut chunk = [0u8; 8192];
    while bytes.len() <= lyrics::MAX_BYTES {
        if revision.load(Ordering::Acquire) != job.revision {
            return Ok(lyrics::Lyrics::default());
        }
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    let (text, _) = reborn_platform::playlists::decode(&bytes);
    Ok(lyrics::parse_tag(text.as_bytes())?)
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
