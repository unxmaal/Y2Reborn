//! The built player as a tag helper: the same songs as a scan that reads the tags itself.
use reborn_core::{MediaSource, Source};
use reborn_library::{tag_helper::Helpers, Database, Scanner};
use reborn_observability::Observer;
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn songs(root: &Path, name: &str, helpers: Helpers) -> (Vec<String>, u64) {
    let log = Observer::new(&root.join("logs")).unwrap();
    let db = Database::spawn(root.join(name), log.clone()).unwrap();
    let source = Source {
        id: "card".into(),
        kind: MediaSource::Internal,
        root: root.join("media"),
        online: true,
        mount: "test".into(),
        mount_id: None,
    };
    db.sources(vec![source.clone()]).unwrap();
    let scanner = Scanner::spawn_with(db.clone(), log.clone(), helpers).unwrap();
    scanner.scan(vec![source]).unwrap();
    let stats = scanner.results.recv_timeout(Duration::from_secs(60));
    let mut tracks = db.catalog().unwrap().recv().unwrap().unwrap();
    db.stop();
    written(&log, root);
    tracks.sort_by(|a, b| a.path.cmp(&b.path));
    let line = |t: &reborn_core::Track| format!("{} {} {}", t.filename, t.title, t.duration_ms);
    let starts = stats.unwrap().unwrap().helper_starts;
    (tracks.iter().map(line).collect(), starts)
}

/// Waits until all that was logged is in the file: its writer is a thread of its own.
fn written(log: &Observer, root: &Path) {
    let last = log.events(1, None, None, None).pop().unwrap();
    let last = serde_json::to_string(&last).unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    let file = root.join("logs/reborn-current.jsonl");
    while !fs::read_to_string(&file).is_ok_and(|text| text.lines().any(|l| l == last)) {
        assert!(Instant::now() < until, "never in the log file: {last}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_player_binary_reads_tags_as_a_helper() {
    let root = std::env::temp_dir().join(format!("reborn-player-helper-{}", std::process::id()));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures");
    fs::create_dir_all(root.join("media")).unwrap();
    for name in ["tone.flac", "tone.mp3", "tone.m4a", "book-series.m4b"] {
        fs::copy(fixtures.join(name), root.join("media").join(name)).unwrap();
    }
    let (inside, none) = songs(&root, "inside.db", Helpers::default());
    let (helped, starts) = songs(
        &root,
        "helped.db",
        Helpers::of(env!("CARGO_BIN_EXE_reborn")),
    );
    let log = fs::read_to_string(root.join("logs/reborn-current.jsonl")).unwrap();
    fs::remove_dir_all(&root).unwrap();
    assert_eq!((inside.len(), none), (4, 0));
    assert!((1..=3).contains(&starts), "{starts} helpers");
    assert!(log.contains("scan_completed") && !log.contains("tag_helper_unavailable"));
    assert_eq!(helped, inside);
}
