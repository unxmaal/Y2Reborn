//! Photos decoded in a helper process (y2r-qnwh.16): one that crashes, hangs or bloats the decoder
//! costs that photo only. The helper writes no file and its memory is capped by the kernel.
use crate::tag_helper::{end_child, read_frame, write_frame, THIS_PLAYER};
use reborn_media::{photos_ready, read_photo, Photo, PhotoError, PhotoSize};
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

/// The player's first argument when it is started as a helper; its process id follows.
const HELPER_MODE: &str = "--photo-helper";
/// Private memory of the helper: a progressive JPEG of 24 megapixels or a PNG of 12, and its file.
const MEMORY_LIMIT: u32 = 128 << 20;
/// One photo, and the helper's start.
const TIME_LIMIT: Duration = Duration::from_secs(20);
/// How often a waiting reader looks whether the photo is still wanted.
const LOOK: Duration = Duration::from_millis(50);
const MAX_REQUEST: u32 = 16 * 1024;
/// The largest picture asked for: the screen's.
const MAX_EDGE: u16 = 512;
const MAX_ANSWER: u32 = 5 + MAX_EDGE as u32 * MAX_EDGE as u32 * 4;

/// Reads photos one after the other. The helper runs from the first photo until this is dropped,
/// or the thread that read it ends.
pub struct PhotoReader {
    exe: PathBuf,
    args: Vec<OsString>,
    limit: Duration,
    helper: Option<Helper>,
}
struct Helper {
    /// Taken when it ends.
    child: Option<Child>,
    input: ChildStdin,
    heard: Receiver<io::Result<Vec<u8>>>,
}
impl Drop for Helper {
    fn drop(&mut self) {
        self.child.take().and_then(end_child);
    }
}

