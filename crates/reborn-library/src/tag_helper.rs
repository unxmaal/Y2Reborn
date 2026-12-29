//! Tags read in helper processes: a file that crashes or hangs the reader costs that file only.
use super::{changed_since, heavy_mp4, read_parallel, read_tags, Pending, TagRead};
use reborn_media::{Cancel, Metadata};
use reborn_observability::{isolated, Level, Observer};
use serde_json::json;
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

/// This program's own file, also after an update replaced it.
pub(crate) const THIS_PLAYER: &str = "/proc/self/exe";
/// The player's first argument when it is started as a helper; its process id follows.
const HELPER_MODE: &str = "--tag-helper";
/// Private memory of one helper: enough for the longest audiobook FFmpeg's own limit lets
/// through (≈36 h; `HEAVY_MP4_BYTES` puts 10 h at ≈140 MB).
const MEMORY_LIMIT: u32 = 512 * 1024 * 1024;
/// One file's reading, and a helper's start; a heavy MP4 (`heavy_mp4`) has four times as long.
const TIME_LIMIT: Duration = Duration::from_secs(30);
/// Helpers lost in one scan before the rest of the files wait for the next one.
const MAX_LOST: usize = 16;
/// How often a waiting scan looks at its stop flag, the storage and the time limits.
const LOOK: Duration = Duration::from_millis(100);
const MAX_REQUEST: u32 = 16 * 1024;
const MAX_ANSWER: u32 = 64 * 1024;

/// How helpers are started; the default is none, tags are then read in this process.
#[derive(Default)]
pub struct Helpers {
    program: Option<Program>,
    /// A failed start was logged (once a run).
    told: bool,
}
struct Program {
    exe: PathBuf,
    args: Vec<OsString>,
    limit: Duration,
}
impl Helpers {
    /// The running program itself, also after an update replaced its file.
    pub fn this_player() -> Self {
        Self::of(THIS_PLAYER)
    }
    /// A Reborn binary: its `main` calls `serve_if_asked` first.
    pub fn of(exe: impl Into<PathBuf>) -> Self {
        Self::start_with(exe, [HELPER_MODE.into()], TIME_LIMIT)
    }
    fn start_with(
        exe: impl Into<PathBuf>,
        args: impl IntoIterator<Item = OsString>,
        limit: Duration,
    ) -> Self {
        let program = Program {
            exe: exe.into(),
            args: args.into_iter().collect(),
            limit,
        };
        Self {
            program: Some(program),
            told: false,
        }
    }
}

/// A 32-bit length, then as many bytes; one longer than `most` is refused unread.
pub(crate) fn read_frame(input: &mut impl Read, most: u32) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > most {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; length as usize];
    input.read_exact(&mut body)?;
    Ok(body)
}
pub(crate) fn write_frame(output: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let length = u32::try_from(body.len()).map_err(io::Error::other)?;
    output.write_all(&[&length.to_le_bytes(), body].concat())?;
    output.flush()
}

/// In a process started as a helper: read tags until the player closes the pipe, then true.
pub fn serve_if_asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(HELPER_MODE)) {
        return false;
    }
    let parent = args.next().and_then(|id| id.to_str()?.parse().ok());
    // An error is the end of the pipe, or a start the player sees fail.
    let _ = serve(parent.unwrap_or(0), io::stdin(), io::stdout(), |path| {
        read_tags(path, None)
    });
    true
}
fn serve(
    parent: u32,
    mut input: impl Read,
    mut output: impl Write,
    read: impl Fn(&Path) -> TagRead,
) -> io::Result<()> {
    reborn_media::confine(parent, MEMORY_LIMIT)?;
    reborn_platform::lower_thread_priority();
    // FFmpeg is loaded before the first file, so a file is never blamed for a missing library.
    Cancel::new().map_err(io::Error::other)?;
    write_frame(&mut output, &[])?;
    loop {
        let path = read_frame(&mut input, MAX_REQUEST)?;
        let answer = isolated(|| read(Path::new(OsStr::from_bytes(&path))))
            .map(without_gains)
            .unwrap_or_else(|why| failed(format!("the tag reader panicked: {why}")));
        write_frame(&mut output, &serde_json::to_vec(&answer)?)?;
    }
}
/// The library keeps no gains, and JSON has no NaN.
fn without_gains(read: TagRead) -> TagRead {
    match read {
        TagRead::Parsed {
            metadata,
            elapsed_us,
            changed,
        } => TagRead::Parsed {
            metadata: Box::new(Metadata {
                track_gain_db: 0.,
                album_gain_db: 0.,
                track_peak: 0.,
                album_peak: 0.,
                applied_gain_db: 0.,
                headroom_db: 0.,
                ..*metadata
            }),
            elapsed_us,
            changed,
        },
        read => read,
    }
}
fn failed(error: String) -> TagRead {
    TagRead::Failed {
        error,
        elapsed_us: 0,
    }
}

