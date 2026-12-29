//! Behavior and failure tests for the bounded scanner and resident catalog.
use super::*;
use std::process::{Command, Stdio};

/// A scan that reads the tags in this process.
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_sources(
    db: &Database,
    sources: &[Source],
    log: &Observer,
    stop: &AtomicBool,
    identity_is_current: impl Fn(&Source) -> bool,
    mode: ScanMode,
    fingerprint: impl Fn(&Path) -> Option<u64>,
    unreadable: &mut Unreadable,
) -> Result<ScanMetrics, String> {
    let mut helpers = tag_helper::Helpers::default();
    scan_with(
        db,
        sources,
        log,
        stop,
        identity_is_current,
        mode,
        fingerprint,
        unreadable,
        &mut helpers,
    )
}
fn scratch(label: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("reborn-platform-db-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}
fn fixture(i: usize, source: &str) -> Track {
    Track {
        source_id: source.into(),
        path: format!("/media/sd/{i:05}.flac").into(),
        title: "Same title".into(),
        artist: "Same artist".into(),
        album: "Same album".into(),
        size: 123,
        mtime: 456,
        ..Default::default()
    }
}
fn source(id: &str) -> Source {
    Source {
        id: id.into(),
        root: "/media/sd".into(),
        kind: MediaSource::Internal,
        online: true,
        mount: "test".into(),
        mount_id: None,
    }
}
fn seeded(root: &Path) -> Connection {
    let c = open(&root.join("library.db")).unwrap();
    c.execute(
        "INSERT INTO sources VALUES('one','/media/sd',1),('two','/media/sd',0)",
        [],
    )
    .unwrap();
    c
}
fn count(c: &Connection) -> i64 {
    c.query_row("SELECT count(*) FROM tracks WHERE deleted=0", [], |r| {
        r.get(0)
    })
    .unwrap()
}
#[test]
fn sleep_barrier_drains_fifo_work_and_refuses_an_open_transaction() {
    let root = scratch("sleep-barrier");
    let db = Database::spawn(
        root.join("library.db"),
        Observer::new(&root.join("logs")).unwrap(),
    )
    .unwrap();
    db.sources(vec![source("sleep-source")]).unwrap();
    db.prepare_sleep(Duration::from_secs(2)).unwrap();
    let c = Connection::open(root.join("library.db")).unwrap();
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM sources WHERE id='sleep-source'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    db.execute_test_sql("BEGIN IMMEDIATE".into()).unwrap();
    assert_eq!(
        db.prepare_sleep(Duration::from_secs(2)).unwrap_err(),
        "database_operation_active"
    );
    db.execute_test_sql("ROLLBACK".into()).unwrap();
    db.prepare_sleep(Duration::from_secs(2)).unwrap();
    db.begin_scan("sleep-source".into()).unwrap();
    assert_eq!(
        db.prepare_sleep(Duration::from_secs(2)).unwrap_err(),
        "database_operation_active"
    );
    db.shutdown(Duration::from_secs(2)).unwrap();
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn fifty_thousand_catalog_has_no_cap_or_duplicate_boundary_rows() {
    let root = scratch("large");
    let mut c = seeded(&root);
    for offset in (0..25_000).step_by(64) {
        let end = (offset + 64).min(25_000);
        // Identical sort keys and paths across media exercise the rowid cursor.
        for id in ["one", "two"] {
            batch(&mut c, (offset..end).map(|i| fixture(i, id)).collect(), 1).unwrap();
        }
    }
    let tracks = catalog(&mut c).unwrap();
    assert_eq!(tracks.len(), 50_000);
    let identities: std::collections::BTreeSet<_> = tracks.iter().map(|t| t.id).collect();
    assert_eq!(identities.len(), 50_000);
    assert_eq!(tracks.iter().filter(|t| t.online).count(), 25_000);
    assert_eq!(
        list(
            &c,
            &Filter {
                limit: usize::MAX,
                ..Default::default()
            }
        )
        .unwrap()
        .len(),
        CATALOG_PAGE_SIZE
    );
    assert_eq!(validate(&c).unwrap()["tracks"], 50_000);
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn unchanged_presence_and_sources_do_not_mutate_persistent_rows() {
    let root = scratch("read-only-reuse");
    let mut c = seeded(&root);
    let t = fixture(0, "one");
    batch(&mut c, vec![t.clone()], 1).unwrap();
    // A permanent trigger makes any persistent metadata touch observable.
    c.execute_batch("CREATE TRIGGER refuse_track_update BEFORE UPDATE ON tracks BEGIN SELECT RAISE(ABORT,'redundant track update'); END;
        CREATE TRIGGER refuse_source_update BEFORE UPDATE ON sources BEGIN SELECT RAISE(ABORT,'redundant source update'); END;").unwrap();
    update_sources(
        &mut c,
        &[
            source("one"),
            Source {
                online: false,
                ..source("two")
            },
        ],
    )
    .unwrap();
    let before = c.total_changes();
    batch(&mut c, vec![t.clone()], 2).unwrap();
    assert_eq!(c.total_changes(), before);
    let fingerprint = FileStamp {
        path: t.path,
        size: t.size,
        mtime: t.mtime,
        metadata: None,
    };
    assert_eq!(
        probe(&mut c, "one", &[fingerprint], true).unwrap(),
        vec![true]
    );
    assert!(finish(&mut c, &source("one"), true).unwrap().verified);
    assert_eq!(count(&c), 1);
    assert_eq!(
        c.query_row("SELECT seen FROM tracks", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn same_path_on_replacement_media_does_not_reuse_or_prune_old_card() {
    let root = scratch("media");
    let mut c = seeded(&root);
    batch(&mut c, vec![fixture(0, "one")], 1).unwrap();
    let stamp = FileStamp {
        path: fixture(0, "two").path,
        size: 123,
        mtime: 456,
        metadata: None,
    };
    assert_eq!(probe(&mut c, "two", &[stamp], true).unwrap(), vec![false]);
    batch_tracked(&mut c, vec![fixture(0, "two")], 2, true).unwrap();
    update_sources(&mut c, &[source("two")]).unwrap();
    assert!(finish(&mut c, &source("two"), true).unwrap().verified);
    let tracks = catalog(&mut c).unwrap();
    assert_eq!(tracks.len(), 2);
    assert_ne!(tracks[0].id, tracks[1].id);
    assert!(tracks.iter().any(|t| t.source_id == "one" && !t.online));
    assert!(tracks.iter().any(|t| t.source_id == "two" && t.online));
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn sqlite_full_rolls_back_whole_batch_and_leaves_usable_library() {
    let root = scratch("sqlite-full");
    let mut c = seeded(&root);
    batch(&mut c, vec![fixture(0, "one")], 1).unwrap();
    let pages: i64 = c
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .unwrap();
    c.pragma_update(None, "max_page_count", pages).unwrap();
    let changes = (1..65)
        .map(|i| Track {
            title: "x".repeat(16_384),
            ..fixture(i, "one")
        })
        .collect();
    let error = batch_tracked(&mut c, changes, 2, true).unwrap_err();
    assert!(error.to_lowercase().contains("full"));
    assert_eq!(count(&c), 1);
    assert_eq!(
        c.query_row("SELECT count(*) FROM scan_seen", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(catalog(&mut c).unwrap()[0].title, "Same title");
    assert_eq!(validate(&c).unwrap()["quick_check"], "ok");
    drop(c);
    let c = open(&root.join("library.db")).unwrap();
    assert_eq!(count(&c), 1);
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn additive_migration_failure_rolls_back_and_is_not_quarantined() {
    let root = scratch("migration-failure");
    let c = seeded(&root);
    c.execute_batch("DROP INDEX tracks_browse; DROP INDEX tracks_browse_album;
        CREATE TABLE tracks_browse_album(evidence TEXT); INSERT INTO tracks_browse_album VALUES('preserve');").unwrap();
    drop(c);
    assert!(matches!(
        open(&root.join("library.db")),
        Err(OpenFailure::Migration(_))
    ));
    let log = Observer::new(&root.join("logs")).unwrap();
    assert!(Database::spawn(root.join("library.db"), log).is_err());
    let c = Connection::open(root.join("library.db")).unwrap();
    assert_eq!(
        c.query_row("SELECT evidence FROM tracks_browse_album", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "preserve"
    );
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='tracks_browse'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(!fs::read_dir(&root).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("corrupt")));
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn malformed_numeric_row_reports_error_without_destroying_other_rows() {
    let root = scratch("malformed");
    let mut c = seeded(&root);
    batch(&mut c, vec![fixture(0, "one"), fixture(1, "one")], 1).unwrap();
    c.execute("UPDATE tracks SET size=-1 WHERE id=2", [])
        .unwrap();
    assert!(catalog(&mut c).is_err());
    assert_eq!(count(&c), 2);
    assert_eq!(validate(&c).unwrap()["quick_check"], "ok");
    // A new valid scan can repair the row without quarantine or rebuild.
    batch(&mut c, vec![fixture(1, "one")], 2).unwrap();
    assert_eq!(catalog(&mut c).unwrap().len(), 2);
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn query_plans_seek_browse_identity_and_temp_presence_indexes() {
    let root = scratch("plans");
    let c = seeded(&root);
    let plans = |sql: &str| {
        let mut q = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        q.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n")
    };
    let ordered=plans(&format!("{SELECT} WHERE t.deleted=0 ORDER BY t.artist,t.album,t.disc,t.track,t.title,t.path LIMIT 64"));
    assert!(ordered.contains("tracks_browse"));
    assert!(!ordered.contains("TEMP B-TREE"));
    let artist=plans(&format!("{SELECT} WHERE t.deleted=0 AND t.artist='Same artist' ORDER BY t.artist,t.album,t.disc,t.track,t.title,t.path LIMIT 64"));
    assert!(artist.contains("SEARCH t USING INDEX tracks_browse"));
    assert!(!artist.contains("TEMP B-TREE"));
    let identity=plans("SELECT t.id FROM scan_candidates c LEFT JOIN tracks t ON t.source_id='one' AND t.path=c.path AND t.size=c.size AND t.mtime=c.mtime AND t.deleted=0 ORDER BY c.position");
    assert!(identity.contains("sqlite_autoindex_tracks_1"));
    let prune=plans("UPDATE tracks SET deleted=1 WHERE source_id='one' AND deleted=0 AND NOT EXISTS (SELECT 1 FROM scan_seen WHERE id=tracks.id)");
    assert!(prune.contains("sqlite_autoindex_tracks_1"));
    assert!(prune.contains("INTEGER PRIMARY KEY"));
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn crash_child() {
    let Some(root) = std::env::var_os("REBORN_DB_CRASH_FIXTURE") else {
        return;
    };
    let root = PathBuf::from(root);
    let c = open(&root.join("library.db")).unwrap();
    c.execute_batch("BEGIN IMMEDIATE; UPDATE tracks SET title='uncommitted',deleted=1;")
        .unwrap();
    fs::write(root.join("ready"), b"ready").unwrap();
    // Parent kills this process with a transaction open; no Drop rollback.
    loop {
        thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn process_death_during_update_recovers_committed_library_on_restart() {
    let root = scratch("process-death");
    let mut c = seeded(&root);
    batch(&mut c, vec![fixture(0, "one")], 1).unwrap();
    drop(c);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "platform_tests::crash_child"])
        .env("REBORN_DB_CRASH_FIXTURE", &root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !root.join("ready").exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let ready = root.join("ready").exists();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready);
    let mut c = open(&root.join("library.db")).unwrap();
    assert_eq!(count(&c), 1);
    assert_eq!(catalog(&mut c).unwrap()[0].title, "Same title");
    assert_eq!(validate(&c).unwrap()["quick_check"], "ok");
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn interrupted_scan_keeps_published_rows_and_retry_can_prune() {
    let root = scratch("scan-restart");
    let mut c = seeded(&root);
    batch(&mut c, vec![fixture(0, "one")], 1).unwrap();
    batch_tracked(&mut c, vec![fixture(1, "one")], 2, true).unwrap();
    // Scan disappears before Finish. Its TEMP presence cannot survive restart.
    drop(c);
    let mut c = open(&root.join("library.db")).unwrap();
    assert_eq!(count(&c), 2);
    assert_eq!(
        c.query_row("SELECT count(*) FROM scan_seen", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let t = fixture(1, "one");
    let stamp = FileStamp {
        path: t.path,
        size: t.size,
        mtime: t.mtime,
        metadata: None,
    };
    assert_eq!(probe(&mut c, "one", &[stamp], true).unwrap(), vec![true]);
    assert!(finish(&mut c, &source("one"), true).unwrap().verified);
    assert_eq!(count(&c), 1);
    drop(c);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn storage_cid_qualified_ids_keep_uuid_and_mount_identity_guards() {
    let hash = "a".repeat(64);
    assert!(sd_id_matches_uuid("uuid:volume", "volume"));
    assert!(sd_id_matches_uuid(
        &format!("uuid:cid:{hash}"),
        &format!("cid:{hash}")
    ));
    assert!(sd_id_matches_uuid(
        &format!("uuid:volume:cid:{hash}"),
        "volume"
    ));
    assert!(!sd_id_matches_uuid(
        &format!("uuid:other:cid:{hash}"),
        "volume"
    ));
    assert!(!sd_id_matches_uuid("uuid:volume:cid:bad", "volume"));
    let source = Source {
        id: format!("uuid:volume:cid:{hash}"),
        kind: MediaSource::SdCard("volume".into()),
        mount_id: Some(40),
        ..source("unused")
    };
    assert!(source_identity_matches_at(
        &source,
        "40 1 179:1 / /media/sd rw - vfat /dev/mmcblk0p1 rw\n"
    ));
    assert!(!source_identity_matches_at(
        &source,
        "58 1 179:1 / /media/sd rw - vfat /dev/mmcblk0p1 rw\n"
    ));
    let uuidless = Source {
        id: format!("uuid:cid:{hash}"),
        kind: MediaSource::SdCard(format!("cid:{hash}")),
        ..source
    };
    assert!(source_identity_matches_at(
        &uuidless,
        "40 1 179:1 / /media/sd rw - vfat /dev/mmcblk0p1 rw\n"
    ));
}

#[test]
fn schema_enforces_source_foreign_keys_and_preserves_connection_policy() {
    let root = scratch("schema-policy");
    let mut c = seeded(&root);
    assert_eq!(
        c.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    for (pragma, expected) in [
        ("foreign_keys", 1),
        ("synchronous", 1),
        ("cache_size", -2048),
        ("temp_store", 2),
        ("wal_autocheckpoint", 1000),
    ] {
        assert_eq!(
            c.pragma_query_value(None, pragma, |r| r.get::<_, i64>(0))
                .unwrap(),
            expected
        );
    }
    let error = batch(&mut c, vec![fixture(0, "missing-source")], 1).unwrap_err();
    assert!(error.to_lowercase().contains("foreign key"));
    assert_eq!(count(&c), 0);
    batch(&mut c, vec![fixture(0, "one")], 1).unwrap();
    assert!(c.execute("UPDATE tracks SET title=NULL", []).is_err());
    assert_eq!(catalog(&mut c).unwrap()[0].title, "Same title");
    drop(c);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn uuid_to_cid_upgrade_preserves_offline_rows_and_saved_queue_identity() {
    let root = scratch("cid-upgrade");
    let mut c = open(&root.join("library.db")).unwrap();
    let old = "uuid:volume";
    let new = format!("uuid:volume:cid:{}", "a".repeat(64));
    update_sources(&mut c, &[source(old)]).unwrap();
    batch(&mut c, vec![fixture(0, old)], 1).unwrap();
    let saved = catalog(&mut c).unwrap()[0].clone();
    update_sources(&mut c, &[source(&new)]).unwrap();
    batch(&mut c, vec![fixture(0, &new)], 2).unwrap();
    let tracks = catalog(&mut c).unwrap();
    assert_eq!(tracks.len(), 2);
    let old_row = tracks.iter().find(|t| t.id == saved.id).unwrap();
    assert_eq!(old_row.source_id, saved.source_id);
    assert!(!old_row.online);
    let new_row = tracks.iter().find(|t| t.source_id == new).unwrap();
    assert!(new_row.online);
    assert_ne!(new_row.id, saved.id);
    assert_ne!(new_row.source_id, saved.source_id);
    drop(c);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn resident_catalog_counts_offline_rows_towards_unchanged_capacity() {
    let root = scratch("resident-capacity");
    let mut c = seeded(&root);
    // SQL-only threshold fixture: this checks the cap, not hardware/RSS qualification.
    c.execute_batch("WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<250000)
        INSERT INTO tracks(source_id,path,filename,size,mtime,title,artist,album,album_artist,track,disc,duration_ms,codec,sample_rate,channels,bitrate,artwork,seen)
        SELECT 'two',printf('/media/sd/%06d.flac',i),'fixture',1,1,'','','','',0,0,0,'',0,0,0,0,1 FROM n;").unwrap();
    assert_eq!(count(&c), MAX_LIBRARY_TRACKS as i64 + 1);
    assert_eq!(
        catalog(&mut c).unwrap_err(),
        "library exceeds 250000-track limit"
    );
    assert_eq!(count(&c), MAX_LIBRARY_TRACKS as i64 + 1);
    drop(c);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn prepared_scanner_rejects_usb_and_rebuild_work_until_restore() {
    let root = scratch("prepared-scan");
    let log = Observer::new(&root.join("logs")).unwrap();
    let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
    let scanner = Scanner::spawn(db.clone(), log).unwrap();
    assert!(scanner.quiesce());
    assert_eq!(
        scanner.scan(vec![]).unwrap_err(),
        "sleep_operation_in_progress"
    );
    assert_eq!(
        scanner.rebuild(vec![]).unwrap_err(),
        "sleep_operation_in_progress"
    );
    assert!(matches!(
        scanner.results.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    scanner.resume();
    scanner.scan(vec![]).unwrap();
    assert!(
        scanner
            .results
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .complete
    );
    let until = Instant::now() + Duration::from_secs(1);
    while !scanner.quiesce() {
        assert!(Instant::now() < until);
        thread::yield_now();
    }
    assert!(scanner.scan(vec![]).is_err());
    scanner.stop();
    db.shutdown(Duration::from_secs(5)).unwrap();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_published_catalog_lists_one_album_under_one_album_artist() {
    // Y2Reborn #45: one song of an album carries Album Artist, the others none.
    let root = scratch("album-artist");
    let mut c = seeded(&root);
    let songs: Vec<Track> = (0..3)
        .map(|i| Track {
            album: "Discovery".into(),
            album_artist: if i == 2 {
                "Daft Punk".into()
            } else {
                String::new()
            },
            ..fixture(i, "one")
        })
        .collect();
    batch(&mut c, songs, 1).unwrap();
    drop(c);
    let db = Database::spawn(
        root.join("library.db"),
        Observer::new(&root.join("logs")).unwrap(),
    )
    .unwrap();
    let tracks = db
        .catalog()
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(tracks.len(), 3);
    assert!(tracks.iter().all(|t| t.album_artist == "Daft Punk"));
    assert_eq!(
        tracks
            .iter()
            .filter(|t| t.tagged_album_artist().is_empty())
            .count(),
        2,
        "each song keeps its own tag"
    );
    // The file is unchanged.
    let c = Connection::open(root.join("library.db")).unwrap();
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM tracks WHERE album_artist=''",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    drop(c);
    db.shutdown(Duration::from_secs(5)).unwrap();
    let _ = fs::remove_dir_all(root);
}

/// 0.1 s of silence with a title.
fn wav(path: &Path, title: &str) {
    let mut name = title.as_bytes().to_vec();
    name.resize(name.len() + 2 - name.len() % 2, 0);
    let mut list = b"INFOINAM".to_vec();
    list.extend((name.len() as u32).to_le_bytes());
    list.extend(&name);
    let mut b = b"WAVEfmt ".to_vec();
    b.extend(16u32.to_le_bytes());
    b.extend([1, 0, 1, 0]);
    b.extend(8000u32.to_le_bytes());
    b.extend(16000u32.to_le_bytes());
    b.extend([2, 0, 16, 0]);
    for (id, data) in [(b"LIST", &list), (b"data", &vec![0; 1600])] {
        b.extend(id);
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
    }
    let mut file = b"RIFF".to_vec();
    file.extend((b.len() as u32).to_le_bytes());
    file.extend(b);
    fs::write(path, file).unwrap();
}
fn set_time(path: &Path, seconds: i64) {
    let since = Duration::from_secs(seconds.unsigned_abs());
    let at = if seconds < 0 {
        UNIX_EPOCH - since
    } else {
        UNIX_EPOCH + since
    };
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}
/// A folder of real files with its library.
struct Folders {
    root: PathBuf,
    db: Database,
    log: Observer,
    source: Source,
}
impl Drop for Folders {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Folders {
    fn new(label: &str) -> Self {
        let root = scratch(label);
        fs::create_dir_all(root.join("music")).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
        let source = Source {
            root: root.join("music"),
            ..source("internal")
        };
        db.sources(vec![source.clone()]).unwrap();
        Self {
            root,
            db,
            log,
            source,
        }
    }
    fn song(&self, name: &str, seconds: i64) -> PathBuf {
        let path = self.source.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        wav(&path, name);
        set_time(&path, seconds);
        path
    }
    fn scan(&self, mode: ScanMode) -> ScanMetrics {
        scan_sources(
            &self.db,
            std::slice::from_ref(&self.source),
            &self.log,
            &AtomicBool::new(false),
            |_| true,
            mode,
            |_| Some(7),
            &mut Unreadable::default(),
        )
        .unwrap()
    }
    fn songs(&self) -> Vec<Track> {
        let answer = self.db.catalog().unwrap();
        answer
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap()
    }
    /// Recently Added, by file name.
    fn recent(&self) -> Vec<String> {
        let songs = self.songs();
        let recent = reborn_core::play_stats::recently_added(&songs);
        recent.iter().map(|&i| songs[i].filename.clone()).collect()
    }
}
#[test]
fn songs_added_to_a_library_are_recently_added_whatever_their_date() {
    let lib = Folders::new("recently-added");
    lib.song("a.wav", 1_700_000_000);
    lib.song("b.wav", 1_600_000_000);
    lib.song("future.wav", 4_000_000_000);
    lib.scan(ScanMode::Quick);
    let first = ["future.wav", "a.wav", "b.wav"];
    assert_eq!(lib.recent(), first, "the first scan: by file date");
    lib.scan(ScanMode::Rebuild);
    assert_eq!(lib.recent(), first, "a rebuild adds nothing");
    lib.song("old.wav", 1_000_000_000);
    lib.scan(ScanMode::Walk);
    assert_eq!(lib.recent()[0], "old.wav", "copied last, dated first");
    lib.song("older.wav", 900_000_000);
    lib.scan(ScanMode::Walk);
    assert_eq!(lib.recent()[..2], ["older.wav", "old.wav"]);
    // Moved, not added.
    fs::create_dir(lib.source.root.join("Sorted")).unwrap();
    for name in ["b.wav", "old.wav"] {
        let to = lib.source.root.join("Sorted").join(name);
        fs::rename(lib.source.root.join(name), to).unwrap();
    }
    assert_eq!(lib.scan(ScanMode::Walk).removed, 2);
    let after = ["older.wav", "old.wav", "future.wav", "a.wav", "b.wav"];
    assert_eq!(lib.recent(), after);
}
/// A library on two storages, and the plays and stars of one song as the player keeps them.
struct Moves {
    lib: Folders,
    card: Source,
    stats: reborn_core::play_stats::PlayStats,
    marks: reborn_core::marks::Marks,
    shown: Vec<Track>,
}
impl Moves {
    /// One played song, `one.wav`, on the card or in the internal storage.
    fn new(label: &str, on_card: bool) -> (Self, PathBuf) {
        let lib = Folders::new(label);
        let card = Source {
            root: lib.root.join("card"),
            ..source("card")
        };
        fs::create_dir_all(card.root.join("Album")).unwrap();
        let mut path = lib.song("Album/one.wav", 1_700_000_000);
        if on_card {
            let to = card.root.join("Album/one.wav");
            fs::rename(&path, &to).unwrap();
            path = to;
        }
        let mut moves = Self {
            lib,
            card,
            stats: Default::default(),
            marks: Default::default(),
            shown: vec![],
        };
        moves.sources(true);
        moves.scan(&moves.both()).unwrap();
        moves.publish();
        let mut song = moves.shown[0].clone();
        song.duration_ms = 200_000;
        moves.stats.record(&song);
        moves.marks.rate(&moves.shown[0], 4);
        assert_eq!(moves.plays(&path), 1);
        (moves, path)
    }
    fn both(&self) -> [Source; 2] {
        [self.lib.source.clone(), self.card.clone()]
    }
    fn sources(&mut self, card: bool) {
        self.card.online = card;
        self.lib.db.sources(self.both().to_vec()).unwrap();
    }
    fn scan(&self, sources: &[Source]) -> Result<ScanMetrics, String> {
        self.scan_until(sources, "")
    }
    /// A scan stopped as it comes to the storage `last`.
    fn scan_until(&self, sources: &[Source], last: &str) -> Result<ScanMetrics, String> {
        let stop = AtomicBool::new(false);
        scan_sources(
            &self.lib.db,
            sources,
            &self.lib.log,
            &stop,
            |s| {
                stop.fetch_or(s.id == last, Ordering::Relaxed);
                true
            },
            ScanMode::Walk,
            |_| Some(7),
            &mut Unreadable::default(),
        )
    }
    /// The library as the player reads it again after a scan.
    fn publish(&mut self) {
        let songs = self.lib.songs();
        self.stats.follow(&songs, &self.shown);
        self.marks.follow(&songs, &self.shown);
        self.shown = songs;
    }
    /// Its plays; its stars are where they are.
    fn plays(&self, path: &Path) -> u32 {
        let song = Track {
            path: path.into(),
            ..Default::default()
        };
        let plays = self.stats.plays(&song);
        assert_eq!(
            self.marks.stars(&song),
            4 * plays as u8,
            "stars at {path:?}"
        );
        plays
    }
}
#[test]
fn plays_stay_with_a_song_on_a_card_that_is_out() {
    let (mut moves, on_card) = Moves::new("card-out", true);
    let copy = moves.lib.source.root.join("one.wav");
    fs::copy(&on_card, &copy).unwrap();
    moves.sources(false);
    assert!(moves.scan(&moves.both()).unwrap().complete);
    moves.publish();
    assert_eq!(moves.shown.len(), 2);
    assert_eq!((moves.plays(&on_card), moves.plays(&copy)), (1, 0));
}
#[test]
fn stars_stay_with_a_card_that_goes_during_a_scan_and_comes_back() {
    let (mut moves, on_card) = Moves::new("card-goes", true);
    let copy = moves.lib.source.root.join("one.wav");
    fs::copy(&on_card, &copy).unwrap();
    let away = moves.lib.root.join("away");
    for told in [false, true] {
        // The card is out, and the scan is first told that it is in.
        fs::rename(&moves.card.root, &away).unwrap();
        moves.sources(!told);
        let _ = moves.scan(&moves.both());
        moves.publish();
        moves.sources(false);
        let _ = moves.scan(&moves.both());
        moves.publish();
        assert_eq!((moves.plays(&on_card), moves.plays(&copy)), (1, 0));
        fs::rename(&away, &moves.card.root).unwrap();
        moves.sources(true);
        moves.scan(&moves.both()).unwrap();
        moves.publish();
        assert_eq!((moves.plays(&on_card), moves.plays(&copy)), (1, 0));
    }
}
#[test]
fn plays_move_only_when_a_scan_reached_the_storage_the_song_left() {
    for stopped in [true, false] {
        let (mut moves, old) = Moves::new(&format!("part-scan-{stopped}"), true);
        let new = moves.lib.source.root.join("one.wav");
        fs::rename(&old, &new).unwrap();
        if stopped {
            let scan = moves.scan_until(&moves.both(), "card");
            assert_eq!(scan.unwrap_err(), "scan cancelled");
        } else {
            moves.scan(&moves.both()[..1]).unwrap();
        }
        moves.publish();
        assert_eq!(moves.shown.len(), 2, "the new place is known already");
        assert_eq!((moves.plays(&old), moves.plays(&new)), (1, 0));
        moves.scan(&moves.both()).unwrap();
        moves.publish();
        assert_eq!((moves.plays(&old), moves.plays(&new)), (0, 1));
    }
}
#[test]
fn plays_wait_for_a_song_whose_new_place_is_scanned_later() {
    let (mut moves, old) = Moves::new("later-scan", false);
    let new = moves.card.root.join("one.wav");
    fs::rename(&old, &new).unwrap();
    moves.scan(&moves.both()[..1]).unwrap();
    moves.publish();
    assert_eq!(moves.shown.len(), 0);
    moves.scan(&moves.both()).unwrap();
    moves.publish();
    assert_eq!((moves.plays(&old), moves.plays(&new)), (0, 1));
}
#[test]
fn an_interrupted_first_scan_keeps_the_order_of_file_dates() {
    let root = scratch("first-scan");
    let mut c = seeded(&root);
    assert_eq!(scan_serial(&c, "one").unwrap(), 0);
    batch(&mut c, vec![fixture(0, "one")], 1).unwrap();
    finish(&mut c, &source("one"), false).unwrap();
    assert_eq!(scan_serial(&c, "one").unwrap(), 0, "not read whole yet");
    finish(&mut c, &source("one"), true).unwrap();
    assert_eq!(scan_serial(&c, "one").unwrap(), 1);
    assert_eq!(
        scan_serial(&c, "two").unwrap(),
        0,
        "a card new to the player"
    );
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn a_library_from_the_version_before_keeps_its_songs_and_their_order() {
    let root = scratch("added-migration");
    let mut c = seeded(&root);
    batch(&mut c, vec![fixture(0, "one"), fixture(1, "one")], 1).unwrap();
    c.execute_batch("ALTER TABLE tracks DROP COLUMN added; DROP TABLE scanned_sources;")
        .unwrap();
    drop(c);
    let mut c = open(&root.join("library.db")).unwrap();
    let songs = catalog(&mut c).unwrap();
    assert_eq!(songs.len(), 2);
    assert!(songs.iter().all(|t| t.added == 0), "by file date as before");
    assert_eq!(scan_serial(&c, "one").unwrap(), 1, "the next song is new");
    assert_eq!(scan_serial(&c, "two").unwrap(), 0);
    drop(c);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn a_clock_change_of_an_hour_keeps_every_song_and_its_id() {
    let lib = Folders::new("hour-shift");
    let files: Vec<PathBuf> = (0..200)
        .map(|i| lib.song(&format!("{i:03}.wav"), 1_700_000_000))
        .collect();
    assert_eq!(lib.scan(ScanMode::Quick).rescanned, 200);
    assert_eq!(lib.scan(ScanMode::Walk).reused, 200);
    let ids = |songs: Vec<Track>| songs.iter().map(|t| t.id).collect::<Vec<_>>();
    let before = ids(lib.songs());
    files.iter().for_each(|f| set_time(f, 1_700_003_600));
    let shifted = lib.scan(ScanMode::Walk);
    assert_eq!((shifted.rescanned, shifted.removed), (200, 0));
    assert_eq!(ids(lib.songs()), before);
    assert!(
        lib.songs().iter().all(|t| t.added == 0),
        "nothing was added"
    );
}
#[test]
fn files_of_any_date_are_read_once() {
    let lib = Folders::new("dates");
    // 1969, 1980 and 2107 (the first and last dates of FAT), 2040.
    let dates = [-86_400, 315_532_800, 4_354_819_198, 2_208_988_800];
    for (i, date) in dates.into_iter().enumerate() {
        lib.song(&format!("{i}.wav"), date);
    }
    assert_eq!(lib.scan(ScanMode::Walk).rescanned, 4);
    let again = lib.scan(ScanMode::Walk);
    assert_eq!(
        (again.reused, again.rescanned, again.complete),
        (4, 0, true)
    );
}
#[test]
fn a_thousand_folders_moved_together_are_found_at_their_new_place() {
    let lib = Folders::new("moved-folders");
    for i in 0..1_000 {
        lib.song(&format!("Music/Artists/Album {i:04}/01.wav"), 1_700_000_000);
    }
    assert_eq!(lib.scan(ScanMode::Quick).rescanned, 1_000);
    assert_eq!(lib.scan(ScanMode::Quick).folders_skipped, 1_003);
    let music = lib.source.root.join("Music");
    fs::rename(music.join("Artists"), music.join("Sorted")).unwrap();
    let moved = lib.scan(ScanMode::Quick);
    assert_eq!((moved.rescanned, moved.removed), (1_000, 1_000));
    let songs = lib.songs();
    assert!(songs
        .iter()
        .all(|t| t.path.starts_with(music.join("Sorted"))));
    assert_eq!(songs.len(), 1_000);
}
#[test]
fn rebuild_library_reads_new_tags_a_file_hides_behind_its_old_time_and_size() {
    let lib = Folders::new("retagged");
    let file = lib.song("a.wav", 1_700_000_000);
    lib.scan(ScanMode::Walk);
    wav(&file, "b.wav");
    set_time(&file, 1_700_000_000);
    lib.scan(ScanMode::Rebuild);
    assert_eq!(lib.songs()[0].title, "b.wav");
}

/// Listed under a changed name, such a song could never be opened.
#[test]
fn a_song_or_folder_whose_name_is_not_utf8_is_left_out_and_counted() {
    use std::os::unix::ffi::OsStrExt;
    let f = Folders::new("not-utf8");
    let odd = |bytes| f.source.root.join(std::ffi::OsStr::from_bytes(bytes));
    let good = f.song("good.wav", 1000);
    fs::copy(&good, odd(b"caf\xe9.wav")).unwrap();
    fs::write(odd(b"cov\xe9r.jpg"), b"no song").unwrap();
    fs::create_dir(odd(b"\xc9t\xe9")).unwrap();
    fs::copy(&good, odd(b"\xc9t\xe9/inside.wav")).unwrap();
    for mode in [ScanMode::Walk, ScanMode::Quick, ScanMode::Rebuild] {
        let stats = f.scan(mode);
        let songs: Vec<_> = f.songs().into_iter().map(|t| t.path).collect();
        assert_eq!(songs, std::slice::from_ref(&good));
        assert_eq!(stats.unplayable, [("name".to_owned(), 2)].into());
        assert_eq!((stats.failures, stats.discovered), (0, 1));
    }
}
