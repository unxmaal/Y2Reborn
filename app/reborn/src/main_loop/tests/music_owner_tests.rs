//! Scans and songs while the songs on internal storage are not all the player's yet.
use super::*;
use reborn_core::MediaSource;
use std::os::unix::fs::PermissionsExt;

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A repair that began `ago` seconds before now.
fn say(p: &Player, state: &str, ago: u64, changed: u64) {
    // Below zero on a computer that started less than `ago` seconds before.
    let began = (reborn_platform::scrobble::boottime_ms() / 1000) as f64 - ago as f64;
    let text = json!({"state": state, "boottime_s": began, "changed": changed});
    publish(p, &text.to_string());
}

fn publish(p: &Player, text: &str) {
    let folder = p.root.join("live");
    fs::write(folder.join(".new.tmp"), text).unwrap();
    fs::rename(folder.join(".new.tmp"), folder.join("music-owner.json")).unwrap();
}

/// A player with `songs` on internal storage that has not started its first scan.
fn player_with(name: &str, songs: &[u32]) -> Player {
    let mut p = Player::new(name, songs, 0, RepeatMode::Off, false);
    let folder = p.root.join("live");
    fs::create_dir_all(&folder).unwrap();
    p.main.live = live::Live::new(folder, p.root.join("no-udc"), Instant::now());
    p.rt.model.sources = vec![Source {
        id: "internal".into(),
        kind: MediaSource::Internal,
        root: p.root.join("music"),
        online: true,
        mount: "test".into(),
        mount_id: None,
    }];
    p.rt.db.sources(p.rt.model.sources.clone()).unwrap();
    p.rt.model.library.tracks.clear();
    p
}

pub(super) fn player(name: &str) -> Player {
    player_with(name, &[2])
}

pub(super) fn card(p: &Player) -> Source {
    let root = p.root.join("card");
    fs::create_dir_all(&root).unwrap();
    fs::copy(p.root.join("music/1.wav"), root.join("card.wav")).unwrap();
    Source {
        id: "uuid:TEST".into(),
        kind: MediaSource::SdCard("TEST".into()),
        mount_id: reborn_library::mount_id(&root),
        root,
        online: true,
        mount: "test".into(),
    }
}

/// As the program starts.
pub(super) fn start(p: &mut Player) {
    let folder = p.root.join("live");
    p.main.owner = first_scan(folder, &p.rt.scanner, &p.rt.model.sources).unwrap();
}

/// Passes until nothing runs, and some more.
pub(super) fn settle(p: &mut Player) {
    let limit = Instant::now() + Duration::from_secs(60);
    let mut calm = 0;
    while calm < 20 {
        assert!(Instant::now() < limit, "it never ended");
        p.main.look(&p.rt);
        p.main.scan_results(&mut p.rt);
        p.main.query_results(&mut p.rt);
        let busy = !p.rt.scanner.idle() || p.rt.model.library.scanning || p.rt.query.is_some();
        calm = if busy { 0 } else { calm + 1 };
        thread::sleep(Duration::from_millis(2));
    }
}

/// Scans of internal storage so far.
fn scans(p: &mut Player) -> u64 {
    settle(p);
    p.rt.scanner.internal_scans()
}

pub(super) fn library(p: &Player) -> Vec<String> {
    let tracks = &p.rt.model.library.tracks;
    let mut names: Vec<_> = tracks.iter().map(|t| t.filename.clone()).collect();
    names.sort();
    names
}

#[test]
fn no_scan_of_internal_storage_starts_while_the_owner_is_put_right() {
    let mut p = player("owner-hold");
    say(&p, "Running", 1, 0);
    start(&mut p);
    settle(&mut p);
    assert!(library(&p).is_empty(), "the scan at the start");
    // After a USB copy, and by hand.
    p.rt.scanner.scan(p.rt.model.sources.clone()).unwrap();
    p.rt.effect(Effect::ScanLibrary).unwrap();
    p.rt.effect(Effect::RebuildLibrary).unwrap();
    settle(&mut p);
    assert!(library(&p).is_empty());
    assert_eq!(p.rt.scanner.internal_scans(), 0);
    assert!(!p.rt.model.library.scanning, "no sign of a scan");
    assert!(p.rt.model.library.last_scan.is_none());
}

