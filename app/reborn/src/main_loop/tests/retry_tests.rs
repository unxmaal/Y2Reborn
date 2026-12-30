//! A session that cannot be saved (y2r-z7jo): few tries, one log line, nothing held up.
use super::*;

/// The session's file cannot be written: a folder with something in it is in its place.
fn block(p: &Player) -> PathBuf {
    let file = p.root.join("state/session.json");
    let _ = fs::remove_file(&file);
    fs::create_dir_all(file.join("x")).unwrap();
    file
}
fn failures(p: &Player) -> usize {
    let lines = p.rt.log.events(1000, Some("core"), None, None);
    let failed = lines.iter().filter(|e| e.event == "checkpoint_failed");
    failed.count()
}

#[test]
fn an_hour_without_a_save_is_nine_tries_and_one_line() {
    let mut p = quiet_player("session-hour");
    let file = block(&p);
    p.rt.checkpoint();
    assert_eq!(p.rt.ui.notice, "Couldn't save your changes.");
    p.rt.ui.notice.clear();
    let start = p.rt.session_retry.next().unwrap() - Duration::from_secs(60);
    let mut tries = vec![];
    for pass in 1..=240 {
        let now = start + pass * CHECKPOINT_EVERY;
        if !p.rt.session_retry.waits(now) {
            let saved = p.rt.model.checkpoint(&file);
            p.rt.session_saved(saved, now);
            tries.push(pass * 15 / 60);
        }
    }
    assert_eq!(tries, [1, 3, 7, 15, 25, 35, 45, 55], "minutes");
    assert_eq!(failures(&p), 1);
    assert_eq!(p.rt.ui.notice, "", "told once");
}

#[test]
fn the_loop_waits_after_a_failed_save_and_a_setting_is_tried_at_once() {
    let mut p = quiet_player("session-wait");
    let file = block(&p);
    let long_ago = || Instant::now().checked_sub(CHECKPOINT_EVERY * 2).unwrap();
    p.rt.dirty.mark_persistence();
    p.main.checkpoint = long_ago();
    p.main.periodic(&mut p.rt);
    let next = p.rt.session_retry.next().expect("it failed");
    p.rt.checkpoint();
    assert_eq!(p.rt.session_retry.next(), Some(next), "no longer wait");
    assert!(p.rt.dirty.checkpoint_due() && !p.rt.checkpoint_due());
    fs::remove_dir_all(&file).unwrap();
    p.main.checkpoint = long_ago();
    p.main.periodic(&mut p.rt);
    assert!(!file.exists(), "still waiting");
    p.rt.checkpoint();
    assert!(file.is_file() && !p.rt.dirty.checkpoint_due() && !p.rt.session_retry.failed());
}

#[test]
fn sleep_tries_once_more_and_the_message_waits_for_the_light() {
    let mut p = quiet_player("session-sleep");
    p.rt.pause();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    let file = block(&p);
    p.rt.model.screen_off = true;
    p.rt.checkpoint();
    assert_eq!(p.rt.ui.notice, "");
    p.rt.model.screen_off = false;
    p.rt.checkpoint();
    assert_eq!(p.rt.ui.notice, "Couldn't save your changes.");
    fs::remove_dir_all(&file).unwrap();
    p.rt.model.screen_off = true;
    p.rt.prepare_sleep().unwrap();
    assert!(file.is_file());
}

#[test]
fn a_session_saved_again_brings_the_stars_and_the_plays_with_it_and_says_so() {
    let mut p = quiet_player("session-again");
    let song = p.rt.model.library.tracks[0].clone();
    let files = [marks::FILE, "state/play-stats.json"].map(|f| p.root.join(f));
    let session = block(&p);
    for file in &files {
        let _ = fs::remove_file(file);
        fs::create_dir_all(file.join("x")).unwrap();
    }
    p.rt.model.marks.rate(&song, 4);
    p.rt.note_play(song.path.clone(), 1000, Some(1_700_000_000));
    p.rt.checkpoint();
    assert!(p.rt.marks_retry.failed() && p.rt.session_retry.failed());
    for file in files.iter().chain([&session]) {
        fs::remove_dir_all(file).unwrap();
    }
    p.rt.checkpoint();
    for file in files.iter().chain([&session]) {
        assert!(file.is_file(), "{}", file.display());
    }
    assert_eq!(p.rt.ui.notice, "Your changes are saved again.");
}
