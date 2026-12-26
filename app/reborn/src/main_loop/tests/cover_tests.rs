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
