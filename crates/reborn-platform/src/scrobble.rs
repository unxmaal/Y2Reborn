//! Scrobbles on disk: the durable queue Last.fm is fed from, the optional
//! Rockbox `.scrobbler.log`, and whether the wall clock can be trusted.
//!
//! The queue (`/data/reborn/state/scrobbles.jsonl`) gets one JSON line per
//! counted play, written and fsynced the moment it counts, so sleep, a flat
//! battery or an update lose nothing. A torn last line (power loss mid-write)
//! is ignored and rewritten away. Sent entries leave by an atomic rewrite.
use reborn_core::scrobble::{log_header, log_line, Play, Scrobble};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::marker::PhantomData;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// At most this many plays wait; the oldest go first beyond it.
pub const QUEUE_MAX: usize = 10_000;
/// Last.fm ignores plays older than about two weeks.
pub const MAX_AGE_S: i64 = 14 * 24 * 3600;
pub const LOG_NAME: &str = ".scrobbler.log";

/// One lock for every queue operation in the process: the sender thread
/// rewrites the file while the player may append a play that just counted.
static LOCK: Mutex<()> = Mutex::new(());

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Vec<T> {
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect()
}

/// The plays Last.fm is fed from.
pub type Queue = Lines<Scrobble>;

/// A file of JSON lines, oldest first.
#[derive(Debug, Clone)]
pub struct Lines<T> {
    path: PathBuf,
    max: usize,
    of: PhantomData<T>,
}
impl<T: Serialize + DeserializeOwned + Clone + PartialEq> Lines<T> {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            max: QUEUE_MAX,
            of: PhantomData,
        }
    }
    /// A queue with another cap (tests).
    pub fn with_max(path: impl Into<PathBuf>, max: usize) -> Self {
        Self {
            path: path.into(),
            max: max.max(1),
            of: PhantomData,
        }
    }
    fn lock() -> std::sync::MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The file's bytes; only a missing file is an empty queue.
    fn stored(&self) -> io::Result<Vec<u8>> {
        match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            other => other,
        }
    }
    /// Every complete entry, oldest first.
    pub fn load(&self) -> Vec<T> {
        let _guard = Self::lock();
        parse(&fs::read(&self.path).unwrap_or_default())
    }
    pub fn len(&self) -> usize {
        self.load().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Add one play durably (one read, one append; a rewrite only at the cap).
    pub fn push(&self, s: &T) -> io::Result<()> {
        let _guard = Self::lock();
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let existing = fs::read(&self.path).unwrap_or_default();
        if existing.iter().filter(|&&b| b == b'\n').count() >= self.max {
            let mut all: Vec<T> = parse(&existing);
            all.push(s.clone());
            let keep = all.len().saturating_sub(self.max);
            return self.rewrite(&all[keep..]);
        }
        // A torn previous line would glue onto this one: start on a fresh line.
        let torn = existing.last().is_some_and(|&b| b != b'\n');
        let mut line = serde_json::to_string(s).map_err(io::Error::other)?;
        line.push('\n');
        if torn {
            line.insert(0, '\n');
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        file.write_all(line.as_bytes())?;
        file.sync_data()
    }
    /// Remove the first `n` entries (they were sent or refused for good).
    pub fn drop_first(&self, n: usize) -> io::Result<()> {
        let _guard = Self::lock();
        let all: Vec<T> = parse(&self.stored()?);
        self.rewrite(&all[n.min(all.len())..])
    }
    /// Remove `sent` from the front, but only while the front still is
    /// exactly those plays: a send that finishes after a Disconnect (and a
    /// new account's first plays) must not remove anything it did not send.
    /// Returns whether they were removed.
    pub fn drop_sent(&self, sent: &[T]) -> io::Result<bool> {
        let _guard = Self::lock();
        let all: Vec<T> = parse(&self.stored()?);
        if !all.starts_with(sent) {
            return Ok(false);
        }
        self.rewrite(&all[sent.len()..])?;
        Ok(true)
    }
    /// Exactly `entries` from now on.
    pub fn replace(&self, entries: &[T]) -> io::Result<()> {
        let _guard = Self::lock();
        self.rewrite(entries)
    }
    /// Called with the lock held.
    fn rewrite(&self, entries: &[T]) -> io::Result<()> {
        let tmp = self.path.with_extension("jsonl.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            let mut text = String::new();
            for s in entries {
                text.push_str(&serde_json::to_string(s).map_err(io::Error::other)?);
                text.push('\n');
            }
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        if let Some(dir) = self.path.parent() {
            File::open(dir)?.sync_all()?;
        }
        Ok(())
    }
}

/// A play counted while nobody knew the time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undated {
    #[serde(flatten)]
    pub play: Play,
    /// The start of the system it was heard in, and when (`boottime_ms`).
    pub boot: String,
    pub started_mono_ms: u64,
    /// The Last.fm account it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

/// `plays`, oldest first, with their times: those of this start of the system exactly. What is left
/// of an earlier one is the latest time possible: one after the other, the last ending as this began.
pub fn date(
    plays: Vec<Undated>,
    boot: &str,
    now_mono_ms: u64,
    now_unix: i64,
) -> Vec<(Scrobble, Option<String>)> {
    let began = now_unix - (now_mono_ms / 1000) as i64;
    // The play after the one looked at: its start of the system, and when it began there and here.
    let mut next: Option<(String, u64, i64)> = None;
    let mut dated = Vec::with_capacity(plays.len());
    for p in plays.into_iter().rev() {
        let mono = p.started_mono_ms;
        let timestamp = match &next {
            _ if p.boot == boot => now_unix - (now_mono_ms.saturating_sub(mono) / 1000) as i64,
            Some((same, then, at)) if *same == p.boot => {
                at - (then.saturating_sub(mono) / 1000) as i64
            }
            Some((_, _, at)) => began.min(*at) - i64::from(p.play.duration_s),
            None => began - i64::from(p.play.duration_s),
        };
        next = Some((p.boot, mono, timestamp));
        let play = p.play;
        dated.push((Scrobble { play, timestamp }, p.user));
    }
    dated.reverse();
    dated
}

/// Append one play to `<root>/.scrobbler.log`, with the header on a new file.
pub fn append_log(root: &Path, client: &str, s: &Scrobble) -> io::Result<()> {
    let path = root.join(LOG_NAME);
    let fresh = fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(true);
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)?;
    let mut text = String::new();
    if fresh {
        text.push_str(&log_header(client));
    } else {
        // A torn last line must not take this one with it.
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            text.push('\n');
        }
    }
    text.push_str(&log_line(s));
    file.write_all(text.as_bytes())?;
    file.sync_data()
}

