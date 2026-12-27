//! Files that crash, hang or bloat the reader, through a test-only reader in a real child process.
use super::*;
use crate::*;
use reborn_observability::RING_LIMIT;

/// Runs this test binary as the helper: its stderr is the pipe (libtest prints to stdout), and
/// descriptor 7 is one the player forgot to close on exec.
const HELPER: &str = "REBORN_TEST_PARENT=$1 exec \"$0\" --exact tag_helper::tests::helper_child \
    --nocapture 2>&1 >/dev/null 7</etc/passwd";

#[test]
fn helper_child() {
    let Ok(parent) = std::env::var("REBORN_TEST_PARENT") else {
        return;
    };
    std::panic::set_hook(Box::new(|_| {}));
    let _ = serve(parent.parse().unwrap(), io::stdin(), io::stderr(), faulty);
}

/// The reader with faults, by file name; a real FLAC under such a name is read.
fn faulty(path: &Path) -> TagRead {
    let mut head = [0; 4];
    let read = fs::File::open(path).and_then(|mut f| f.read_exact(&mut head));
    if read.is_ok() && head == *b"fLaC" {
        return read_tags(path, None);
    }
    let say = |bytes: &[u8]| io::stderr().write_all(bytes).unwrap();
    match path.file_stem().and_then(OsStr::to_str).unwrap_or("") {
        "abort" => std::process::abort(),
        "overflow" => TagRead::Fatal(deeper(1).to_string()),
        "hang" => loop {
            thread::sleep(LOOK);
        },
        "eat" => {
            let mut eaten = Vec::new();
            // Taken, not filled: a slow machine meets the memory limit before the time limit.
            while eaten.len() < 64 {
                let mut block: Vec<u8> = Vec::new();
                if block.try_reserve_exact(16 << 20).is_err() {
                    std::process::abort();
                }
                eaten.push(std::hint::black_box(block));
            }
            failed("ate 1 GB".into())
        }
        "panic" => panic!("planted"),
        "slow" => {
            thread::sleep(Duration::from_millis(300));
            failed("slow".into())
        }
        "write" => failed(format!("{:?}", fs::write("/tmp/helper-wrote", b"x"))),
        "junk" => {
            say(b"\x04\0\0\0{]}!");
            loop {
                thread::sleep(LOOK);
            }
        }
        "huge" => {
            say(&[0xff; 64]);
            loop {
                thread::sleep(LOOK);
            }
        }
        "cut" => {
            say(b"\x40\0\0\0{\"Par");
            std::process::exit(0)
        }
        _ => read_tags(path, None),
    }
}
#[allow(unconditional_recursion)] // The planted stack overflow.
fn deeper(n: u64) -> u64 {
    let pad = std::hint::black_box([n; 512]);
    deeper(n + 1) + pad[7]
}

