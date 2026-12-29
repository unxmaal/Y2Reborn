//! Copies of the listener's saved files, for one that is damaged later (y2r-ik3).
//!
//! `copies/` beside the files holds up to three of each, `NAME.NUMBER-WALL-UPTIME-BOOT`, written
//! after a save when the newest is a day old. They are files of their own, never links: damage
//! to the saved file must not reach them. A missing file was cleared, and its copies go with it.
use crate::{atomic_write, SESSION_MAX_BYTES};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Mutex, MutexGuard, OnceLock,
    },
    time::Instant,
};

const DAY: u64 = 86_400;
const HOUR: u64 = 3_600;
/// 2025-01-01: a clock before it is not set.
const CLOCK_SET: u64 = 1_735_689_600;
/// How long a start waits for its clock before it copies without one.
const CLOCK_WAIT: u64 = 600;

/// Which start of the player this is, and the seconds since it began, sleep included.
type Start = (String, u64);
static START: OnceLock<fn() -> Start> = OnceLock::new();
/// Where the start is read; without it, this process counts as one.
pub fn count_starts_by(read: fn() -> Start) {
    let _ = START.set(read);
}
fn seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
fn this_process() -> Start {
    static BEGAN: OnceLock<(u64, Instant)> = OnceLock::new();
    let (wall, began) = BEGAN.get_or_init(|| (seconds(), Instant::now()));
    (format!("p{wall}"), began.elapsed().as_secs())
}

/// The time, as far as it is known.
struct Now {
    up: u64,
    wall: u64,
    boot: String,
}
impl Now {
    fn read() -> Self {
        let (boot, up) = START.get().map_or_else(this_process, |read| read());
        let boot = boot.chars().take(8).collect();
        let wall = seconds();
        Self { up, wall, boot }
    }
}

struct Copy {
    path: PathBuf,
    /// The saved file's name.
    of: String,
    number: u64,
    wall: u64,
    up: u64,
    boot: String,
}
impl Copy {
    fn parse(path: PathBuf) -> Option<Self> {
        let (of, stamp) = path.file_name()?.to_str()?.rsplit_once('.')?;
        let mut parts = stamp.splitn(4, '-');
        let mut number = || parts.next()?.parse().ok();
        let (n, wall, up) = (number()?, number()?, number()?);
        let (of, boot) = (of.to_owned(), parts.next()?.to_owned());
        Some(Self {
            path,
            of,
            number: n,
            wall,
            up,
            boot,
        })
    }
    /// Seconds until the next copy is due. Within one start the clock is not asked: it may be
    /// set or jump at any time.
    fn wait(&self, now: &Now) -> u64 {
        let age = if self.boot == now.boot && self.up <= now.up {
            now.up - self.up
        } else if self.wall.min(now.wall) >= CLOCK_SET {
            now.wall.abs_diff(self.wall)
        } else {
            return CLOCK_WAIT.saturating_sub(now.up);
        };
        DAY.saturating_sub(age)
    }
}

fn folder(path: &Path) -> PathBuf {
    path.with_file_name("copies")
}
fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> {
    let found = fs::read_dir(folder).into_iter().flatten().flatten();
    found.map(|e| e.path())
}
/// The copies of the file at `path`, newest first.
fn copies(path: &Path) -> Vec<Copy> {
    let name = name(path);
    let mut found: Vec<_> = entries(&folder(path)).filter_map(Copy::parse).collect();
    found.retain(|c| c.of == name);
    found.sort_by_key(|c| std::cmp::Reverse(c.number));
    found
}
/// Which of the copies `numbers` (newest first) stay: the newest, the last of each four and of
/// each sixteen, so the oldest is from well before a bad day.
fn kept(numbers: &[u64]) -> Vec<u64> {
    let newest = numbers.first().copied().unwrap_or(0);
    let four = newest.saturating_sub(1) / 4 * 4;
    let sixteen = four.saturating_sub(1) / 16 * 16;
    let mut kept: Vec<u64> = numbers.to_vec();
    kept.sort_by_key(|&n| ![newest, four, sixteen].contains(&n));
    kept.truncate(3);
    kept
}
/// Delete the copies of `path` that `stays` refuses, and what a cut write left of one.
fn delete(path: &Path, stays: impl Fn(u64) -> bool) {
    let (name, folder) = (name(path), folder(path));
    let unfinished = format!(".{name}.");
    let mut gone = false;
    for entry in entries(&folder) {
        let cut = entry
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(&unfinished));
        let copy = Copy::parse(entry.clone()).filter(|c| c.of == name);
        if cut || copy.is_some_and(|c| !stays(c.number)) {
            gone |= fs::remove_file(&entry).is_ok();
        }
    }
    if gone {
        let _ = fs::File::open(&folder).and_then(|f| f.sync_all());
    }
}
/// A full disk: leave only the newest `keep` copies of every file. Whether any went.
fn make_room(path: &Path, keep: usize) -> bool {
    let mut all: Vec<_> = entries(&folder(path)).filter_map(Copy::parse).collect();
    all.sort_by(|a, b| (&a.of, b.number).cmp(&(&b.of, a.number)));
    let mut gone = false;
    for of_one in all.chunk_by(|a, b| a.of == b.of) {
        for copy in of_one.iter().skip(keep) {
            gone |= fs::remove_file(&copy.path).is_ok();
        }
    }
    gone
}