/// Milliseconds since boot, including suspend (CLOCK_BOOTTIME): a play counted
/// before the clock was known is stamped correctly after a sleep.
pub fn boottime_ms() -> u64 {
    let mut value = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime writes a valid timespec on success; only then read.
    unsafe {
        if libc::clock_gettime(libc::CLOCK_BOOTTIME, value.as_mut_ptr()) != 0 {
            return 0;
        }
        let value = value.assume_init();
        value.tv_sec as u64 * 1000 + value.tv_nsec as u64 / 1_000_000
    }
}

/// Y2Linux's clock status file.
pub const TIME_STATUS: &str = "/run/y2/time-status.json";

/// The wall clock is trustworthy: Y2Linux set it from NTP or a retained RTC
/// (`/run/y2/time-status.json`, `tls_ready`).
pub fn clock_trusted(status: &Path) -> bool {
    fs::read(status)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("tls_ready").and_then(|t| t.as_bool()))
        .unwrap_or(false)
}

/// The clock is good enough to date what was heard: trusted, or set by hand, or from the network or
/// the kept clock longer ago. What goes over the network needs `clock_trusted`.
pub fn clock_dates(status: &Path) -> bool {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Told {
        tls_ready: bool,
        clock_sane: bool,
        source: Option<String>,
    }
    let told = fs::read(status).ok();
    let told = told.and_then(|b| serde_json::from_slice::<Told>(&b).ok());
    let told = told.unwrap_or_default();
    let set = ["manual", "ntp", "retained_rtc"].map(Some);
    told.tls_ready || (told.clock_sane && set.contains(&told.source.as_deref()))
}