#[test]
fn a_library_that_could_not_be_read_is_read_after_the_scan() {
    let mut p = player("library-unread");
    start(&mut p);
    settle(&mut p);
    // The next start: the scan finds nothing new, and the first reading failed.
    p.rt.model.library.tracks.clear();
    p.main.initial_library_ready = false;
    let (answer, asked) = std::sync::mpsc::sync_channel(1);
    answer.send(Err("database is locked".into())).unwrap();
    p.rt.query = Some(asked);
    p.main.query_results(&mut p.rt);
    p.rt.effect(Effect::ScanLibrary).unwrap();
    settle(&mut p);
    assert_eq!(library(&p), ["1.wav"]);
}

#[test]
fn the_waiting_scan_runs_once_when_it_ends() {
    for (end, changed) in [("Ready", 7), ("Ready", 0), ("Incomplete", 0)] {
        let mut p = player("owner-ends");
        say(&p, "Running", 1, 0);
        start(&mut p);
        assert_eq!(scans(&mut p), 0);
        say(&p, end, 1, changed);
        assert_eq!(scans(&mut p), 1, "{end} {changed}");
        assert_eq!(library(&p), ["1.wav"]);
        assert_eq!(scans(&mut p), 1, "{end} {changed}");
    }
}

#[test]
fn a_repair_that_never_ends_is_given_up_once() {
    let mut p = player("owner-stale");
    say(&p, "Running", 1, 0);
    start(&mut p);
    assert_eq!(scans(&mut p), 0);
    say(&p, "Running", 901, 0);
    assert_eq!(scans(&mut p), 1);
    assert_eq!(scans(&mut p), 1);
}

#[test]
fn a_later_repair_with_files_changed_asks_for_one_scan() {
    let mut p = player("owner-later");
    say(&p, "Ready", 60, 2);
    start(&mut p);
    assert_eq!(scans(&mut p), 1);
    // Copied over SFTP, root's, and met by a scan before the repair.
    let song = p.root.join("music/2.wav");
    fs::copy(p.root.join("music/1.wav"), &song).unwrap();
    set_mode(&song, 0);
    p.rt.effect(Effect::ScanLibrary).unwrap();
    assert_eq!(scans(&mut p), 2);
    assert_eq!(library(&p), ["1.wav"]);
    say(&p, "Running", 0, 2);
    assert_eq!(scans(&mut p), 2);
    set_mode(&song, 0o644);
    say(&p, "Ready", 0, 3);
    assert_eq!(scans(&mut p), 3);
    assert_eq!(library(&p), ["1.wav", "2.wav"]);
}

#[test]
fn ready_with_nothing_changed_asks_for_none() {
    let mut p = player("owner-same");
    say(&p, "Ready", 60, 2);
    start(&mut p);
    assert_eq!(scans(&mut p), 1);
    for (state, ago) in [("Running", 5), ("Ready", 5), ("Incomplete", 3)] {
        say(&p, state, ago, 2);
        assert_eq!(scans(&mut p), 1, "{state}");
    }
}

#[test]
fn a_restarted_player_does_not_scan_twice() {
    let mut p = player("owner-restart");
    say(&p, "Ready", 60, 5000);
    start(&mut p);
    assert_eq!(scans(&mut p), 1);
    // The same state said once more.
    say(&p, "Ready", 60, 5000);
    assert_eq!(scans(&mut p), 1);
}

#[test]
fn a_start_after_a_repair_opens_again_what_could_not_be_opened() {
    let mut p = player("owner-again");
    let song = p.root.join("music/1.wav");
    set_mode(&song, 0);
    start(&mut p);
    assert_eq!(scans(&mut p), 1);
    assert!(library(&p).is_empty());
    set_mode(&song, 0o644);
    // Repaired while no player looked.
    say(&p, "Ready", 1, 1);
    start(&mut p);
    settle(&mut p);
    assert_eq!(library(&p), ["1.wav"]);
}

