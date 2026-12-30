//! Runs the program that copies music from the computer, and hears how far it is.
use serde::Deserialize;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// One line; a longer one is no answer.
const LINE_LIMIT: u64 = 256 * 1024;
/// From a cancel to the kill.
const GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Progress {
    Checking,
    /// Songs on the card without a record; an older program does not say it.
    Comparing {
        done: u64,
        of: u64,
    },
    Planned {
        downloads: u64,
        bytes: u64,
        removals: u64,
    },
    Downloading {
        done: u64,
        of: u64,
        bytes: u64,
    },
    Finishing,
    /// After the music.
    Photos {
        done: u64,
        of: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    Done(Report),
    Failed(Failure),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Report {
    pub added: u64,
    pub removed: u64,
    pub playlists: u64,
    pub kept: Vec<String>,
    pub deferred: Vec<String>,
    /// The computer's list was out of date: nothing was removed.
    pub stale: bool,
    /// The songs heard: some stay for the next sync, or the computer did not take them.
    pub listens_failed: bool,
    pub listens_refused: u64,
    /// Taken from the computer, written there, and waiting to be.
    pub stars_given: u64,
    pub stars_written: u64,
    pub stars_waiting: u64,
    /// None: the program says nothing of it.
    pub stars_failed: Option<bool>,
    pub photos_added: u64,
    pub photos_removed: u64,
    /// Still to be made on the computer, or not to be had.
    pub photos_left: u64,
    pub photos_failed: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Failure {
    pub why: String,
    pub needed: u64,
    pub free: u64,
    pub count: u64,
    pub of: u64,
}
impl Failure {
    pub fn new(why: &str) -> Self {
        Self {
            why: why.into(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Progress(Progress),
    Ended(Outcome),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Line {
    Progress(Progress),
    Ended(Outcome),
}

/// The newest progress only: nobody has to listen for the program to go on.
#[derive(Default)]
struct Heard {
    progress: Option<Progress>,
    outcome: Option<Outcome>,
    closed: bool,
}

pub struct MusicSync {
    child: Option<Child>,
    input: Option<ChildStdin>,
    heard: Arc<Mutex<Heard>>,
    cancelled: Option<Instant>,
    told: bool,
    grace: Duration,
}

impl MusicSync {
    pub fn start(program: &str, args: &[&str]) -> io::Result<Self> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let heard = Arc::new(Mutex::new(Heard::default()));
        let sync = Self {
            child: Some(child),
            input,
            heard: heard.clone(),
            cancelled: None,
            told: false,
            grace: GRACE,
        };
        let (Some(input), Some(output)) = (sync.input.as_ref(), output) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        // A program that does not read must not hold up the player.
        rustix::fs::fcntl_setfl(input, rustix::fs::OFlags::NONBLOCK)?;
        std::thread::Builder::new()
            .name("music-sync".into())
            .spawn(move || listen(output, &heard))?;
        Ok(sync)
    }

    /// What is new. `Ended` comes once, and last.
    pub fn poll(&mut self) -> Option<Said> {
        if self.told {
            return None;
        }
        let (progress, closed) = {
            let mut heard = lock(&self.heard);
            (heard.progress.take(), heard.closed)
        };
        let gone = closed && self.exited();
        if !gone && self.cancelled.is_some_and(|at| at.elapsed() >= self.grace) {
            self.kill();
            return Some(self.end(Failure::new("cancelled")));
        }
        if gone {
            let why = if self.cancelled.is_some() {
                "cancelled"
            } else {
                "stopped"
            };
            return Some(self.end(Failure::new(why)));
        }
        progress.map(Said::Progress)
    }

    pub fn cancel(&mut self) {
        if self.cancelled.is_none() {
            self.cancelled = Some(Instant::now());
            self.tell("cancel");
            self.input = None;
        }
    }

    /// The song that plays and the one opened after it, as paths below the synced folder: both are
    /// left alone. A removed song that is still open keeps the card writable.
    pub fn playing(&mut self, path: Option<&str>, next: Option<&str>) {
        self.tell(&serde_json::json!({ "playing": path, "next": next }).to_string());
    }

    fn tell(&mut self, line: &str) {
        if let Some(input) = &mut self.input {
            // One write: a line is whole or missing. The end of the pipe says "cancel" too.
            if input.write_all(format!("{line}\n").as_bytes()).is_err() {
                self.input = None;
            }
        }
    }

    fn end(&mut self, otherwise: Failure) -> Said {
        self.told = true;
        self.input = None;
        let outcome = lock(&self.heard).outcome.take();
        Said::Ended(outcome.unwrap_or(Outcome::Failed(otherwise)))
    }

    /// Asked to end already, and out of time. It is gone once `exited` says so.
    pub fn stop_now(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
        }
    }

    pub fn exited(&mut self) -> bool {
        match self.child.as_mut().map(Child::try_wait) {
            Some(Ok(None)) => false,
            _ => {
                self.child = None;
                true
            }
        }
    }

    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            // Stuck on a dead card: reaped when the kernel lets go of it.
            let _ = std::thread::Builder::new().spawn(move || child.wait());
        }
    }
}

impl Drop for MusicSync {
    fn drop(&mut self) {
        self.input = None;
        let Some(mut child) = self.child.take() else {
            return;
        };
        let until = Instant::now() + self.grace;
        let _ = std::thread::Builder::new().spawn(move || {
            while Instant::now() < until {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

/// Longest wait for `--features`.
const FEATURES_WAIT: Duration = Duration::from_secs(5);
const FEATURES_LIMIT: u64 = 4096;

/// What the program can do beside music. An older one refuses a whole sync that asks for more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Knows {
    pub stars: bool,
    pub photos: bool,
}

pub fn knows(program: &str) -> Receiver<Knows> {
    let (tell, answer) = channel();
    let program = program.to_owned();
    let _ = std::thread::Builder::new()
        .name("sync-features".into())
        .spawn(move || {
            let told = features(&program, FEATURES_WAIT);
            let has = |what: &str| told.iter().any(|f| f == what);
            tell.send(Knows {
                stars: has("stars"),
                photos: has("photos"),
            })
        });
    answer
}

fn features(program: &str, wait: Duration) -> Vec<String> {
    #[derive(Deserialize)]
    struct Told {
        features: Vec<String>,
    }
    let until = Instant::now() + wait;
    let child = Command::new(program)
        .arg("--features")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return vec![];
    };
    let status = loop {
        match child.try_wait() {
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            Ok(Some(status)) => break status,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return vec![];
            }
        }
    };
    let Some(output) = child.stdout.take().filter(|_| status.success()) else {
        return vec![];
    };
    // Whoever still holds the other end is not waited for.
    if rustix::fs::fcntl_setfl(&output, rustix::fs::OFlags::NONBLOCK).is_err() {
        return vec![];
    }
    let mut text = Vec::new();
    let _ = output.take(FEATURES_LIMIT).read_to_end(&mut text);
    serde_json::from_slice::<Told>(&text).map_or(vec![], |told| told.features)
}

/// Where the system says whether the clock is set.
pub const CLOCK: &str = "/run/y2/time-status.json";

/// Whether certificates can be checked: before the clock is set they are all from the future.
pub fn clock_trusted(status: &std::path::Path) -> bool {
    #[derive(Deserialize)]
    struct Clock {
        tls_ready: bool,
    }
    std::fs::read(status)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Clock>(&raw).ok())
        .is_some_and(|clock| clock.tls_ready)
}

fn lock(heard: &Mutex<Heard>) -> MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(PoisonError::into_inner)
}

fn listen(output: ChildStdout, heard: &Mutex<Heard>) {
    let mut output = BufReader::new(output);
    loop {
        let mut line = Vec::new();
        let read = output
            .by_ref()
            .take(LINE_LIMIT)
            .read_until(b'\n', &mut line);
        if !matches!(read, Ok(n) if n > 0) {
            break;
        }
        let mut heard = lock(heard);
        match serde_json::from_slice(&line) {
            Ok(Line::Progress(progress)) => heard.progress = Some(progress),
            Ok(Line::Ended(outcome)) => heard.outcome = Some(outcome),
            // A newer program may say more than this player knows.
            Err(_) => {}
        }
    }
    lock(heard).closed = true;
}

#[cfg(test)]
#[path = "music_sync_tests.rs"]
mod tests;
