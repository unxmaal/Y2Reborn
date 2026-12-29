//! Stars are saved soon after they are given, together with the session.
use super::*;
use reborn_core::marks::Marks;

fn rate(p: &mut Player, stars: u8) -> Track {
    let song = p.rt.model.library.tracks[0].clone();
    p.rt.model.marks.rate(&song, stars);
    p.rt.effect(Effect::SaveSoon).unwrap();
    song
}
fn saved(p: &Player, song: &Track) -> u8 {
    Marks::load(&p.root.join(marks::FILE)).stars(song)
}

#[test]
fn stars_are_on_the_storage_fifteen_seconds_after_the_press() {
    let mut p = quiet_player("stars-soon");
    p.rt.checkpoint();
    p.main.checkpoint = Instant::now();
    rate(&mut p, 2);
    let song = rate(&mut p, 5);
    p.main.periodic(&mut p.rt);
    assert_eq!(saved(&p, &song), 0, "not a write for each press");
    assert!(CHECKPOINT_EVERY <= Duration::from_secs(15));
    p.main.checkpoint = Instant::now().checked_sub(CHECKPOINT_EVERY).unwrap();
    p.main.periodic(&mut p.rt);
    assert_eq!(saved(&p, &song), 5);
    assert!(!p.rt.dirty.checkpoint_due());
}

#[test]
fn stars_are_saved_before_sleep() {
    let mut p = quiet_player("stars-sleep");
    p.rt.pause();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    p.rt.model.screen_off = true;
    p.rt.checkpoint();
    let song = rate(&mut p, 3);
    p.rt.prepare_sleep().unwrap();
    assert_eq!(saved(&p, &song), 3);
}

/// The marks' file cannot be written: a folder with something in it is in its place.
fn block(p: &Player) -> PathBuf {
    let file = p.root.join(marks::FILE);
    fs::create_dir_all(file.join("x")).unwrap();
    file
}
fn failures(p: &Player) -> usize {
    let lines = p.rt.log.events(1000, Some("library"), None, None);
    lines.iter().filter(|e| e.event == "marks_failed").count()
}

#[test]
fn an_hour_of_failed_saves_is_a_handful_of_tries_and_one_line() {
    let mut p = quiet_player("stars-hour");
    p.rt.checkpoint();
    let song = rate(&mut p, 3);
    let file = block(&p);
    p.rt.checkpoint();
    assert!(!p.rt.dirty.checkpoint_due(), "the session is not owed");
    assert_eq!(p.rt.ui.notice, "Couldn't save your ratings.");
    let start = Instant::now();
    let mut tries = vec![];
    for pass in 1..=240 {
        let now = start + pass * CHECKPOINT_EVERY;
        let before = p.rt.marks_retry.next();
        p.rt.write_marks_at(now);
        if p.rt.marks_retry.next() != before {
            tries.push(pass * 15 / 60);
        }
    }
    assert_eq!(tries, [1, 3, 7, 15, 31], "minutes");
    assert_eq!(failures(&p), 1);
    // Mended: the next try saves, and the next failure is a new one.
    fs::remove_dir_all(&file).unwrap();
    p.rt.write_marks_at(start + Duration::from_secs(3 * 3600));
    assert_eq!(saved(&p, &song), 3);
    assert_eq!(p.rt.marks_retry.next(), None);
}

#[test]
fn a_failed_save_holds_up_neither_sleep_nor_the_power() {
    let mut p = quiet_player("stars-hold");
    p.rt.pause();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    let song = rate(&mut p, 3);
    let file = block(&p);
    p.rt.checkpoint();
    p.rt.model.screen_off = true;
    p.rt.prepare_sleep().unwrap();
    assert!(!p.rt.dirty.persistence, "power off counts this");
    // Sleep and power off try at once, whatever the wait.
    fs::remove_dir_all(&file).unwrap();
    p.rt.checkpoint();
    assert_eq!(saved(&p, &song), 0, "still waiting");
    p.rt.marks_now();
    p.rt.checkpoint();
    assert_eq!(saved(&p, &song), 3);
}

#[test]
fn stars_follow_a_song_the_library_finds_elsewhere() {
    let mut p = quiet_player("stars-moved");
    let mut song = rate(&mut p, 4);
    song.path = "/none/Sorted".into();
    song.path.push(&song.filename);
    p.rt.follow_moved_songs(std::slice::from_ref(&song));
    p.rt.checkpoint();
    assert_eq!(saved(&p, &song), 4);
}