/// The clock shows a possible time, also one set by hand or long ago (`clock_sane`). None: not said.
pub fn clock_sane(status: &Path) -> Option<bool> {
    let bytes = fs::read(status).ok()?;
    let status = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    status.get("clock_sane")?.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reborn_core::scrobble::Play;

    fn dir(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("reborn-scrobble-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }
    fn s(n: i64) -> Scrobble {
        Scrobble {
            play: Play {
                artist: "A".into(),
                title: format!("T{n}"),
                duration_s: 200,
                ..Default::default()
            },
            timestamp: 1_700_000_000 + n,
        }
    }

    #[test]
    fn a_failed_read_never_empties_the_queue() {
        let root = dir("unreadable");
        let path = root.join("scrobbles.jsonl");
        // Reading fails (a directory), while a rename over the link would succeed.
        std::os::unix::fs::symlink(&root, &path).unwrap();
        let q = Queue::new(&path);
        assert!(q.drop_sent(&[]).is_err());
        assert!(q.drop_first(1).is_err());
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        assert!(!Queue::new(root.join("none.jsonl"))
            .drop_sent(&[s(1)])
            .unwrap());
    }

    #[test]
    fn queue_survives_a_torn_line_and_drops_what_was_sent() {
        let root = dir("queue");
        let q = Queue::new(root.join("state/scrobbles.jsonl"));
        assert!(q.is_empty());
        q.push(&s(1)).unwrap();
        q.push(&s(2)).unwrap();
        // Power lost mid-write: a partial third line.
        let mut f = OpenOptions::new()
            .append(true)
            .open(root.join("state/scrobbles.jsonl"))
            .unwrap();
        f.write_all(b"{\"artist\":\"A\",\"ti").unwrap();
        drop(f);
        assert_eq!(q.load(), vec![s(1), s(2)]);
        q.push(&s(3)).unwrap();
        assert_eq!(q.load(), vec![s(1), s(2), s(3)]);
        q.drop_first(2).unwrap();
        assert_eq!(q.load(), vec![s(3)]);
        q.drop_first(9).unwrap();
        assert!(q.is_empty());
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(root.join("state/scrobbles.jsonl"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_appends_survive_a_rewrite_and_the_cap_holds() {
        let root = dir("race");
        let q = Queue::new(root.join("q.jsonl"));
        for i in 0..200 {
            q.push(&s(i)).unwrap();
        }
        let writer = {
            let q = q.clone();
            std::thread::spawn(move || {
                for i in 200..400 {
                    q.push(&s(i)).unwrap();
                }
            })
        };
        for _ in 0..20 {
            q.drop_first(5).unwrap();
        }
        writer.join().unwrap();
        // 400 written, 100 dropped from the front: nothing appended was lost.
        let left = q.load();
        assert_eq!(left.len(), 300);
        assert_eq!(left.last().unwrap(), &s(399));
        // A late send removes only what it sent.
        let sent = q.load()[..2].to_vec();
        q.drop_first(usize::MAX).unwrap();
        q.push(&s(900)).unwrap();
        assert!(!q.drop_sent(&sent).unwrap());
        assert_eq!(q.load(), vec![s(900)]);
        assert!(q.drop_sent(&[s(900)]).unwrap());
        assert!(q.is_empty());
        // At the cap the oldest go first.
        let small = Queue::with_max(root.join("small.jsonl"), 3);
        for i in 0..5 {
            small.push(&s(i)).unwrap();
        }
        assert_eq!(small.load(), vec![s(2), s(3), s(4)]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn log_starts_with_the_header_once() {
        let root = dir("log");
        append_log(&root, "Y2Reborn 1.0", &s(1)).unwrap();
        append_log(&root, "Y2Reborn 1.0", &s(2)).unwrap();
        let text = fs::read_to_string(root.join(LOG_NAME)).unwrap();
        assert_eq!(text.matches("#AUDIOSCROBBLER/1.1").count(), 1);
        assert!(text.ends_with("A\t\tT2\t\t200\tL\t1700000002\t\n"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clock_trust_follows_the_platform() {
        let root = dir("clock");
        let p = root.join("time-status.json");
        assert!(!clock_trusted(&p));
        assert_eq!(clock_sane(&p), None);
        fs::write(&p, r#"{"clock_sane":true,"tls_ready":false}"#).unwrap();
        assert_eq!(clock_sane(&p), Some(true), "set by hand");
        assert!(!clock_trusted(&p));
        fs::write(&p, r#"{"clock_sane":true,"tls_ready":true}"#).unwrap();
        assert!(clock_trusted(&p));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_clock_dates_plays_by_its_source() {
        let root = dir("dates");
        let p = root.join("time-status.json");
        assert!(!clock_dates(&p));
        for (sane, tls, source, dates) in [
            (true, false, "\"manual\"", true),
            (true, false, "\"ntp\"", true),
            (true, false, "\"retained_rtc\"", true),
            (true, true, "\"ntp\"", true),
            (false, false, "\"manual\"", false),
            (true, false, "\"build_floor\"", false),
            (true, false, "null", false),
        ] {
            let text = format!(r#"{{"clock_sane":{sane},"tls_ready":{tls},"source":{source}}}"#);
            fs::write(&p, &text).unwrap();
            assert_eq!(clock_dates(&p), dates, "{text}");
            assert_eq!(clock_trusted(&p), tls, "{text}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    fn undated(boot: &str, started_mono_ms: u64) -> Undated {
        Undated {
            play: s(1).play,
            boot: boot.into(),
            started_mono_ms,
            user: None,
        }
    }

    #[test]
    fn plays_of_an_earlier_start_are_dated_in_order_before_this_one() {
        let now = 1_800_000_000;
        let plays = vec![
            undated("a", 5_000),
            undated("b", 10_000),
            undated("b", 910_000),
            undated("c", 40_000),
        ];
        let times: Vec<i64> = date(plays, "c", 100_000, now)
            .iter()
            .map(|(s, _)| s.timestamp)
            .collect();
        // This start was 100 s ago; a play lasts 200 s.
        let b = now - 100 - 200;
        assert_eq!(times, [b - 900 - 200, b - 900, b, now - 60]);
    }

    #[test]
    fn undated_plays_are_kept_in_a_file_of_their_own() {
        let root = dir("undated");
        let lines = Lines::new(root.join("state/scrobbles-undated.jsonl"));
        assert!(lines.is_empty());
        let plays = [undated("a", 1), undated("b", 2)];
        for play in &plays {
            lines.push(play).unwrap();
        }
        assert_eq!(lines.load(), plays);
        lines.replace(&plays[1..]).unwrap();
        assert_eq!(lines.load(), plays[1..]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_torn_log_line_does_not_swallow_the_next_play() {
        let dir = std::env::temp_dir().join(format!("reborn-torn-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(LOG_NAME), "#AUDIOSCROBBLER/1.1\nArtist\tAlb").unwrap();
        let play = Scrobble {
            play: Play::default(),
            timestamp: 1_792_000_000,
        };
        append_log(&dir, "test", &play).unwrap();
        append_log(&dir, "test", &play).unwrap();
        let text = fs::read_to_string(dir.join(LOG_NAME)).unwrap();
        let whole = log_line(&play);
        assert_eq!(
            text.lines()
                .filter(|l| *l == whole.trim_end_matches('\n'))
                .count(),
            2,
            "{text:?}"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