impl PhotoReader {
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
        Self {
            exe: exe.into(),
            args: args.into_iter().collect(),
            limit,
            helper: None,
        }
    }

    /// Waits for the photo, or until `stop`. Call it on a worker that lives on.
    pub fn read(
        &mut self,
        path: &Path,
        size: PhotoSize,
        stop: &AtomicBool,
    ) -> Result<Photo, PhotoError> {
        let mut request = asked(size)?;
        request.extend_from_slice(path.as_os_str().as_bytes());
        if request.len() > MAX_REQUEST as usize {
            return Err(PhotoError::Unreadable);
        }
        let mut helper = match self.helper.take() {
            Some(helper) => helper,
            None => self.start(stop)?,
        };
        write_frame(&mut helper.input, &request).map_err(|_| PhotoError::NoReader)?;
        // Kept only after a whole answer: one that is late, dead or talks nonsense is ended.
        let answer = helper
            .answer(self.limit, stop)?
            .map_err(|e| match e.kind() {
                io::ErrorKind::InvalidData => PhotoError::NoReader,
                _ => PhotoError::Damaged,
            })?;
        let photo = told(&answer).ok_or(PhotoError::NoReader)?;
        self.helper = Some(helper);
        photo
    }

    fn start(&self, stop: &AtomicBool) -> Result<Helper, PhotoError> {
        let start = || -> io::Result<Helper> {
            let mut child = Command::new(&self.exe)
                .args(&self.args)
                .arg(std::process::id().to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let (tell, heard) = sync_channel(1);
            let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
                return Err(io::ErrorKind::BrokenPipe.into());
            };
            let helper = Helper {
                child: Some(child),
                input,
                heard,
            };
            thread::Builder::new()
                .name("photo-helper".into())
                .spawn(move || listen(output, tell))?;
            Ok(helper)
        };
        let helper = start().map_err(|_| PhotoError::NoReader)?;
        match helper.answer(self.limit, stop) {
            Ok(Ok(ready)) if ready.is_empty() => Ok(helper),
            Err(PhotoError::Stopped) => Err(PhotoError::Stopped),
            _ => Err(PhotoError::NoReader),
        }
    }
}
impl Helper {
    fn answer(
        &self,
        limit: Duration,
        stop: &AtomicBool,
    ) -> Result<io::Result<Vec<u8>>, PhotoError> {
        let until = Instant::now() + limit;
        loop {
            match self.heard.recv_timeout(LOOK) {
                Ok(frame) => return Ok(frame),
                Err(RecvTimeoutError::Disconnected) => {
                    return Ok(Err(io::ErrorKind::BrokenPipe.into()))
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if stop.load(Ordering::Relaxed) {
                return Err(PhotoError::Stopped);
            }
            if Instant::now() >= until {
                return Err(PhotoError::Slow);
            }
        }
    }
}
/// Passes on what the helper says, until it ends or its reader does.
fn listen(mut output: ChildStdout, tell: SyncSender<io::Result<Vec<u8>>>) {
    loop {
        let frame = read_frame(&mut output, MAX_ANSWER);
        let last = frame.is_err();
        if tell.send(frame).is_err() || last {
            return;
        }
    }
}

/// A request: 0 and two edges, or 1 and one edge twice; then the path.
fn asked(size: PhotoSize) -> Result<Vec<u8>, PhotoError> {
    let (square, w, h) = match size {
        PhotoSize::Within(w, h) => (0, w, h),
        PhotoSize::Square(side) => (1, side, side),
    };
    if !(1..=MAX_EDGE).contains(&w) || !(1..=MAX_EDGE).contains(&h) {
        return Err(PhotoError::NoReader);
    }
    let ([a, b], [c, d]) = (w.to_le_bytes(), h.to_le_bytes());
    Ok(vec![square, a, b, c, d])
}
fn request(frame: &[u8]) -> Option<(PhotoSize, &Path)> {
    let (&[square, a, b, c, d], path) = frame.split_first_chunk()?;
    let (w, h) = (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
    let size = match square {
        0 => PhotoSize::Within(w, h),
        _ => PhotoSize::Square(w),
    };
    Some((size, Path::new(OsStr::from_bytes(path))))
}
/// An answer: 0, two edges and the picture; or the error's code.
fn answer(read: Result<Photo, PhotoError>) -> Vec<u8> {
    match read {
        Ok(photo) => {
            let edge = |n: u32| (n as u16).to_le_bytes();
            let ([a, b], [c, d]) = (edge(photo.width), edge(photo.height));
            [&[0, a, b, c, d], &photo.rgba[..]].concat()
        }
        Err(e) => vec![e as u8],
    }
}
fn told(frame: &[u8]) -> Option<Result<Photo, PhotoError>> {
    if let [code] = frame {
        return PhotoError::from_code(*code).map(Err);
    }
    let (&[_, a, b, c, d], rgba) = frame.split_first_chunk()?;
    let edge = |low, high| u32::from(u16::from_le_bytes([low, high]));
    let (width, height) = (edge(a, b), edge(c, d));
    let whole = width > 0 && width as usize * height as usize * 4 == rgba.len();
    (frame[0] == 0 && whole).then(|| {
        Ok(Photo {
            width,
            height,
            rgba: rgba.to_vec(),
        })
    })
}

/// In a process started as a helper: decode photos until the player closes the pipe, then true.
pub fn serve_if_asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(HELPER_MODE)) {
        return false;
    }
    let parent = args.next().and_then(|id| id.to_str()?.parse().ok());
    // An error is the end of the pipe, or a start the player sees fail.
    let _ = serve(
        parent.unwrap_or(0),
        MEMORY_LIMIT,
        io::stdin(),
        io::stdout(),
        read_photo,
    );
    true
}
fn serve(
    parent: u32,
    memory: u32,
    mut input: impl Read,
    mut output: impl Write,
    read: impl Fn(&Path, PhotoSize) -> Result<Photo, PhotoError>,
) -> io::Result<()> {
    reborn_media::confine(parent, memory)?;
    reborn_platform::lower_thread_priority();
    // FFmpeg is loaded before the first photo, so none is blamed for a missing library.
    if !photos_ready() {
        return Err(io::ErrorKind::NotFound.into());
    }
    write_frame(&mut output, &[])?;
    loop {
        let frame = read_frame(&mut input, MAX_REQUEST)?;
        let (size, path) = request(&frame).ok_or(io::ErrorKind::InvalidData)?;
        write_frame(&mut output, &answer(read(path, size)))?;
    }
}

#[cfg(test)]
#[path = "photo_helper_tests.rs"]
mod tests;