pub(super) fn unplayed() -> reborn_core::smart::SmartList {
    let list = json!({"id": "y2-1", "name": "New to Me", "rule": {"all": [
        {"number": {"field": "plays", "op": "is", "value": 0}}]}});
    serde_json::from_value(list).unwrap()
}
fn lists(p: &Player) -> usize {
    let file = p.root.join(marks::SMART_FILE);
    reborn_core::smart::SmartLists::load(&file).entries().len()
}

#[test]
fn a_smart_playlist_is_saved_with_the_checkpoint_also_when_the_stars_are_not() {
    let mut p = quiet_player("smart-saved");
    let song = rate(&mut p, 3);
    let file = block(&p);
    p.rt.model.smart.put(unplayed());
    p.rt.effect(Effect::SaveSoon).unwrap();
    assert_eq!(lists(&p), 0, "not a write for each press");
    p.rt.checkpoint();
    assert_eq!(lists(&p), 1);
    assert_eq!(p.rt.ui.notice, "Couldn't save your ratings.");
    fs::remove_dir_all(&file).unwrap();
    p.rt.marks_now();
    p.rt.checkpoint();
    assert_eq!(saved(&p, &song), 3);
    assert!(!p.rt.model.smart.unsaved());
}

#[test]
fn a_smart_playlist_that_cannot_be_saved_is_tried_again_and_said() {
    let mut p = quiet_player("smart-blocked");
    let file = p.root.join(marks::SMART_FILE);
    fs::create_dir_all(file.join("x")).unwrap();
    p.rt.model.smart.put(unplayed());
    p.rt.effect(Effect::SaveSoon).unwrap();
    p.rt.checkpoint();
    assert_eq!(p.rt.ui.notice, "Couldn't save your smart playlists.");
    assert!(p.rt.model.smart.unsaved() && p.rt.marks_retry.next().is_some());
    fs::remove_dir_all(&file).unwrap();
    p.rt.marks_now();
    p.rt.checkpoint();
    assert_eq!(lists(&p), 1);
}

/// A play takes a song out of the list it plays from, and never out of the queue.
#[test]
fn the_queue_keeps_a_song_that_left_its_smart_playlist() {
    let mut p = quiet_player("smart-queue");
    p.rt.model.smart.put(unplayed());
    p.rt.model.library.tracks[0].duration_ms = 200_000;
    let mut other = p.rt.model.library.tracks[0].clone();
    other.id += 1;
    other.path.set_file_name("other.flac");
    p.rt.model.library.tracks.push(other);
    p.rt.effect(Effect::PlayCollection {
        selected: 0,
        members: vec![0, 1],
        shuffle: reborn_core::ShuffleMode::Off,
        whole: true,
        source: "New to Me".into(),
        origin: Some(reborn_core::QueueOrigin {
            screen: Screen::Tracks,
            filter: "own:y2-1".into(),
        }),
    })
    .unwrap();
    let queue =
        |p: &Player| -> Vec<PathBuf> { p.rt.model.queue.iter().map(|t| t.path.clone()).collect() };
    let before = queue(&p);
    assert_eq!(before.len(), 2);
    let song = p.rt.model.library.tracks[0].clone();
    p.rt.model.play_stats.record(&song);
    // Also while the output is still starting.
    p.rt.effect(Effect::SaveSoon).unwrap();
    p.rt.checkpoint();
    p.main.periodic(&mut p.rt);
    p.rt.model.screen = Screen::Tracks;
    p.rt.model.navigation.filter = "own:y2-1".into();
    let shown = p.rt.ui.rows(&p.rt.model, &p.rt.model.library.tracks);
    let has = |key: &str| shown.iter().any(|r| r.key == key);
    assert!(!has("track:0") && has("track:1"), "gone from the list");
    assert_eq!(queue(&p), before);
}

#[test]
fn the_smart_playlists_have_a_time_only_from_a_set_clock() {
    let mut p = quiet_player("smart-clock");
    for set in [true, false] {
        p.rt.clock_trusted = Some((Instant::now(), set));
        p.rt.scrobble_tick();
        assert_eq!(p.rt.model.smart.now().is_some(), set);
    }
}
