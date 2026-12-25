//! What goes back when a change of the audio output fails, and what stays.
use super::*;
use reborn_core::Screen;

const FAILED: &str = "no such sink";

/// A song plays on the jack, and Now Playing is shown.
fn playing(name: &str) -> Player {
    let mut p = Player::new(name, &[2, 3], 0, RepeatMode::Off, false);
    p.rt.model.playback = PlaybackState::Playing;
    p.rt.model.screen = Screen::NowPlaying;
    p
}

/// What a change of the output touches.
fn change(rt: &mut Runtime) {
    rt.model.output = AudioOutput::Bluetooth("AA:BB".into());
    rt.model.queue_position = 1;
    rt.model.settings.volume = 7;
    rt.model.screen = Screen::Settings;
}

/// A change that got as far as the output, and failed.
fn failed_change(p: &mut Player, release_started: bool) {
    let result = p.rt.with_model_action(|rt| {
        rt.reconfiguration_attempted = true;
        rt.sink_release_started = release_started;
        change(rt);
        rt.model.library.scanning = true;
        rt.model.library.tracks.pop();
        rt.model.platform.brightness_available = true;
        Err(FAILED.into())
    });
    assert_eq!(result, Err(FAILED.into()));
}

#[test]
fn a_failed_change_restores_output_queue_and_settings() {
    let mut p = playing("rollback-output");
    let before = p.rt.model.clone();
    assert_ne!(before.settings.volume, 7);
    failed_change(&mut p, false);
    let now = &p.rt.model;
    assert_eq!(now.output, AudioOutput::Wired);
    assert_eq!(now.queue_position, before.queue_position);
    assert_eq!(json!(now.settings), json!(before.settings));
    assert_eq!(now.playback, PlaybackState::Playing);
    assert_eq!(now.last_error, None);
}

#[test]
fn a_failed_change_keeps_library_and_platform() {
    let mut p = playing("rollback-library");
    let tracks = p.rt.model.library.tracks.len();
    assert!(tracks > 0);
    failed_change(&mut p, false);
    assert!(p.rt.model.library.scanning);
    assert_eq!(p.rt.model.library.tracks.len(), tracks - 1);
    assert!(p.rt.model.platform.brightness_available);
}

#[test]
fn a_failed_change_goes_back_to_its_page() {
    let mut p = playing("rollback-page");
    failed_change(&mut p, false);
    assert_eq!(p.rt.model.screen, Screen::NowPlaying);
}

#[test]
fn an_action_that_touched_no_output_restores_nothing() {
    let mut p = playing("rollback-none");
    let result = p.rt.with_model_action(|rt| {
        change(rt);
        Err(FAILED.into())
    });
    assert_eq!(result, Err(FAILED.into()));
    let now = &p.rt.model;
    assert_eq!(now.output, AudioOutput::Bluetooth("AA:BB".into()));
    assert_eq!(now.queue_position, 1);
    assert_eq!(now.settings.volume, 7);
    assert_eq!(now.screen, Screen::Settings);
}

#[test]
fn a_change_after_the_release_stops_playback() {
    let mut p = playing("rollback-released");
    let generation = p.rt.model.generation;
    failed_change(&mut p, true);
    let now = &p.rt.model;
    assert_eq!(now.output, AudioOutput::Wired);
    assert_eq!(now.playback, PlaybackState::Error);
    assert_eq!(now.last_error.as_deref(), Some(FAILED));
    assert_ne!(now.generation, generation);
    assert_eq!(p.rt.active_transport_generation, None);
}

/// Today's fault: the listener went on while the output opened, and is taken back.
#[test]
fn a_failed_open_returns_to_the_old_page() {
    let mut p = playing("rollback-open");
    p.rt.pending_reconfiguration = Some(PendingReconfiguration {
        previous: p.rt.model.clone(),
        dirty_before: p.rt.dirty,
        generation: p.rt.model.generation,
    });
    p.rt.model.screen = Screen::Settings;
    let pending = p.rt.pending_reconfiguration.take().unwrap();
    p.rt.restore_failed_reconfiguration(
        pending.previous,
        pending.dirty_before,
        FAILED,
        true,
        Some(pending.generation),
    );
    assert_eq!(p.rt.model.screen, Screen::NowPlaying);
}
