//! What the photo pages need: a worker that lists the albums and has photos decoded in the helper
//! process, and the small pictures it keeps. It lives only while such a page is on the screen: an
//! app, another page and the dark end it, and with it the helper and its memory.
use crate::{artwork, Runtime};
use reborn_core::photos::{self, Album, Root};
use reborn_graphics::THUMB_SIZE;
use reborn_library::photo_helper::PhotoReader;
use reborn_media::{Photo, PhotoError, PhotoSize};
use reborn_observability::{Level, Observer};
use reborn_platform::storage;
use reborn_ui::photos::{Card, Shown, Wanted};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

const SCREEN: PhotoSize = PhotoSize::Within(480, 360);
/// The first to go: an update needs about 260 MB (80 MB twice while it is sealed, 96 in reserve).
const STAYS_FREE: u64 = 300 << 20;
/// How long the player waits for files on the card to be closed.
const LET_GO: Duration = Duration::from_millis(500);
/// 24 KB each.
const KEPT: usize = 3000;
const GO_AT_ONCE: usize = 300;
const LOOK_AT_CARD: Duration = Duration::from_secs(1);
const LOOK_AT_STORAGE: Duration = Duration::from_secs(60);
/// A few a pass, so that a burst never stalls a frame.
const UPLOADS: usize = 3;

pub(crate) trait Reader {
    fn read(
        &mut self,
        path: &Path,
        size: PhotoSize,
        stop: &AtomicBool,
    ) -> Result<Photo, PhotoError>;
}
impl Reader for PhotoReader {
    fn read(
        &mut self,
        path: &Path,
        size: PhotoSize,
        stop: &AtomicBool,
    ) -> Result<Photo, PhotoError> {
        PhotoReader::read(self, path, size, stop)
    }
}
type MakeReader = Arc<dyn Fn() -> Box<dyn Reader> + Send + Sync>;

fn free(path: &Path) -> Option<u64> {
    reborn_platform::free_bytes(path).ok()
}

/// Small pictures in a folder of their own, as the covers' are kept.
struct Kept {
    folder: PathBuf,
    count: Option<usize>,
    free: fn(&Path) -> Option<u64>,
}
impl Kept {
    fn file(&self, key: u64) -> PathBuf {
        self.folder.join(artwork::thumb_file(key))
    }
    fn load(&self, key: u64) -> Option<Vec<u8>> {
        let file = self.file(key);
        let bytes = fs::read(&file).ok()?;
        let whole = bytes.len() == artwork::CACHED_BYTES;
        whole.then(|| {
            artwork::touch(&file);
            artwork::decode_420(&bytes)
        })
    }
    fn store(&mut self, key: u64, rgba: &[u8]) {
        let above = self.folder.parent().unwrap_or(&self.folder);
        if short(above, self.free) {
            let _ = fs::remove_dir_all(&self.folder);
            self.count = None;
            return;
        }
        if fs::create_dir_all(&self.folder).is_err() {
            return;
        }
        let folder = &self.folder;
        let count = self
            .count
            .get_or_insert_with(|| artwork::count_cached(folder));
        if *count >= KEPT {
            // Clear Cache may have emptied it.
            *count = artwork::count_cached(folder);
        }
        if *count >= KEPT {
            *count -= artwork::evict(folder, GO_AT_ONCE).min(*count);
        }
        let file = folder.join(artwork::thumb_file(key));
        let new = file.with_extension("tmp");
        let written = fs::write(&new, artwork::encode_420(rgba));
        if written.and_then(|()| fs::rename(&new, &file)).is_ok() {
            *count += 1;
        } else {
            let _ = fs::remove_file(&new);
        }
    }
}
fn short(folder: &Path, free: fn(&Path) -> Option<u64>) -> bool {
    free(folder).is_none_or(|left| left < STAYS_FREE)
}

enum Reply {
    Albums(Vec<Album>),
    Thumb(u64, Result<Vec<u8>, PhotoError>),
    Photo(u64, Result<Photo, PhotoError>),
}
/// A photo's key, and whether it is for the whole screen.
type Job = (u64, bool);