/// What a helper is doing, by the player's account: this names the file that ended it.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    Starting,
    Idle,
    /// A place in the batch, noted before the helper is told the file.
    Reading(usize),
}
struct Helper {
    serial: u64,
    /// Taken by `end`.
    child: Option<Child>,
    input: ChildStdin,
    work: Work,
    until: Instant,
}
type Heard = (u64, io::Result<Vec<u8>>);
impl Helper {
    /// Called on the scanner thread only: a helper ends with the thread that started it.
    fn start(program: &Program, serial: u64, tell: SyncSender<Heard>) -> io::Result<Self> {
        let mut child = Command::new(&program.exe)
            .args(&program.args)
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let helper = Self {
            serial,
            child: Some(child),
            input,
            work: Work::Starting,
            until: Instant::now() + program.limit,
        };
        thread::Builder::new()
            .name("tag-helper".into())
            .spawn(move || listen(serial, output, tell))?;
        Ok(helper)
    }
    /// Kill and reap it; how it ended, when it was dead already.
    fn end(&mut self) -> Option<ExitStatus> {
        end_child(self.child.take()?)
    }
}
/// Kill and reap a helper; how it ended, when it was dead already.
pub(crate) fn end_child(mut child: Child) -> Option<ExitStatus> {
    let _ = child.kill();
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        thread::sleep(Duration::from_millis(1));
    }
    // Stuck in a read of a dead card: reaped when the kernel lets go of it.
    let _ = thread::Builder::new().spawn(move || child.wait());
    None
}
impl Drop for Helper {
    fn drop(&mut self) {
        self.end();
    }
}
/// Passes on what a helper says, until it ends or its reader does.
fn listen(serial: u64, mut output: ChildStdout, tell: SyncSender<Heard>) {
    loop {
        let frame = read_frame(&mut output, MAX_ANSWER);
        let last = frame.is_err();
        if tell.send((serial, frame)).is_err() || last {
            return;
        }
    }
}

/// The files of one `read` and their answers so far.
struct Batch<'a> {
    files: &'a [Pending],
    reads: Vec<Option<TagRead>>,
}
impl Batch<'_> {
    fn left(&self) -> usize {
        self.reads.iter().filter(|r| r.is_none()).count()
    }
    fn heavy(&self, i: usize) -> bool {
        heavy_mp4(&self.files[i].2, self.files[i].0.size)
    }
    /// The first file nobody reads yet; one heavy MP4 at a time.
    fn next(&self, busy: &[usize]) -> Option<usize> {
        let heavy = busy.iter().any(|i| self.heavy(*i));
        (0..self.files.len())
            .find(|i| self.reads[*i].is_none() && !busy.contains(i) && !(heavy && self.heavy(*i)))
    }
}