struct Card {
    root: PathBuf,
    media: PathBuf,
    source: Source,
    db: Database,
    log: Observer,
    unreadable: Unreadable,
}
impl Card {
    fn new(label: &str) -> Self {
        let name = format!("reborn-helper-{label}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&root);
        let media = root.join("media");
        fs::create_dir_all(&media).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
        let source = Source {
            id: "card".into(),
            kind: MediaSource::Internal,
            root: media.clone(),
            online: true,
            mount: "test".into(),
            mount_id: None,
        };
        db.sources(vec![source.clone()]).unwrap();
        Self {
            root,
            media,
            source,
            db,
            log,
            unreadable: Unreadable::default(),
        }
    }
    fn with(self, faults: &[&str]) -> Self {
        for name in ["a.flac", "z.mp3"] {
            let tone = fixtures().join("tone").with_extension(&name[2..]);
            fs::copy(tone, self.media.join(name)).unwrap();
        }
        for name in faults {
            fs::write(self.media.join(name), b"planted").unwrap();
        }
        self
    }
    /// Helpers of this card only: its path is in their environment.
    fn helpers(&self, limit: Duration) -> Helpers {
        let script = format!("REBORN_TEST_CARD_ROOT={} {HELPER}", self.root.display());
        let exe = std::env::current_exe().unwrap();
        Helpers::start_with(
            "/bin/sh",
            ["-c".into(), script.into(), exe.into_os_string()],
            limit,
        )
    }
    fn scan(&mut self, helpers: &mut Helpers) -> ScanMetrics {
        self.scan_until(helpers, &AtomicBool::new(false)).unwrap()
    }
    fn scan_until(&mut self, how: &mut Helpers, stop: &AtomicBool) -> Result<ScanMetrics, String> {
        let source = std::slice::from_ref(&self.source);
        let (db, log, bad) = (&self.db, &self.log, &mut self.unreadable);
        scan_with(
            db,
            source,
            log,
            stop,
            |_| true,
            ScanMode::Walk,
            |_| None,
            bad,
            how,
        )
    }
    fn rows(&self) -> Vec<Track> {
        let mut rows = self.db.catalog().unwrap().recv().unwrap().unwrap();
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        rows
    }
    fn names(&self) -> Vec<String> {
        self.rows().into_iter().map(|t| t.filename).collect()
    }
    /// The logged events named `event`, as text. The observer has each at once, the file only when
    /// its writer, a thread of its own, comes to it: in order, so the last one is waited for.
    fn logged(&self, event: &str) -> Vec<String> {
        let told = self.log.events(usize::MAX, None, None, None);
        let last = told.iter().rfind(|e| e.event == event);
        let last = last.map(|e| serde_json::to_string(e).unwrap());
        let quoted = format!("\"{event}\"");
        let mut lines = Vec::new();
        eventually(&format!("{event} in the log file"), || {
            let text =
                fs::read_to_string(self.root.join("logs/reborn-current.jsonl")).unwrap_or_default();
            let named = text.lines().filter(|l| l.contains(&quoted));
            lines = named.map(str::to_owned).collect();
            last.as_ref().is_none_or(|last| lines.contains(last))
        });
        lines
    }
    fn alive(&self) -> Vec<PathBuf> {
        helpers_of(&self.root)
    }
    /// Ask the reader alone for these files (made here, `len` bytes each).
    fn pending(&self, names: &[&str], len: u64) -> Vec<Pending> {
        let file = |name: &&str| {
            let path = self.media.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::File::create(&path).unwrap().set_len(len).unwrap();
            let stamp = FileStamp {
                path: path.clone(),
                size: len,
                mtime: 0,
                metadata: fs::metadata(&path).ok(),
            };
            (stamp, (String::new(), path.clone(), 0, 0), path)
        };
        names.iter().map(file).collect()
    }
}
impl Drop for Card {
    fn drop(&mut self) {
        self.db.stop();
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures")
}
/// Live processes started for `root`.
fn helpers_of(root: &Path) -> Vec<PathBuf> {
    let mark = format!("REBORN_TEST_CARD_ROOT={}\0", root.display()).into_bytes();
    let ours = |p: &PathBuf| {
        fs::read(p.join("environ")).is_ok_and(|e| e.windows(mark.len()).any(|w| w == mark))
    };
    let all = fs::read_dir("/proc").unwrap().flatten().map(|e| e.path());
    all.filter(ours).collect()
}
/// Ended children nobody reaped; other tests' children are ones for a moment only.
fn zombies() -> bool {
    let mine = std::process::id().to_string();
    let all = fs::read_dir("/proc").unwrap().flatten();
    all.filter_map(|p| fs::read_to_string(p.path().join("stat")).ok())
        .filter_map(|stat| stat.rsplit(')').next().map(str::to_owned))
        .any(|stat| stat.starts_with(&format!(" Z {mine} ")))
}
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}
const LONG: Duration = Duration::from_secs(60);
const SHORT: Duration = Duration::from_secs(5);

#[test]
fn every_fixture_gives_the_same_rows_through_helpers() {
    let mut card = Card::new("same");
    for entry in fs::read_dir(fixtures()).unwrap().flatten() {
        if entry.path().is_file() {
            fs::copy(entry.path(), card.media.join(entry.file_name())).unwrap();
        }
    }
    let mut found = |helped: bool| {
        card.db.stop();
        card.db =
            Database::spawn(card.root.join(format!("{helped}.db")), card.log.clone()).unwrap();
        card.db.sources(vec![card.source.clone()]).unwrap();
        card.unreadable.clear();
        let mut how = if helped {
            card.helpers(LONG)
        } else {
            Helpers::default()
        };
        let stats = card.scan(&mut how);
        assert_eq!(stats.helper_starts > 0, helped);
        assert!(card.alive().is_empty(), "a helper outlived its scan");
        let rows = card.rows().into_iter().map(|mut t| {
            t.added = 0;
            serde_json::to_string(&t).unwrap()
        });
        (rows.collect::<Vec<_>>(), stats.unreadable, stats.complete)
    };
    let inside = found(false);
    assert!(inside.0.len() > 30);
    assert_eq!(found(true), inside);
}

#[test]
fn a_file_that_ends_the_reader_costs_that_file_and_is_not_read_again_until_it_changes() {
    let faults = [
        "abort", "overflow", "eat", "hang", "panic", "junk", "huge", "cut",
    ];
    let files = faults.map(|f| format!("{f}.flac"));
    let mut card = Card::new("faults").with(&files.each_ref().map(String::as_str));
    let mut how = card.helpers(SHORT);
    let first = card.scan(&mut how);
    assert_eq!(card.names(), ["a.flac", "z.mp3"]);
    assert_eq!((first.unreadable, first.complete), (8, true));
    let told = card.logged("file_failed");
    // The overflow's own message lands on this test's pipe, so its reason is not looked at.
    for (fault, why) in faults.iter().zip([
        "signal: 6",
        "",
        "signal: 6",
        "longer than 5 s",
        "planted",
        "nonsense",
        "nonsense",
        "stopped",
    ]) {
        let line = told.iter().find(|l| l.contains(&format!("{fault}.flac")));
        assert!(line.is_some_and(|l| l.contains(why)), "{fault}: {line:?}");
    }
    let again = card.scan(&mut how);
    assert_eq!((again.unreadable, again.helper_starts), (8, 0));
    eventually("every helper reaped", || !zombies());
    fs::copy(fixtures().join("tone.flac"), card.media.join("abort.flac")).unwrap();
    assert_eq!(card.scan(&mut how).unreadable, 7);
    assert_eq!(card.names(), ["a.flac", "abort.flac", "z.mp3"]);
}

#[test]
fn a_helper_that_cannot_start_leaves_the_scan_as_it_was_and_is_told_once() {
    let mut card = Card::new("no-start").with(&[]);
    for exe in ["/nonexistent/reborn", "/bin/false", "/bin/echo"] {
        card.log = Observer::new(&card.root.join("logs")).unwrap();
        let before = card.logged("tag_helper_unavailable").len();
        let mut how = Helpers::start_with(exe, [], LONG);
        for _ in 0..2 {
            for name in ["a.flac", "z.mp3"] {
                let file = fs::File::options().append(true).open(card.media.join(name));
                file.unwrap().write_all(b" ").unwrap();
            }
            let stats = card.scan(&mut how);
            assert_eq!((stats.rescanned, stats.complete), (2, true), "{exe}");
        }
        assert_eq!(
            card.logged("tag_helper_unavailable").len(),
            before + 1,
            "{exe}"
        );
    }
}

#[test]
fn a_card_full_of_bad_files_ends_the_scan_early_and_the_next_goes_on() {
    let names: Vec<String> = (0..20).map(|n| format!("{n:02}/abort.flac")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut card = Card::new("many");
    card.pending(&names, 7);
    card = card.with(&[]);
    let mut how = card.helpers(LONG);
    let first = card.scan(&mut how);
    assert!(!first.complete);
    assert!(first.helper_starts <= MAX_LOST as u64 + 3);
    let second = card.scan(&mut how);
    assert_eq!((second.complete, second.unreadable), (true, 20));
    assert_eq!(card.names(), ["a.flac", "z.mp3"]);
}

/// The log drops an event after ten equal ones, and the path does not make them unequal.
#[test]
fn every_broken_song_of_a_scan_can_be_found_in_the_log() {
    let names: Vec<String> = (0..60).map(|n| format!("song {n:02}.flac")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut card = Card::new("named").with(&names);
    let mut how = card.helpers(LONG);
    assert_eq!(card.scan(&mut how).unreadable, 60);
    let told = card.log.events(RING_LIMIT, Some("scanner"), None, None);
    let told = serde_json::to_string(&told).unwrap();
    let missing: Vec<_> = names.iter().filter(|n| !told.contains(**n)).collect();
    assert!(missing.is_empty(), "never named: {missing:?}");
}

#[test]
fn thousands_of_broken_songs_take_a_few_lines_and_the_rest_is_counted() {
    let card = Card::new("counted");
    let long = "x".repeat(200);
    let key = |n: usize| {
        let path = card.media.join(format!("{long}/{n:04}.mp3"));
        ("card".to_owned(), path, 7, 0)
    };
    let failed: Vec<UnreadableKey> = (0..3000).map(key).collect();
    name_failed(&card.log, 1, &card.source, &failed);
    let told = card.log.events(RING_LIMIT, Some("scanner"), None, None);
    assert_eq!(told.len(), NAMED_LINES);
    let named = |e: &reborn_observability::LogEvent| e.fields["files"].as_array().map(Vec::len);
    let named: usize = told.iter().map(|e| named(e).expect("not cut")).sum();
    let last = &told.last().unwrap().fields;
    assert!(named > 50);
    assert_eq!(last["not_named"], 3000 - named);
}

/// A name an old computer wrote: not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn a_broken_song_with_an_odd_name_does_not_end_the_scan() {
    use std::os::unix::ffi::OsStrExt;
    let mut card = Card::new("odd").with(&[]);
    let odd = std::ffi::OsStr::from_bytes(b"caf\xe9.flac");
    fs::write(card.media.join(odd), b"planted").unwrap();
    let mut how = card.helpers(LONG);
    let stats = card.scan(&mut how);
    assert_eq!(card.names(), ["a.flac", "z.mp3"], "{stats:?}");
    assert_eq!(stats.unplayable["name"], 1);
    // The log line itself takes such a name too.
    let failed = [("card".to_owned(), card.media.join(odd), 7, 0)];
    name_failed(&card.log, 1, &card.source, &failed);
    let told = card.log.events(RING_LIMIT, Some("scanner"), None, None);
    let told = serde_json::to_string(&told).unwrap();
    assert!(told.contains("caf"), "{stats:?}: {told}");
}

#[test]
fn a_stop_ends_a_hanging_helper_at_once() {
    let mut card = Card::new("stop").with(&["hang.flac"]);
    let (root, stop) = (card.root.clone(), AtomicBool::new(false));
    let started = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| {
            eventually("a helper", || !helpers_of(&root).is_empty());
            stop.store(true, Ordering::Relaxed);
        });
        let mut how = card.helpers(LONG);
        let ended = card.scan_until(&mut how, &stop);
        assert_eq!(ended.unwrap_err(), "scan cancelled");
    });
    assert!(started.elapsed() < LONG / 2, "it waited for the time limit");
    assert!(card.alive().is_empty());
}