/// When each file is looked at again, so a save with no copy due does nothing more.
#[derive(Default)]
struct Keeper {
    quiet: BTreeMap<PathBuf, u64>,
    /// The disk was full: no copies until then.
    full: u64,
    /// Could not be read, so what they hold is not known: not written over.
    unread: BTreeSet<PathBuf>,
    /// Those of them not told yet.
    untold: Vec<PathBuf>,
}
static KEEPER: Mutex<Keeper> = Mutex::new(Keeper {
    quiet: BTreeMap::new(),
    full: 0,
    unread: BTreeSet::new(),
    untold: Vec::new(),
});
fn locked<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Keeper {
    fn save(
        &mut self,
        now: &Now,
        path: &Path,
        bytes: &[u8],
        check: impl FnOnce(&[u8]) -> Option<bool>,
    ) -> io::Result<()> {
        if self.unread.contains(path) {
            return Ok(());
        }
        let mut result = atomic_write(path, bytes);
        for keep in [1, 0] {
            let full = matches!(&result, Err(e) if e.kind() == io::ErrorKind::StorageFull);
            if full && make_room(path, keep) {
                self.full = now.up + HOUR;
                result = atomic_write(path, bytes);
            }
        }
        result?;
        let quiet = self.quiet.get(path).copied().unwrap_or(0);
        if now.up >= quiet.max(self.full) {
            let wait = Self::copy(now, path, bytes, check).unwrap_or(HOUR);
            self.quiet.insert(path.to_owned(), now.up + wait);
        }
        Ok(())
    }
    /// Copy `bytes` if one is due; seconds until the next look.
    fn copy(
        now: &Now,
        path: &Path,
        bytes: &[u8],
        check: impl FnOnce(&[u8]) -> Option<bool>,
    ) -> io::Result<u64> {
        let old = copies(path);
        let wait = old.first().map_or(0, |newest| newest.wait(now));
        if wait > 0 {
            return Ok(wait);
        }
        // An emptied file pushes no copy out; it is copied only when there is none.
        if !check(bytes).is_some_and(|filled| filled || old.is_empty()) {
            return Ok(HOUR);
        }
        let folder = folder(path);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        let number = old.first().map_or(0, |newest| newest.number + 1);
        let stamp = format!("{number}-{}-{}-{}", now.wall, now.up, now.boot);
        atomic_write(&folder.join(format!("{}.{stamp}", name(path))), bytes)?;
        let numbers: Vec<_> = [number]
            .into_iter()
            .chain(old.iter().map(|c| c.number))
            .collect();
        let kept = kept(&numbers);
        delete(path, |n| kept.contains(&n));
        Ok(DAY)
    }
    fn forget(&mut self, path: &Path) {
        self.quiet.remove(path);
        self.unread.remove(path);
        delete(path, |_| false);
    }
}

/// Save `bytes` at `path` and, once a day, a copy. `check` reads them as a start would: none if
/// they do not read, else whether they hold anything. Only the save itself can fail. A file that
/// `unread` left alone is not written, without an error: the listener is told once.
pub fn save(
    path: &Path,
    bytes: &[u8],
    check: impl FnOnce(&[u8]) -> Option<bool>,
) -> io::Result<()> {
    locked(&KEEPER).save(&Now::read(), path, bytes, check)
}
/// The listener cleared what `path` holds: no copy may bring it back.
pub fn forget(path: &Path) {
    locked(&KEEPER).forget(path);
}