#[test]
fn without_the_state_everything_is_as_before() {
    let mut p = player("owner-none");
    start(&mut p);
    assert_eq!(scans(&mut p), 1);
    p.rt.effect(Effect::ScanLibrary).unwrap();
    assert!(p.rt.model.library.scanning);
    assert_eq!(scans(&mut p), 2);
    // Damaged, or of a version that is not known.
    for text in ["{\"state\":\"Run", "{\"state\":\"Paused\",\"changed\":9}"] {
        publish(&p, text);
        assert_eq!(scans(&mut p), 2, "{text}");
    }
    // The first repair began after the start.
    say(&p, "Running", 0, 0);
    assert_eq!(scans(&mut p), 2);
    say(&p, "Ready", 0, 5000);
    assert_eq!(scans(&mut p), 3);
}

#[test]
fn a_repair_without_internal_storage_starts_no_scan() {
    let mut p = player("owner-nowhere");
    let internal = std::mem::take(&mut p.rt.model.sources);
    start(&mut p);
    settle(&mut p);
    say(&p, "Ready", 1, 7);
    settle(&mut p);
    assert!(p.rt.model.library.last_scan.is_some());
    p.rt.model.library.last_scan = None;
    settle(&mut p);
    assert!(p.rt.model.library.last_scan.is_none());
    // It is there later: its songs are looked at then.
    p.rt.model.sources = internal;
    assert_eq!(scans(&mut p), 1);
}

#[test]
fn a_damaged_state_ends_the_wait() {
    let mut p = player("owner-damaged");
    say(&p, "Running", 1, 0);
    start(&mut p);
    assert_eq!(scans(&mut p), 0);
    publish(&p, "{\"state\":");
    assert_eq!(scans(&mut p), 1);
}

#[test]
fn the_card_is_scanned_meanwhile() {
    let mut p = player("owner-card");
    let card = card(&p);
    say(&p, "Running", 1, 0);
    start(&mut p);
    settle(&mut p);
    let internal = p.rt.model.sources.clone();
    let both = vec![internal[0].clone(), card];
    // Put in, pulled, and put in again.
    for sources in [both.clone(), internal, both] {
        p.rt.model.sources = sources.clone();
        p.rt.db.sources(sources.clone()).unwrap();
        p.rt.model.apply(Event::LibraryScanStarted);
        p.rt.scanner.scan(sources).unwrap();
        settle(&mut p);
        assert_eq!(library(&p), ["card.wav"]);
    }
    say(&p, "Ready", 1, 1);
    assert_eq!(scans(&mut p), 1);
    assert_eq!(library(&p), ["1.wav", "card.wav"]);
}

#[test]
fn a_scan_asked_for_by_hand_is_answered_when_the_wait_is_over() {
    let mut p = player("owner-hand");
    let card = card(&p);
    p.rt.model.sources.push(card);
    p.rt.db.sources(p.rt.model.sources.clone()).unwrap();
    say(&p, "Running", 1, 0);
    start(&mut p);
    settle(&mut p);
    p.rt.effect(Effect::ScanLibrary).unwrap();
    settle(&mut p);
    assert!(p.rt.scan_asked, "the card alone is no answer");
    say(&p, "Ready", 1, 0);
    assert_eq!(scans(&mut p), 1);
    assert!(!p.rt.scan_asked);
    let last = p.rt.model.library.last_scan.as_ref().unwrap();
    assert_eq!(last.discovered, 2);
}

#[test]
fn a_wait_does_not_keep_the_player_awake() {
    let mut p = player("owner-asleep");
    p.rt.pause();
    say(&p, "Running", 1, 0);
    start(&mut p);
    p.rt.effect(Effect::ScanLibrary).unwrap();
    settle(&mut p);
    assert_eq!(p.rt.sleep_objection(), None);
    assert!(p.rt.scanner.owes());
    // It ends while a sleep is prepared: the scan comes after it.
    p.rt.sleep_prepared = true;
    assert!(p.rt.scanner.quiesce());
    say(&p, "Ready", 1, 3);
    assert_eq!(scans(&mut p), 0);
    assert!(!p.rt.model.library.scanning);
    p.rt.scanner.resume();
    p.rt.sleep_prepared = false;
    assert_eq!(scans(&mut p), 1);
}