#[derive(Default)]
struct Queue {
    list: Option<Vec<Root>>,
    wanted: Wanted,
    current: Option<Job>,
    /// Answered and not taken yet.
    unread: HashSet<Job>,
}
#[derive(Default)]
struct Link {
    queue: Mutex<Queue>,
    changed: Condvar,
    stop: AtomicBool,
}
impl Link {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Worker {
    roots: Vec<Root>,
    link: Arc<Link>,
    replies: Receiver<Reply>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.link.stop.store(true, Ordering::Relaxed);
        self.link.changed.notify_all();
    }
}
impl Worker {
    fn start(roots: Vec<Root>, make: MakeReader, kept: Kept, log: Observer) -> Option<Self> {
        let link = Arc::new(Link::default());
        link.lock().list = Some(roots.clone());
        let (tell, replies) = channel();
        let of = link.clone();
        let work = move || {
            reborn_platform::lower_thread_priority();
            let mut made = Made::default();
            let mut reader = make();
            run(&of, &tell, reader.as_mut(), kept, &mut made);
            drop(reader);
            made.log(&log);
        };
        let thread = std::thread::Builder::new().name("photos".into());
        thread.spawn(work).ok()?;
        Some(Self {
            roots,
            link,
            replies,
        })
    }
    fn want(&self, mut wanted: Wanted) {
        let mut queue = self.link.lock();
        let known = |job: Job| queue.current == Some(job) || queue.unread.contains(&job);
        wanted.photo = wanted.photo.filter(|(key, _)| !known((*key, true)));
        wanted.next = wanted.next.filter(|(key, _)| !known((*key, true)));
        wanted.thumbs.retain(|(key, _)| !known((*key, false)));
        let any = wanted != Wanted::default();
        queue.wanted = wanted;
        if any {
            self.link.changed.notify_all();
        }
    }
    fn reply(&self) -> Option<Reply> {
        let reply = self.replies.try_recv().ok()?;
        let job = match &reply {
            Reply::Albums(_) => None,
            Reply::Thumb(key, _) => Some((*key, false)),
            Reply::Photo(key, _) => Some((*key, true)),
        };
        if let Some(job) = job {
            self.link.lock().unread.remove(&job);
        }
        Some(reply)
    }
    /// Until its thread and the helper are gone, which closes the channel; not beyond `until`.
    fn end(self, until: Instant) -> bool {
        self.link.stop.store(true, Ordering::Relaxed);
        self.link.changed.notify_all();
        closed(&self.replies, until)
    }
    fn busy(&self) -> bool {
        let queue = self.link.lock();
        queue.list.is_some()
            || queue.current.is_some()
            || queue.wanted != Wanted::default()
            || !queue.unread.is_empty()
    }
}

fn closed<T>(from: &Receiver<T>, until: Instant) -> bool {
    loop {
        match from.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(_) => {}
            Err(end) => return end == RecvTimeoutError::Disconnected,
        }
    }
}

