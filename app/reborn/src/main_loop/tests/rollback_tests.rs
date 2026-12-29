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
        rt.listening.reconfiguration_attempted = true;
        rt.listening.sink_release_started = release_started;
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
    assert_eq!(p.rt.listening.active_transport_generation, None);
}

const PEER: &str = "AA:BB";

/// Where the listener was before, on headphones; the change goes to the jack.
fn on_headphones(name: &str) -> Player {
    let mut p = playing(name);
    p.rt.model.output = AudioOutput::Bluetooth(PEER.into());
    p.rt.dirty = DirtyState::default();
    p
}

/// A start that waits for its output, without one behind it.
fn waiting(name: &str) -> Player {
    let mut p = on_headphones(name);
    p.rt.listening.pending_reconfiguration = Some(PendingReconfiguration {
        previous: p.rt.model.clone(),
        dirty_before: p.rt.dirty,
        generation: p.rt.model.generation,
    });
    p.rt.model.output = AudioOutput::Wired;
    p.rt.model.queue_position = 1;
    p.rt.model.settings.volume = 7;
    p
}

/// The same with a start behind it, whose output can't be opened.
fn opening(name: &str) -> Player {
    let mut p = waiting(name);
    p.rt.listening.playback = playback::Playback::with_sink(
        p.rt.log.clone(),
        p.root.join("cache"),
        Box::new(|_, _, _| Err(FAILED.into())),
    )
    .unwrap();
    let start = playback::LoadRequest {
        track: p.rt.model.queue[0].clone(),
        music_root: p.root.join("music"),
        entry_id: p.rt.model.current_entry_id().unwrap(),
        queue: vec![],
        queue_entry_ids: vec![],
        position: 0,
        spec: real_time_spec(true),
        // The one a new playback is at; another is refused as stale.
        generation: 0,
        dsp: reborn_media::DspConfig::with_volume(7),
        gapless_enabled: false,
        id: 1,
        fade_in: false,
    };
    p.rt.listening
        .playback
        .begin_start_with_gapless(start)
        .unwrap();
    p
}

/// What the listener and the player do while the output opens.
fn go_on(p: &mut Player) {
    let m = &mut p.rt.model;
    m.screen = Screen::Settings;
    m.navigation.stack = vec![Screen::Home];
    m.navigation.focus = 3;
    m.screen_off = true;
    m.sources = vec![reborn_core::Source {
        id: "card".into(),
        kind: reborn_core::MediaSource::Internal,
        root: "/media/sd".into(),
        online: true,
        mount: "/media/sd".into(),
        mount_id: Some(9),
    }];
    // Long enough for a play to count.
    m.library.tracks[0].duration_ms = 200_000;
    m.play_stats.record(&m.library.tracks[0]);
    m.marks.rate(&m.library.tracks[0], 4);
    m.smart.put(marks_tests::unplayed());
    m.sleep_timer = Some(reborn_core::SleepTimer {
        choice: reborn_core::SleepChoice::EndOfItem,
        until: None,
        item: Default::default(),
    });
    m.settings.screen_timeout_seconds = 17;
}

/// Page, light and the rest go on; output, queue and the other settings are back.
fn assert_kept(p: &Player, volume: u8) {
    let m = &p.rt.model;
    assert_eq!(m.screen, Screen::Settings);
    assert_eq!(m.navigation.stack, [Screen::Home]);
    assert_eq!(m.navigation.focus, 3);
    assert!(m.screen_off);
    assert_eq!(m.sources.len(), 1);
    assert_eq!(m.play_stats.plays(&m.library.tracks[0]), 1);
    assert_eq!(m.marks.stars(&m.library.tracks[0]), 4);
    assert_eq!(m.smart.entries().len(), 1);
    assert!(m.sleep_timer.is_some());
    assert_eq!(m.settings.screen_timeout_seconds, 17);
    assert_eq!(m.output, AudioOutput::Bluetooth(PEER.into()));
    assert_eq!(m.queue_position, 0);
    assert_eq!(m.settings.volume, volume);
    assert!(p.rt.listening.pending_reconfiguration.is_none());
}

/// Looks at the start until it has failed.
fn let_it_fail(p: &mut Player) {
    let end = Instant::now() + Duration::from_secs(5);
    while p.rt.listening.pending_reconfiguration.is_some() {
        assert!(Instant::now() < end, "the start does not end");
        p.rt.poll_pending_reconfiguration();
        thread::sleep(Duration::from_millis(5));
    }
}