#[test]
fn sleep_is_ready_only_when_no_helper_is_left() {
    let card = Card::new("sleep").with(&["hang.flac"]);
    let how = card.helpers(SHORT);
    let scanner = Scanner::spawn_with(card.db.clone(), card.log.clone(), how).unwrap();
    scanner.scan(vec![card.source.clone()]).unwrap();
    eventually("a helper", || !card.alive().is_empty());
    assert!(!scanner.quiesce(), "asleep in the middle of a batch");
    eventually("the scan's end", || scanner.quiesce());
    assert!(card.alive().is_empty());
    card.db.prepare_sleep(Duration::from_secs(2)).unwrap();
    assert!(scanner.results.recv().unwrap().unwrap().complete);
}

#[test]
fn a_card_that_goes_takes_its_helpers_along() {
    let card = Card::new("gone");
    let pending = card.pending(&["hang.flac", "b/hang.flac"], 7);
    let mut how = card.helpers(LONG);
    let mut reader = TagReader::new(&mut how, 2, &card.log);
    let here = || card.alive().is_empty();
    let reads = reader.read(&pending, &AtomicBool::new(false), &here);
    assert!(reads.iter().all(|r| matches!(r, TagRead::Unread)));
    assert!(card.alive().is_empty());
}

#[test]
fn the_helper_holds_three_descriptors_and_can_write_no_file() {
    let card = Card::new("bare");
    let mut how = card.helpers(LONG);
    let mut reader = TagReader::new(&mut how, 1, &card.log);
    let stop = AtomicBool::new(false);
    let pending = card.pending(&["write.flac", "b/other.flac"], 7);
    let reads = reader.read(&pending, &stop, &|| true);
    assert!(matches!(&reads[0], TagRead::Failed { error, .. } if error.contains("SIGXFSZ")));
    let helper = card.alive().pop().unwrap();
    assert_eq!(fs::read_dir(helper.join("fd")).unwrap().count(), 3);
    let first_to_go = fs::read_to_string(helper.join("oom_score_adj")).unwrap();
    assert_eq!(first_to_go.trim(), "1000");
    let limits = fs::read_to_string(helper.join("limits")).unwrap();
    let core = limits.lines().find(|l| l.starts_with("Max core")).unwrap();
    assert_eq!(core.split_whitespace().nth(4), Some("1"), "{core}");
}