/// Looks whether there is any photo.
struct Look {
    roots: Vec<Root>,
    stop: Arc<AtomicBool>,
    found: Receiver<bool>,
}
impl Look {
    fn start(roots: Vec<Root>) -> Option<Self> {
        let (tell, found) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (heard, below) = (stop.clone(), roots.clone());
        let look = move || {
            reborn_platform::lower_thread_priority();
            let found = photos::any(&below, &heard);
            if !heard.load(Ordering::Relaxed) {
                let _ = tell.send(found);
            }
        };
        let thread = std::thread::Builder::new().name("photos-look".into());
        thread.spawn(look).ok()?;
        Some(Self { roots, stop, found })
    }
}
impl Drop for Look {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// For the log: no name, no path.
#[derive(Default)]
struct Made {
    thumbs: u32,
    from_cache: u32,
    photos: u32,
    failed: u32,
    thumb_ms: u128,
    photo_ms: u128,
    slowest_ms: u128,
}
impl Made {
    fn log(&self, log: &Observer) {
        let fields = json!({
            "thumbs": self.thumbs, "from_cache": self.from_cache, "photos": self.photos,
            "failed": self.failed, "thumb_ms": self.thumb_ms as u64,
            "photo_ms": self.photo_ms as u64, "slowest_ms": self.slowest_ms as u64,
        });
        log.emit(Level::Info, "photos", "reader_ended", "", None, fields);
    }
    fn count(&mut self, whole: bool, failed: bool, ms: u128) {
        let (count, sum) = match whole {
            true => (&mut self.photos, &mut self.photo_ms),
            false => (&mut self.thumbs, &mut self.thumb_ms),
        };
        *count += 1;
        *sum += ms;
        self.failed += u32::from(failed);
        self.slowest_ms = self.slowest_ms.max(ms);
    }
}

fn run(
    link: &Link,
    tell: &Sender<Reply>,
    reader: &mut dyn Reader,
    mut kept: Kept,
    made: &mut Made,
) {
    loop {
        let mut queue = link.lock();
        let (whole, key, path) = loop {
            if link.stop.load(Ordering::Relaxed) {
                return;
            }
            if let Some(roots) = queue.list.take() {
                drop(queue);
                let Some(albums) = photos::list(&roots, &link.stop) else {
                    return;
                };
                if tell.send(Reply::Albums(albums)).is_err() {
                    return;
                }
                queue = link.lock();
                continue;
            }
            let wanted = &mut queue.wanted;
            if let Some((key, path)) = wanted.photo.take() {
                break (true, key, path);
            }
            if !wanted.thumbs.is_empty() {
                let (key, path) = wanted.thumbs.remove(0);
                break (false, key, path);
            }
            if let Some((key, path)) = wanted.next.take() {
                break (true, key, path);
            }
            queue = link
                .changed
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        };
        queue.current = Some((key, whole));
        drop(queue);
        let started = Instant::now();
        let mut read = |size| {
            let read = reader.read(&path, size, &link.stop);
            made.count(whole, read.is_err(), started.elapsed().as_millis());
            read
        };
        let reply = if whole {
            Reply::Photo(key, read(SCREEN))
        } else if let Some(small) = kept.load(key) {
            made.from_cache += 1;
            Reply::Thumb(key, Ok(small))
        } else {
            let small = read(PhotoSize::Square(THUMB_SIZE as u16)).map(|p| p.rgba);
            if let Ok(rgba) = &small {
                kept.store(key, rgba);
            }
            Reply::Thumb(key, small)
        };
        if link.stop.load(Ordering::Relaxed) {
            return;
        }
        let mut queue = link.lock();
        queue.current = None;
        queue.unread.insert((key, whole));
        drop(queue);
        if tell.send(reply).is_err() {
            return;
        }
    }
}

/// The volumes and the last scan: photos may have come with any change of them.
type Seen = (Vec<Root>, Option<(u64, u64)>);

struct State {
    worker: Option<Worker>,
    make: MakeReader,
    free: fn(&Path) -> Option<u64>,
    seen: Option<Seen>,
    looking: Option<Look>,
    /// The platform was asked to take the card.
    leaving: bool,
    /// Seen last, and when.
    is_lent: (bool, Option<Instant>),
    /// Read before it was asked for.
    ready: Option<(u64, Photo)>,
    /// What came without a renderer.
    given: HashSet<u64>,
    storage: Option<Instant>,
    lent: fn() -> bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            worker: None,
            make: Arc::new(|| Box::new(PhotoReader::this_player())),
            free,
            seen: None,
            looking: None,
            leaving: false,
            is_lent: (false, None),
            ready: None,
            given: HashSet::new(),
            storage: None,
            lent: storage::sd_lent,
        }
    }
}
thread_local! {
    /// Beside the runtime, as the film player is.
    static STATE: RefCell<State> = RefCell::default();
}

/// A photo is on its way: the main loop looks for it sooner.
pub(crate) fn coming() -> bool {
    STATE.with_borrow(|s| s.worker.as_ref().is_some_and(Worker::busy))
}