/// A damaged file that was replaced by a copy.
#[derive(Debug)]
pub struct Restored {
    pub path: PathBuf,
    /// Where the damaged file is now.
    pub kept: Option<PathBuf>,
    pub copy: PathBuf,
}
static ANY: AtomicBool = AtomicBool::new(false);
static UNTOLD: AtomicBool = AtomicBool::new(false);
static RESTORED: Mutex<Vec<Restored>> = Mutex::new(Vec::new());
/// The files under `root` restored since the last call.
pub fn take_restored(root: &Path) -> Vec<Restored> {
    if !ANY.load(Relaxed) {
        return vec![];
    }
    let mut all = locked(&RESTORED);
    let (taken, left) = all.drain(..).partition(|r| r.path.starts_with(root));
    *all = left;
    ANY.store(!all.is_empty(), Relaxed);
    taken
}

/// Whether `error` says nothing about what the file holds: no rights, too many open files.
pub fn unreadable(error: &io::Error) -> bool {
    // Input/output error, is a folder, and Linux's bad message and damaged file system.
    const DAMAGE: [i32; 4] = [5, 21, 74, 117];
    let code = error.raw_os_error();
    error.kind() != io::ErrorKind::NotFound && code.is_some_and(|code| !DAMAGE.contains(&code))
}
/// Whether `path` could not be read, so that `save` does not write it.
pub fn left_alone(path: &Path) -> bool {
    locked(&KEEPER).unread.contains(path)
}
/// What the newest copy of `path` holds. The file itself is left alone until it reads again.
pub fn unread<T>(path: &Path, read: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let mut keeper = locked(&KEEPER);
    if keeper.unread.insert(path.to_owned()) {
        keeper.untold.push(path.to_owned());
        UNTOLD.store(true, Relaxed);
    }
    drop(keeper);
    newest(path, read).map(|(value, ..)| value)
}
/// The files under `root` that could not be read, since the last call.
pub fn take_unread(root: &Path) -> Vec<PathBuf> {
    // Asked at every tick, and a save holds the lock for as long as the disk takes.
    if !UNTOLD.load(Relaxed) {
        return vec![];
    }
    let mut keeper = locked(&KEEPER);
    let (taken, left) = keeper.untold.drain(..).partition(|p| p.starts_with(root));
    keeper.untold = left;
    UNTOLD.store(!keeper.untold.is_empty(), Relaxed);
    taken
}

/// What `read` makes of the file at `path`, or of its newest copy when it is damaged.
pub fn load<T>(path: &Path, read: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    match bytes_of(path) {
        Ok(bytes) => {
            locked(&KEEPER).unread.remove(path);
            read(&bytes).or_else(|| restore(path, read).0)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            forget(path);
            None
        }
        Err(e) if unreadable(&e) => unread(path, read),
        Err(_) => restore(path, read).0,
    }
}
fn newest<T>(path: &Path, read: impl Fn(&[u8]) -> Option<T>) -> Option<(T, Vec<u8>, PathBuf)> {
    copies(path).into_iter().find_map(|copy| {
        let bytes = bytes_of(&copy.path).ok()?;
        Some((read(&bytes)?, bytes, copy.path))
    })
}
fn bytes_of(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    let limit = SESSION_MAX_BYTES as u64 + 1;
    fs::File::open(path)?.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}
/// Set the damaged file at `path` aside and put its newest copy that reads in its place: what
/// that holds, and where the damaged file went.
pub fn restore<T>(path: &Path, read: impl Fn(&[u8]) -> Option<T>) -> (Option<T>, Option<PathBuf>) {
    let Some((value, bytes, copy)) = newest(path, read) else {
        return (None, crate::keep_rejected(path));
    };
    // Linked, not moved: a power cut before the copy is in place must not look like a clear.
    let kept = crate::rejected_name(path)
        .filter(|kept| fs::hard_link(path, kept).is_ok())
        .or_else(|| crate::keep_rejected(path));
    let _ = atomic_write(path, &bytes);
    let restored = Restored {
        path: path.to_owned(),
        kept: kept.clone(),
        copy,
    };
    locked(&RESTORED).push(restored);
    ANY.store(true, Relaxed);
    (Some(value), kept)
}

#[cfg(test)]
#[path = "copies_tests.rs"]
mod tests;
