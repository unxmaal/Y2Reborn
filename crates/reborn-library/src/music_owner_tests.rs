//! Scans while internal storage's songs are not all the player's yet.
use super::*;
use std::os::unix::fs::PermissionsExt;

struct Home {
    root: PathBuf,
    db: Database,
    scanner: Scanner,
    internal: Source,
    card: Source,
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

impl Home {
    /// Two songs on internal storage, one on a card.
    fn new(name: &str) -> Home {
        let root = std::env::temp_dir().join(format!("reborn-owner-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let tone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        for song in ["internal/A/1.flac", "internal/B/2.flac", "card/C/3.flac"] {
            let song = root.join(song);
            fs::create_dir_all(song.parent().unwrap()).unwrap();
            fs::copy(&tone, song).unwrap();
        }
        let source = |id: &str, kind, folder: &str| Source {
            id: id.into(),
            kind,
            root: root.join(folder),
            online: true,
            mount: "test".into(),
            mount_id: mount_id(&root.join(folder)),
        };
        let internal = source("internal", MediaSource::Internal, "internal");
        let card = source("uuid:TEST", MediaSource::SdCard("TEST".into()), "card");
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
        db.sources(vec![internal.clone(), card.clone()]).unwrap();
        let scanner = Scanner::spawn(db.clone(), log).unwrap();
        Home {
            root,
            db,
            scanner,
            internal,
            card,
        }
    }

    fn both(&self) -> Vec<Source> {
        vec![self.internal.clone(), self.card.clone()]
    }

    fn inside(&self) -> Vec<Source> {
        vec![self.internal.clone()]
    }

    fn ended(&self) -> ScanMetrics {
        let wait = Duration::from_secs(30);
        let stats = self.scanner.results.recv_timeout(wait).unwrap().unwrap();
        while !self.scanner.idle() {
            thread::sleep(Duration::from_millis(1));
        }
        stats
    }

    fn nothing_runs(&self) -> bool {
        self.scanner.idle() && self.scanner.results.try_recv().is_err()
    }

    fn songs(&self) -> Vec<String> {
        let tracks = self.db.catalog().unwrap();
        let tracks = tracks.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut names: Vec<_> = tracks.unwrap().into_iter().map(|t| t.filename).collect();
        names.sort();
        names
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.scanner.stop();
        let _ = self.db.shutdown(Duration::from_secs(5));
        set_mode(&self.root.join("internal/A/1.flac"), 0o644);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn internal_storage_waits_whatever_scan_is_asked_for() {
    let home = Home::new("waits");
    home.scanner.hold(true);
    home.scanner.scan(home.inside()).unwrap();
    home.scanner.scan_all(home.inside()).unwrap();
    home.scanner.rebuild(home.inside()).unwrap();
    assert!(home.nothing_runs() && home.scanner.owes());
    assert_eq!(home.scanner.internal_scans(), 0);
    home.scanner.hold(false);
    assert!(home.nothing_runs(), "the end alone starts nothing");
    home.scanner.scan(home.inside()).unwrap();
    assert_eq!(home.ended().rescanned, 2);
    assert_eq!(home.scanner.internal_scans(), 1);
    assert!(home.nothing_runs() && !home.scanner.owes(), "one for all");
}

#[test]
fn a_rebuild_that_waited_is_one_when_it_runs() {
    let home = Home::new("rebuild");
    home.scanner.scan(home.inside()).unwrap();
    assert_eq!(home.ended().rescanned, 2);
    home.scanner.hold(true);
    home.scanner.rebuild(home.inside()).unwrap();
    home.scanner.scan(home.inside()).unwrap();
    home.scanner.hold(false);
    home.scanner.scan(home.inside()).unwrap();
    assert_eq!(home.ended().rescanned, 2);
}

#[test]
fn the_card_is_scanned_meanwhile() {
    let home = Home::new("card");
    home.scanner.hold(true);
    home.scanner.scan(home.both()).unwrap();
    assert_eq!(home.ended().discovered, 1);
    assert_eq!(home.songs(), ["3.flac"]);
    assert_eq!(home.scanner.internal_scans(), 0);
    // Pulled and put in again: internal storage still waits.
    home.scanner.scan(home.inside()).unwrap();
    assert!(home.nothing_runs());
    home.scanner.rebuild(home.both()).unwrap();
    assert_eq!(home.ended().reused, 1, "not read twice");
    assert!(home.scanner.owes());
    home.scanner.hold(false);
    home.scanner.scan(home.both()).unwrap();
    assert_eq!(home.ended().discovered, 3);
    assert!(!home.scanner.owes());
}

#[test]
fn a_scan_that_waits_is_not_lost_to_a_sleep() {
    let home = Home::new("sleep");
    home.scanner.hold(true);
    home.scanner.scan(home.inside()).unwrap();
    assert!(home.scanner.quiesce(), "it holds no sleep off");
    home.scanner.hold(false);
    assert!(home.scanner.scan(home.inside()).is_err());
    assert!(home.scanner.owes());
    home.scanner.resume();
    home.scanner.scan(home.inside()).unwrap();
    assert_eq!(home.ended().rescanned, 2);
    assert!(!home.scanner.owes());
}

#[test]
fn a_song_noted_as_unreadable_is_opened_again() {
    let home = Home::new("noted");
    let song = home.root.join("internal/A/1.flac");
    set_mode(&song, 0);
    home.scanner.scan(home.inside()).unwrap();
    assert_eq!(home.ended().unreadable, 1);
    set_mode(&song, 0o644);
    home.scanner.scan_all(home.inside()).unwrap();
    assert_eq!(home.ended().unreadable, 1, "its time is the same");
    home.scanner.owe();
    home.scanner.scan(home.inside()).unwrap();
    let stats = home.ended();
    // Only that one: this is no rebuild.
    assert_eq!((stats.rescanned, stats.unreadable), (1, 0));
    assert_eq!(home.songs(), ["1.flac", "2.flac"]);
}

#[test]
fn a_folder_noted_with_unreadable_songs_is_read_again_and_no_other() {
    let home = Home::new("folder");
    let song = home.root.join("internal/A/1.flac");
    let log = Observer::new(&home.root.join("logs2")).unwrap();
    let scan = |sources: &[Source]| {
        platform_tests::scan_sources(
            &home.db,
            sources,
            &log,
            &AtomicBool::new(false),
            |_| true,
            ScanMode::Quick,
            |_| Some(7),
            &mut Unreadable::default(),
        )
        .unwrap()
    };
    set_mode(&song, 0);
    fs::write(home.root.join("card/C/bad.flac"), b"no song").unwrap();
    scan(&home.both());
    set_mode(&song, 0o644);
    // As a player that was restarted: nothing noted but the folders.
    assert_eq!(scan(&home.both()).rescanned, 0);
    home.db.doubt_unreadable("internal".into()).unwrap();
    let stats = scan(&home.both());
    assert_eq!((stats.rescanned, stats.unreadable), (1, 1));
    // The two roots, B and the card's folder, bad song and all.
    assert_eq!(stats.folders_skipped, 4);
    assert_eq!(home.songs(), ["1.flac", "2.flac", "3.flac"]);
}

#[test]
fn a_song_that_cannot_be_opened_yet_stays_in_the_library() {
    let home = Home::new("stays");
    let song = home.root.join("internal/A/1.flac");
    home.scanner.scan(home.inside()).unwrap();
    home.ended();
    // Changed and not the player's any more, so that its row is of no use to the scan.
    fs::write(&song, b"another").unwrap();
    set_mode(&song, 0);
    // A quick scan notices it only when the free space has changed as well.
    home.scanner.scan_all(home.inside()).unwrap();
    let stats = home.ended();
    assert_eq!((stats.unreadable, stats.removed), (1, 0));
    assert_eq!(home.songs(), ["1.flac", "2.flac"]);
    // A folder that cannot be entered either.
    let folder = song.parent().unwrap();
    set_mode(folder, 0);
    home.scanner.scan_all(home.inside()).unwrap();
    let stats = home.ended();
    set_mode(folder, 0o755);
    assert_eq!((stats.complete, stats.removed), (false, 0));
    assert_eq!(home.songs(), ["1.flac", "2.flac"]);
}