impl Runtime {
    /// The platform is about to unmount the card: no file or folder on it stays open.
    pub(crate) fn photos_leave_card(&mut self) {
        let until = Instant::now() + LET_GO;
        let gone = STATE.with_borrow_mut(|state| {
            (state.leaving, state.seen) = (true, None);
            // Both hear it before one is waited for.
            let look = state.looking.take().inspect(|look| {
                look.stop.store(true, Ordering::Relaxed);
            });
            let worker = state.worker.take().is_none_or(|w| w.end(until));
            look.is_none_or(|look| closed(&look.found, until)) && worker
        });
        if !gone {
            let fields = json!({});
            self.log
                .emit(Level::Warn, "photos", "card_still_read", "", None, fields);
        }
    }
    /// Until the platform has answered.
    fn card_is_leaving(&self) -> bool {
        use reborn_core::PlatformTask::{SdDisk, SdRepair};
        matches!(self.model.platform.busy, Some(SdRepair | SdDisk(true)))
    }

    /// Pictures came or went without a change of the volumes.
    pub(crate) fn photos_changed(&mut self) {
        STATE.with_borrow_mut(|state| (state.looking, state.seen) = (None, None));
    }

    pub(crate) fn photos_tick(&mut self) {
        STATE.with_borrow_mut(|state| self.photos_with(state, Instant::now()));
    }

    fn photos_with(&mut self, state: &mut State, now: Instant) {
        state.leaving &= self.card_is_leaving();
        if !state.leaving {
            self.look_for_photos(state, now);
        }
        if self.ui.photos_tick(&mut self.model, now) {
            self.dirty.mark_render();
        }
        if std::mem::take(&mut self.ui.photos.unsaved) {
            self.dirty.mark_both();
        }
        if self.ui.photos.slideshow() {
            // As a film does.
            self.last_activity = now;
        }
        let here = self.ui.photos.drawn() && !self.model.screen_off && !self.sleep_prepared;
        if !here {
            state.worker = None;
            (state.ready, state.given) = (None, HashSet::new());
            return self.forget_photo();
        }
        if state.leaving {
            return;
        }
        let roots = self.photo_roots(state);
        let worker = state.worker.take().or_else(|| {
            let kept = Kept {
                folder: self.root.join("cache").join(FOLDER),
                count: None,
                free: state.free,
            };
            Worker::start(roots, state.make.clone(), kept, self.log.clone())
        });
        let Some(worker) = worker else {
            return;
        };
        for _ in 0..UPLOADS {
            match worker.reply() {
                Some(reply) => self.photo_came(state, reply),
                None => break,
            }
        }
        let mut wanted = self.ui.photos_wanted(&self.model);
        let shown = self.ui.photos.shown.map(|s| s.key);
        if let Some((key, photo)) = state.ready.take() {
            if wanted.photo.as_ref().is_some_and(|(k, _)| *k == key) {
                self.show_photo(key, &photo);
                wanted.photo = None;
            } else if wanted.next.as_ref().is_some_and(|(k, _)| *k == key) {
                wanted.next = None;
                state.ready = Some((key, photo));
            }
        }
        wanted.photo = wanted.photo.filter(|(key, _)| shown != Some(*key));
        wanted.thumbs.retain(|(key, _)| match &self.graphics {
            Some(renderer) => !renderer.thumb_resident(*key),
            None => !state.given.contains(key),
        });
        if !reborn_ui::photos::shows_one(&self.model) {
            self.forget_photo();
        }
        worker.want(wanted);
        state.worker = Some(worker);
    }

    fn photo_came(&mut self, state: &mut State, reply: Reply) {
        let failed = |e: PhotoError| (e != PhotoError::Stopped).then(|| e.message());
        match reply {
            Reply::Albums(albums) => self.ui.photos.found(albums),
            Reply::Thumb(key, Ok(rgba)) => {
                state.given.insert(key);
                if let Some(renderer) = &mut self.graphics {
                    if renderer.upload_thumb(key, &rgba).is_err() {
                        self.ui.photos.failed(key, PhotoError::NoReader.message());
                    }
                }
            }
            Reply::Photo(key, Ok(photo)) => {
                let wanted = self.ui.photos_wanted(&self.model);
                if wanted.photo.is_some_and(|(k, _)| k == key) {
                    self.show_photo(key, &photo);
                } else {
                    state.ready = Some((key, photo));
                }
            }
            Reply::Thumb(key, Err(e)) | Reply::Photo(key, Err(e)) => {
                if let Some(why) = failed(e) {
                    self.ui.photos.failed(key, why);
                }
            }
        }
        self.dirty.mark_render();
    }

