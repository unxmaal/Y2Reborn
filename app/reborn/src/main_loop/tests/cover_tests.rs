//! When the sound side takes the cover off the screen.
use super::*;

/// A song plays and its cover is shown.
fn covered(name: &str) -> Player {
    let mut p = Player::new(name, &[2, 3], 0, RepeatMode::Off, false);
    p.rt.model.playback = PlaybackState::Playing;
    p.rt.art = true;
    p
}

#[test]
fn a_lost_transport_blanks_the_cover() {
    let mut p = covered("cover-transport");
    p.rt.fail_active_transport("gone");
    assert_eq!(p.rt.model.playback, PlaybackState::Error);
    assert!(!p.rt.art);
}

#[test]
fn a_change_after_the_release_blanks_the_cover() {
    let mut p = covered("cover-released");
    let result = p.rt.with_model_action(|rt| {
        rt.listening.reconfiguration_attempted = true;
        rt.listening.sink_release_started = true;
        Err("no such sink".into())
    });
    assert!(result.is_err());
    assert_eq!(p.rt.model.playback, PlaybackState::Error);
    assert!(!p.rt.art);
}

#[test]
fn a_song_changed_in_the_dark_leaves_no_old_cover_for_the_light() {
    let mut p = covered("cover-dark");
    let owner = crate::runtime::art_owner_of(&p.rt.model);
    p.rt.art_owner = owner;
    p.rt.model.screen_off = true;
    p.rt.hold_art();
    assert!(p.rt.art, "the same song keeps its cover");
    p.rt.model.queue_position = 1;
    p.rt.hold_art();
    assert!(!p.rt.art && p.rt.art_held.is_none(), "gone at once");
    // A change that nobody announced: the light looks for itself.
    p.rt.art = true;
    p.rt.begin_picture_for_light();
    p.rt.finish_picture_for_light();
    assert!(!p.rt.art, "no cover rather than the last song's");
}

#[test]
fn the_light_asks_again_for_a_song_that_came_back_in_the_dark() {
    let mut p = covered("cover-back");
    p.rt.thumbs = Some(artwork::Worker::spawn().unwrap());
    let asked = |p: &Player| p.rt.thumbs.as_ref().unwrap().when_idle().len();
    p.rt.art = false;
    p.rt.begin_picture_for_light();
    assert_eq!(asked(&p), 1);
    p.rt.art = true;
    p.rt.art_owner = crate::runtime::art_owner_of(&p.rt.model);
    p.rt.begin_picture_for_light();
    assert_eq!(asked(&p), 0, "its cover is shown");
    p.rt.model.screen_off = true;
    for position in [1, 0] {
        p.rt.model.queue_position = position;
        p.rt.hold_art();
    }
    p.rt.begin_picture_for_light();
    assert!(p.rt.model.screen_off);
    assert_eq!(asked(&p), 1, "its cover went in the dark");
    // Asked for, and its answer came while another song was current.
    assert!(!p.rt.art);
    for position in [1, 0] {
        p.rt.model.queue_position = position;
        p.rt.hold_art();
    }
    p.rt.begin_picture_for_light();
    assert_eq!(asked(&p), 1, "its answer was lost in the dark");
}