/// Reads the tags of one scan's files; its helpers end with it.
pub(crate) struct TagReader<'a> {
    how: &'a mut Helpers,
    log: &'a Observer,
    workers: usize,
    /// Helpers wanted at once: one less for each that could not start.
    wanted: usize,
    helpers: Vec<Helper>,
    starts: u64,
    lost: usize,
    /// One helper got as far as asking for a file.
    proven: bool,
    heard: Receiver<Heard>,
    tell: SyncSender<Heard>,
}
impl<'a> TagReader<'a> {
    pub(crate) fn new(how: &'a mut Helpers, workers: usize, log: &'a Observer) -> Self {
        let (tell, heard) = sync_channel(workers);
        Self {
            how,
            log,
            workers,
            wanted: workers,
            helpers: Vec::new(),
            starts: 0,
            lost: 0,
            proven: false,
            heard,
            tell,
        }
    }
    pub(crate) fn starts(&self) -> u64 {
        self.starts
    }
    /// The answers in the order of `files`; `here` says whether their storage is still there.
    pub(crate) fn read(
        &mut self,
        files: &[Pending],
        stop: &AtomicBool,
        here: &dyn Fn() -> bool,
    ) -> Vec<TagRead> {
        let mut batch = Batch {
            files,
            reads: files.iter().map(|_| None).collect(),
        };
        if self.how.program.is_some() {
            while batch.left() > 0 && self.step(&mut batch, stop, here) {}
        }
        if self.wanted == 0 && !self.proven {
            self.tell_unavailable();
        }
        if self.how.program.is_none() || (self.wanted == 0 && !self.proven) {
            return read_parallel(files, self.workers, stop);
        }
        if batch.left() > 0 {
            self.helpers.clear();
        }
        let unread = |read: Option<TagRead>| read.unwrap_or(TagRead::Unread);
        batch.reads.into_iter().map(unread).collect()
    }
    /// One round: start what is missing, hand out files, hear one answer. False: give up.
    fn step(&mut self, batch: &mut Batch, stop: &AtomicBool, here: &dyn Fn() -> bool) -> bool {
        self.staff(batch.left());
        if self.helpers.is_empty() || stop.load(Ordering::Relaxed) {
            return false;
        }
        self.log.heartbeat("scanner", 30);
        self.hand_out(batch);
        match self.heard.recv_timeout(LOOK) {
            Ok((serial, frame)) => self.hear(serial, frame, batch),
            Err(_) if !here() => return false,
            Err(_) => {}
        }
        self.expire(batch);
        true
    }
    fn staff(&mut self, files: usize) {
        while self.helpers.len() < self.wanted.min(files) {
            let Some(program) = &self.how.program else {
                return;
            };
            self.starts += 1;
            match Helper::start(program, self.starts, self.tell.clone()) {
                Ok(helper) => self.helpers.push(helper),
                Err(_) => self.wanted -= 1,
            }
        }
    }
    fn limit(&self, heavy: bool) -> Duration {
        let limit = self.how.program.as_ref().map_or(TIME_LIMIT, |p| p.limit);
        limit * if heavy { 4 } else { 1 }
    }
    fn hand_out(&mut self, batch: &Batch) {
        for at in 0..self.helpers.len() {
            if self.helpers[at].work != Work::Idle {
                continue;
            }
            let busy: Vec<usize> = self.helpers.iter().filter_map(Helper::file).collect();
            let Some(i) = batch.next(&busy) else {
                return;
            };
            let until = Instant::now() + self.limit(batch.heavy(i));
            let helper = &mut self.helpers[at];
            let path = from_outside(&batch.files[i].2);
            // One that died idle never saw the file: its end is heard next.
            if write_frame(&mut helper.input, path.as_os_str().as_bytes()).is_ok() {
                helper.work = Work::Reading(i);
                helper.until = until;
            }
        }
    }
    fn hear(&mut self, serial: u64, frame: io::Result<Vec<u8>>, batch: &mut Batch) {
        let Some(at) = self.helpers.iter().position(|h| h.serial == serial) else {
            return;
        };
        let helper = &mut self.helpers[at];
        match (frame, helper.work) {
            (Ok(frame), Work::Starting) if frame.is_empty() => {
                self.proven = true;
                helper.work = Work::Idle;
            }
            (Ok(frame), Work::Reading(i)) => match serde_json::from_slice(&frame) {
                Ok(read) => {
                    helper.work = Work::Idle;
                    batch.reads[i] = Some(checked(read, &batch.files[i]));
                }
                Err(_) => self.lose(at, Some("the tag reader answered nonsense".into()), batch),
            },
            (Err(e), _) if e.kind() != io::ErrorKind::InvalidData => self.lose(at, None, batch),
            _ => self.lose(at, Some("the tag reader answered nonsense".into()), batch),
        }
    }
    fn expire(&mut self, batch: &mut Batch) {
        let now = Instant::now();
        for at in (0..self.helpers.len()).rev() {
            let helper = &self.helpers[at];
            if helper.work != Work::Idle && now > helper.until {
                let heavy = helper.file().is_some_and(|i| batch.heavy(i));
                let limit = self.limit(heavy).as_secs();
                let why = format!("reading the tags took longer than {limit} s");
                self.lose(at, Some(why), batch);
            }
        }
    }
    /// End a helper and count its file as unreadable: `why`, else how the process ended.
    fn lose(&mut self, at: usize, why: Option<String>, batch: &mut Batch) {
        let mut helper = self.helpers.swap_remove(at);
        let ended = helper.end().map_or("stuck".into(), |s| s.to_string());
        if helper.work == Work::Starting {
            self.wanted -= 1;
            return;
        }
        if let Some(i) = helper.file() {
            let why = why.unwrap_or(format!("this file stopped the tag reader ({ended})"));
            batch.reads[i] = Some(failed(why));
        }
        self.lost += 1;
        if self.lost >= MAX_LOST {
            self.wanted = 0;
            self.helpers.clear();
        }
    }
    fn tell_unavailable(&mut self) {
        if std::mem::replace(&mut self.how.told, true) {
            return;
        }
        self.log.emit(
            Level::Warn,
            "scanner",
            "tag_helper_unavailable",
            "No tag helper could be started; tags are read inside the player",
            None,
            json!({"starts":self.starts}),
        );
    }
}
impl Helper {
    fn file(&self) -> Option<usize> {
        match self.work {
            Work::Reading(i) => Some(i),
            Work::Starting | Work::Idle => None,
        }
    }
}
/// A helper's word on a file; whether the file changed meanwhile is looked up here.
fn checked(read: TagRead, (file, _, path): &Pending) -> TagRead {
    match read {
        TagRead::Parsed {
            metadata,
            elapsed_us,
            ..
        } => TagRead::Parsed {
            metadata,
            elapsed_us,
            changed: changed_since(path, file.metadata.as_ref()),
        },
        read => read,
    }
}
/// The scan's pinned folder is this process's descriptor: name it as another process sees it.
fn from_outside(path: &Path) -> PathBuf {
    match path.strip_prefix("/proc/self") {
        Ok(inside) => Path::new("/proc")
            .join(std::process::id().to_string())
            .join(inside),
        Err(_) => path.to_owned(),
    }
}

#[cfg(test)]
#[path = "tag_helper_tests.rs"]
mod tests;