    fn show_photo(&mut self, key: u64, photo: &Photo) {
        let (width, height) = (photo.width, photo.height);
        if let Some(renderer) = &mut self.graphics {
            if renderer.video(&photo.rgba, width, height).is_err() {
                return self.ui.photos.failed(key, PhotoError::NoReader.message());
            }
        }
        self.ui.photos.shown = Some(Shown { key, width, height });
        self.dirty.mark_render();
    }

    /// Its texture is the film's: not taken from one that plays.
    fn forget_photo(&mut self) {
        if self.ui.photos.shown.is_none() || self.ui.gliding() {
            return;
        }
        self.ui.photos.shown = None;
        if let Some(renderer) = self.graphics.as_mut().filter(|_| self.ui.video.width == 0) {
            renderer.forget_video();
        }
    }

    /// Whether there are photos, once for each change of the volumes and each scan.
    fn look_for_photos(&mut self, state: &mut State, now: Instant) {
        if state.storage.is_none_or(|at| now >= at + LOOK_AT_STORAGE) {
            state.storage = Some(now);
            free_storage(self.root.join("cache"), state.free);
        }
        if let Some(found) = state.looking.as_ref().and_then(|l| l.found.try_recv().ok()) {
            state.looking = None;
            self.photos_exist(found);
        }
        let scan = &self.model.library.last_scan;
        // Asked here, not of the list of volumes: the platform waits for the card.
        let ask = self.ui.photos.drawn() || state.looking.is_some() || state.is_lent.0;
        let due = state.is_lent.1.is_none_or(|at| now >= at + LOOK_AT_CARD);
        if ask && due {
            state.is_lent = ((state.lent)(), Some(now));
        }
        let roots = self.photo_roots(state);
        // They may read from a card that is gone, a scan or not.
        state.worker = state.worker.take().filter(|w| w.roots == roots);
        if state.looking.as_ref().is_some_and(|l| l.roots != roots) {
            (state.looking, state.seen) = (None, None);
        }
        let seen = (roots, scan.as_ref().map(|s| (s.discovered, s.elapsed_ms)));
        let card = seen.0.iter().any(|r| r.card);
        let same = state.seen.as_ref() == Some(&seen);
        let place = match (card, state.is_lent.0) {
            (true, _) => Card::In,
            (false, true) => Card::Lent,
            (false, false) => Card::Out,
        };
        if std::mem::replace(&mut self.ui.photos.card, place) != place {
            self.dirty.mark_render();
        }
        if !card {
            self.ui.photos.card_gone();
        }
        if self.model.library.scanning || same {
            return;
        }
        // The next one lists again.
        state.worker = None;
        self.dirty.mark_render();
        state.looking = Look::start(seen.0.clone());
        state.seen = Some(seen);
    }

    fn photo_roots(&self, state: &State) -> Vec<Root> {
        let mut roots = photos::roots(&self.model.sources);
        roots.retain(|r| !(r.card && state.is_lent.0));
        roots
    }

    /// Home gets its place, and the row chosen there stays chosen.
    fn photos_exist(&mut self, found: bool) {
        if !found || self.ui.photos.any {
            return;
        }
        let tracks = std::mem::take(&mut self.model.library.tracks);
        self.ui.photos_on_home(&mut self.model, &tracks);
        self.model.library.tracks = tracks;
        self.dirty.mark_render();
    }
}

pub(crate) const FOLDER: &str = "photos";

/// The small pictures go before anything else does without storage.
fn free_storage(cache: PathBuf, free: fn(&Path) -> Option<u64>) {
    let folder = cache.join(FOLDER);
    if folder.is_dir() && short(&cache, free) {
        let thread = std::thread::Builder::new().name("photos-free".into());
        let _ = thread.spawn(move || fs::remove_dir_all(folder));
    }
}

#[cfg(test)]
#[path = "main_tests/photos_tests.rs"]
mod tests;