#[test]
fn a_file_changed_since_the_walk_is_read_again_and_no_gain_breaks_an_answer() {
    let card = Card::new("changed");
    let pending = card.pending(&["song.flac"], 7);
    fs::copy(fixtures().join("tone.flac"), &pending[0].2).unwrap();
    let mut how = card.helpers(LONG);
    let mut reads = TagReader::new(&mut how, 1, &card.log).read(&pending, &false.into(), &|| true);
    let Some(TagRead::Parsed {
        mut metadata,
        elapsed_us,
        changed: true,
    }) = reads.pop()
    else {
        panic!("the change was missed");
    };
    metadata.track_gain_db = f64::NAN;
    let sent = without_gains(TagRead::Parsed {
        metadata,
        elapsed_us,
        changed: true,
    });
    let sent = serde_json::to_vec(&sent).unwrap();
    assert!(serde_json::from_slice::<TagRead>(&sent).is_ok());
}

#[test]
fn two_heavy_books_are_never_read_at_once() {
    let card = Card::new("heavy");
    let pending = card.pending(&["slow.m4b", "b/slow.m4b"], HEAVY_MP4_BYTES);
    let mut how = card.helpers(LONG);
    let started = Instant::now();
    let reads = TagReader::new(&mut how, 2, &card.log).read(&pending, &false.into(), &|| true);
    assert!(started.elapsed() >= Duration::from_millis(600));
    assert!(reads
        .iter()
        .all(|r| matches!(r, TagRead::Failed { error, .. } if error == "slow")));
}

/// The player of the next test: scans one hanging file until it is killed.
#[test]
fn player_child() {
    let Ok(root) = std::env::var("REBORN_TEST_PLAYER_ROOT") else {
        return;
    };
    let mut card = Card::new("player").with(&["hang.flac"]);
    let real = std::mem::replace(&mut card.root, root.into());
    let mut how = card.helpers(LONG);
    card.root = real;
    card.scan(&mut how);
}
#[test]
fn no_helper_outlives_a_killed_player() {
    let card = Card::new("orphan");
    let mut player = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tag_helper::tests::player_child"])
        .env("REBORN_TEST_PLAYER_ROOT", &card.root)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    eventually("a helper", || !card.alive().is_empty());
    player.kill().unwrap();
    player.wait().unwrap();
    eventually("the helper's end", || card.alive().is_empty());
}