/// Play, as `Runtime::load` does it, on the tests' own output.
fn play(p: &mut Player) {
    let model = &mut p.rt.model;
    model.invalidate();
    model.playback = PlaybackState::Buffering;
    let (song, upcoming) = (
        model.current().cloned().unwrap(),
        model.upcoming(UPCOMING).0,
    );
    let dsp = reborn_media::DspConfig::with_volume(80);
    let (at, generation) = (model.position_ms, model.generation);
    let playback = &mut p.rt.listening.playback;
    playback
        .load(
            song,
            upcoming,
            at,
            real_time_spec(false),
            generation,
            dsp,
            1,
        )
        .unwrap();
}

#[test]
fn a_song_that_cannot_be_opened_yet_stays_in_the_library_and_in_the_queue() {
    let mut p = player_with("owner-queue", &[1, 1, 1]);
    p.rt.pause();
    start(&mut p);
    settle(&mut p);
    assert_eq!(library(&p).len(), 3);
    let queue = |p: &Player| -> Vec<PathBuf> {
        let queue = p.rt.model.queue.iter();
        queue.map(|t| t.path.clone()).collect()
    };
    let before = queue(&p);
    assert_eq!(before.len(), 3);
    let music = p.root.join("music");
    let songs: Vec<PathBuf> = (1..4).map(|n| music.join(format!("{n}.wav"))).collect();
    songs.iter().for_each(|song| set_mode(song, 0));
    say(&p, "Running", 1, 0);
    settle(&mut p);
    // The one from last time, resumed where it was.
    p.rt.model.position_ms = 500;
    p.rt.model.playback = PlaybackState::Paused;
    play(&mut p);
    p.run(Duration::from_millis(500));
    assert_ne!(p.rt.model.playback, PlaybackState::Playing);
    let id = p.rt.model.current().map(|t| t.path.clone());
    assert_eq!((id, p.rt.model.position_ms), (Some(before[0].clone()), 500));
    assert_eq!(queue(&p), before);
    assert_eq!(library(&p).len(), 3);
    songs.iter().for_each(|song| set_mode(song, 0o644));
    say(&p, "Ready", 1, 3);
    settle(&mut p);
    assert_eq!((queue(&p), library(&p).len()), (before.clone(), 3));
    play(&mut p);
    // It goes on at its place, and through the others.
    let limit = Instant::now() + Duration::from_secs(20);
    while p.rt.model.current().map(|t| &t.path) != Some(&before[2]) {
        assert!(Instant::now() < limit, "the last song never came");
        p.pass();
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_cover_that_could_not_be_opened_is_looked_for_after_the_wait() {
    let mut p = player("owner-cover");
    p.rt.thumbs = Some(artwork::Worker::spawn().unwrap());
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/covers");
    let cover = p.root.join("music/cover.jpg");
    fs::copy(fixtures.join("baseline.jpg"), &cover).unwrap();
    // The library from before the change.
    start(&mut p);
    settle(&mut p);
    set_mode(&cover, 0);
    say(&p, "Running", 1, 0);
    settle(&mut p);
    let track = p.rt.model.library.tracks[0].clone();
    let key = reborn_ui::art_key(&track);
    let ask = |p: &mut Player| {
        let job = track_art::job(&p.rt.model, &track, key, p.root.join("cache"));
        let worker = p.rt.thumbs.as_mut().unwrap();
        worker.want(vec![job]);
        worker.when_idle()
    };
    assert!(matches!(&ask(&mut p)[..], [none] if none.rgba.is_none()));
    p.rt.thumbs.as_mut().unwrap().record_failure(key);
    assert!(ask(&mut p).is_empty());
    set_mode(&cover, 0o644);
    say(&p, "Ready", 1, 2);
    settle(&mut p);
    assert!(matches!(&ask(&mut p)[..], [one] if one.rgba.is_some()));
}