/// The start goes to headphones that are gone by the next look.
fn lose_the_transport(p: &mut Player) {
    p.rt.model.output = AudioOutput::Bluetooth("CC:DD".into());
    p.rt.model.playback = PlaybackState::Playing;
    p.rt.listening.active_transport_generation = Some(4);
    p.rt.poll_pending_reconfiguration();
}

fn volume_before(p: &Player) -> u8 {
    let pending = p.rt.listening.pending_reconfiguration.as_ref().unwrap();
    pending.previous.settings.volume
}

#[test]
fn a_failed_start_keeps_page_and_light() {
    let mut p = opening("rollback-start");
    let volume = volume_before(&p);
    go_on(&mut p);
    let_it_fail(&mut p);
    assert_kept(&p, volume);
    assert_eq!(p.rt.model.last_error.as_deref(), Some(FAILED));
}

#[test]
fn a_changed_transport_keeps_page_and_light() {
    let mut p = waiting("rollback-transport");
    let volume = volume_before(&p);
    go_on(&mut p);
    lose_the_transport(&mut p);
    assert_kept(&p, volume);
}

#[test]
fn an_abandoned_start_keeps_page_and_light() {
    let mut p = waiting("rollback-abandoned");
    let volume = volume_before(&p);
    go_on(&mut p);
    p.rt.abandon_pending_reconfiguration();
    assert_kept(&p, volume);
}

#[test]
fn a_new_screen_timeout_is_still_saved() {
    let mut failed = opening("rollback-save-start");
    go_on(&mut failed);
    let_it_fail(&mut failed);
    assert!(failed.rt.dirty.checkpoint_due(), "a failed start");

    let mut lost = waiting("rollback-save-transport");
    go_on(&mut lost);
    lose_the_transport(&mut lost);
    assert!(lost.rt.dirty.checkpoint_due(), "a changed transport");

    let mut abandoned = waiting("rollback-save-abandoned");
    go_on(&mut abandoned);
    abandoned.rt.abandon_pending_reconfiguration();
    assert!(abandoned.rt.dirty.checkpoint_due(), "an abandoned start");

    let mut same = waiting("rollback-save-none");
    same.rt.model.screen = Screen::Settings;
    same.rt.abandon_pending_reconfiguration();
    assert!(!same.rt.dirty.checkpoint_due(), "nothing to save");
}

#[test]
fn a_pause_while_a_song_starts_keeps_the_chosen_song() {
    // The start itself hands the equalizer to its output; the screen's timeout is no sound.
    type Change = fn(&mut Player);
    let changes: [(&str, Change, usize); 4] = [
        ("nothing", |_| {}, 1),
        (
            "equalizer",
            |p| {
                p.rt.model.settings.eq_output = None;
                p.rt.listening
                    .pending_reconfiguration
                    .as_mut()
                    .unwrap()
                    .previous
                    .settings
                    .eq_output = None;
                assert!(!p.rt.follow_output_eq());
                assert!(p.rt.model.settings.eq_output.is_some());
            },
            1,
        ),
        (
            "timeout",
            |p| p.rt.model.settings.screen_timeout_seconds += 30,
            1,
        ),
        (
            "output",
            |p| p.rt.model.output = AudioOutput::Bluetooth(PEER.into()),
            0,
        ),
    ];
    for (name, change, song) in changes {
        let mut p = playing(&format!("rollback-pause-{name}"));
        p.rt.follow_output_eq();
        p.rt.listening.pending_reconfiguration = Some(PendingReconfiguration {
            previous: p.rt.model.clone(),
            dirty_before: p.rt.dirty,
            generation: p.rt.model.generation,
        });
        p.rt.model.queue_position = 1;
        change(&mut p);
        p.rt.effect(Effect::TogglePlayback).unwrap();
        assert_eq!(p.rt.model.queue_position, song, "{name}");
        assert!(p.rt.listening.pending_reconfiguration.is_none(), "{name}");
    }
}

/// Stars and lists changed while the output opened are still to be saved after it failed.
#[test]
fn stars_given_while_a_start_is_lost_are_still_saved() {
    let mut p = waiting("rollback-stars");
    let song = p.rt.model.library.tracks[0].clone();
    p.rt.model.marks.rate(&song, 4);
    p.rt.effect(Effect::SaveSoon).unwrap();
    lose_the_transport(&mut p);
    assert!(p.rt.listening.pending_reconfiguration.is_none());
    assert!(p.rt.dirty.persistence);
}
