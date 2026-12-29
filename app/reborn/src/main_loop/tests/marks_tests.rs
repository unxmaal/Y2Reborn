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

#[test]
fn stars_that_could_not_be_written_are_tried_again() {
    let mut p = quiet_player("stars-again");
    let song = rate(&mut p, 3);
    let file = p.root.join(marks::FILE);
    fs::create_dir_all(&file).unwrap();
    p.rt.checkpoint();
    assert!(p.rt.dirty.checkpoint_due(), "still owed");
    fs::remove_dir(&file).unwrap();
    p.rt.checkpoint();
    assert_eq!(saved(&p, &song), 3);
    assert!(!p.rt.dirty.checkpoint_due());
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
