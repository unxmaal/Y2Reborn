//! A stand-in guest in the whole player: it has the sound, then the music has it again.
use super::*;
use reborn_platform::sound::{Guest, Quiet};

#[derive(Default)]
pub(super) struct Seen {
    pub(super) admitted: Vec<Result<(), String>>,
    pub(super) sounding: bool,
    last: Option<Instant>,
    pub(super) quiet: Vec<Quiet>,
    outputs: usize,
    pub(super) stuck: bool,
    pub(super) released: usize,
}
#[derive(Clone, Default)]
pub(super) struct Stand(Arc<Mutex<Seen>>);
impl Stand {
    pub(super) fn see(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.0.lock().unwrap()
    }
}
impl Guest for Stand {
    fn admitted(&mut self, closed: Result<(), String>) {
        self.see().admitted.push(closed);
    }
    fn refusal(&self) -> String {
        "Close Chopper to play music".into()
    }
    fn sounding(&self, _: Instant) -> bool {
        self.see().sounding
    }
    fn last_sounded(&self) -> Option<Instant> {
        self.see().last
    }
    fn quiet(&mut self, why: Quiet) -> bool {
        let mut seen = self.see();
        seen.quiet.push(why);
        std::mem::take(&mut seen.sounding)
    }
    fn output_changed(&mut self) {
        self.see().outputs += 1;
    }
    fn release(&mut self) -> Result<(), String> {
        let mut seen = self.see();
        seen.released += 1;
        seen.sounding = false;
        if seen.stuck {
            return Err("still open".into());
        }
        Ok(())
    }
}

/// A guest that came while a song played.
pub(super) fn with_guest(name: &str) -> (Player, Stand) {
    let mut p = Player::new(name, &[20, 20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    let guest = Stand::default();
    p.rt.listening.sound.enter(Box::new(guest.clone())).unwrap();
    p.pass();
    assert_eq!(guest.see().admitted, [Ok(())]);
    (p, guest)
}
fn leave(p: &mut Player) {
    p.rt.listening.sound.leave(true);
    p.pass();
    assert!(!p.rt.listening.sound.taken());
}

#[test]
fn a_guest_gets_a_closed_output_and_music_is_refused_until_it_leaves() {
    let (mut p, guest) = with_guest("guest-in");
    assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    assert!(!p.rt.listening.playback.is_held(), "closed, not held");
    let (written, at) = (p.written(), p.rt.model.position_ms);
    for effect in [Effect::TogglePlayback, Effect::Play(1)] {
        let error = p.rt.effect(effect).unwrap_err();
        assert_eq!(error, "Close Chopper to play music");
        p.rt.fail("playback", error);
        assert_eq!(p.rt.ui.notice, "Close Chopper to play music");
        assert_eq!((p.playing(), p.rt.model.position_ms), (1, at), "as it was");
        assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    }
    p.rt.listening.click_spec = Some(real_time_spec(false));
    p.rt.wheel_click();
    p.run(Duration::from_millis(200));
    assert_eq!(p.written(), written, "no music, no click");
    guest.see().last = Some(Instant::now());
    leave(&mut p);
    assert_eq!(guest.see().released, 1);
    assert_eq!(p.rt.model.playback, PlaybackState::Paused, "it had sounded");
}

#[test]
fn a_song_that_still_starts_is_the_one_kept() {
    let mut p = Player::new("guest-start", &[20, 20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    // The equalizer's output is noted once; its first note would count as a changed setting.
    p.rt.follow_output_eq();
    p.rt.effect(Effect::NextTrack).unwrap();
    assert!(
        p.rt.listening.pending_reconfiguration.is_some(),
        "still starting"
    );
    let guest = Stand::default();
    p.rt.listening.sound.enter(Box::new(guest.clone())).unwrap();
    p.pass();
    assert_eq!(guest.see().admitted, [Ok(())]);
    assert!(p.rt.listening.pending_reconfiguration.is_none());
    assert_eq!(
        (p.playing(), p.rt.model.playback),
        (2, PlaybackState::Paused)
    );
}

/// Whether music started again: there is no real output here, so the start itself fails.
pub(super) fn went_on(p: &Player) -> bool {
    p.rt.model.last_error.is_some()
}

#[test]
fn music_goes_on_after_a_silent_guest_only_as_it_was_left() {
    type Act = fn(&mut Player);
    let cases: [(&str, Act, bool); 6] = [
        ("nothing", |_| {}, true),
        ("paused", |p| p.rt.pause(), false),
        (
            "speaker",
            |p| {
                p.rt.model.settings.speaker = true;
                p.rt.listening.headphones = Some(false);
            },
            false,
        ),
        ("unplugged", |p| p.rt.jack_changed(false).unwrap(), false),
        ("asleep", |p| p.rt.sleep_prepared = true, false),
        ("lost", |p| p.rt.bluetooth_peer_lost("test"), false),
    ];
    for (name, act, expected) in cases {
        let (mut p, _guest) = with_guest(&format!("guest-on-{name}"));
        act(&mut p);
        leave(&mut p);
        assert_eq!(went_on(&p), expected, "{name}");
        p.rt.sleep_prepared = false;
        p.run(Duration::from_millis(60));
        assert_eq!(went_on(&p), expected, "{name}, later");
    }
}

#[test]
fn a_paused_player_stays_paused_after_a_guest() {
    let mut p = Player::new("guest-paused", &[20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    p.rt.effect(Effect::TogglePlayback).unwrap();
    p.rt.listening
        .sound
        .enter(Box::new(Stand::default()))
        .unwrap();
    p.pass();
    assert!(
        !p.rt.listening.playback.is_held(),
        "the held pause is closed too"
    );
    leave(&mut p);
    assert!(!went_on(&p));
}

#[test]
fn unplugging_reaches_a_guest_on_the_jack_only() {
    let (mut p, guest) = with_guest("guest-jack");
    p.rt.model.output = AudioOutput::Bluetooth("AA:BB".into());
    p.rt.jack_changed(false).unwrap();
    assert!(guest.see().quiet.is_empty(), "it plays on Bluetooth");
    p.rt.model.output = AudioOutput::Wired;
    p.rt.jack_changed(true).unwrap();
    guest.see().sounding = true;
    p.rt.jack_changed(false).unwrap();
    assert_eq!(guest.see().quiet, [Quiet::Unplugged]);
    assert_eq!(p.rt.ui.notice, HEADPHONES_LOST);
}

#[test]
fn a_new_output_reaches_a_guest_and_a_loss_silences_it() {
    let (mut p, guest) = with_guest("guest-output");
    p.pass();
    let outputs = guest.see().outputs;
    p.rt.model.settings.hp_level = reborn_core::HpLevel::ALL
        .into_iter()
        .find(|l| *l != p.rt.model.settings.hp_level)
        .unwrap();
    p.pass();
    assert_eq!(guest.see().outputs, outputs + 1);
    p.rt.model.output = AudioOutput::Bluetooth("AA:BB".into());
    p.rt.bluetooth_peer_lost("test");
    assert_eq!(guest.see().quiet, [Quiet::HeadphonesLost]);
    // Its key waits for them; then the wait is given up.
    p.rt.listening.headphones = Some(false);
    let lost = p.rt.listening.lost_peer.as_mut().unwrap();
    let long_ago = Instant::now().checked_sub(Duration::from_secs(120));
    (lost.play, lost.radio) = (long_ago, long_ago);
    p.rt.lost_peer_tick();
    assert_eq!(guest.see().quiet, [Quiet::HeadphonesLost; 2]);
}

fn bluetooth_off_from_the_socket(p: &mut Player) {
    let socket = p.root.join("run/s.sock");
    let request = reborn_control::Request {
        version: 1,
        id: 1,
        command: Command::Radio {
            radio: reborn_control::Radio::Bluetooth,
            action: reborn_control::RadioAction::Off,
        },
    };
    let client = thread::spawn(move || reborn_control::call(&socket, &request));
    while !client.is_finished() {
        p.main.control_requests(&mut p.rt);
        thread::sleep(Duration::from_millis(10));
    }
    client.join().unwrap().unwrap();
}

#[test]
fn a_guests_key_that_waits_is_dropped_when_the_listener_ends_the_wait() {
    type End = fn(&mut Player);
    let ends: [(&str, End); 2] = [
        ("menu", |p| {
            let _ = p.rt.effect(Effect::BluetoothPower);
        }),
        ("socket", bluetooth_off_from_the_socket),
    ];
    for (name, end) in ends {
        for (waiting, told) in [(false, 1), (true, 2)] {
            let (mut p, guest) = with_guest(&format!("guest-wait-ended-{name}-{waiting}"));
            p.rt.model.output = AudioOutput::Bluetooth("AA:BB".into());
            p.rt.bluetooth_peer_lost("test");
            p.rt.listening.lost_peer.as_mut().unwrap().play = waiting.then(Instant::now);
            end(&mut p);
            assert!(p.rt.listening.lost_peer.is_none(), "{name}");
            assert_eq!(
                guest.see().quiet,
                vec![Quiet::HeadphonesLost; told],
                "{name}"
            );
        }
    }
}

/// Bluetooth headphones lost, a key or Play waits for them, then a plug goes in.
fn plugged_while_waiting(p: &mut Player) {
    p.rt.listening.headphones = Some(false);
    p.rt.model.output = AudioOutput::Bluetooth("AA:BB".into());
    p.rt.bluetooth_peer_lost("test");
    p.pass();
    assert!(p.rt.wait_for_lost_peer());
    p.pass();
}

#[test]
fn a_guest_whose_key_waited_goes_on_in_headphones_plugged_in_meanwhile() {
    let (mut p, guest) = with_guest("guest-wait-plug");
    p.rt.model.settings.speaker = true;
    p.pass();
    plugged_while_waiting(&mut p);
    let before = guest.see().quiet.clone();
    let outputs = guest.see().outputs;
    p.rt.jack_changed(true).unwrap();
    p.pass();
    assert_eq!(guest.see().outputs, outputs + 1, "it opens there");
    let lost = p.rt.listening.lost_peer.as_mut().unwrap();
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(120))
        .unwrap();
    (lost.since, lost.radio) = (long_ago, Some(long_ago));
    if let Some(play) = lost.play.as_mut() {
        *play = long_ago;
    }
    p.rt.ui.notice.clear();
    p.rt.lost_peer_tick();
    assert_eq!(guest.see().quiet, before, "silenced in use");
    assert_eq!(p.rt.ui.notice, "");
    assert!(p.rt.listening.lost_peer.is_none());
}

#[test]
fn headphones_that_return_after_a_plug_start_no_paused_music() {
    let mut p = Player::new("wait-plug-return", &[5], 0, RepeatMode::Off, true);
    plugged_while_waiting(&mut p);
    p.rt.jack_changed(true).unwrap();
    assert!(p.rt.listening.lost_peer.as_ref().unwrap().play.is_none());
}

#[test]
fn headphones_that_return_start_no_music_for_a_guest() {
    let (mut p, _guest) = with_guest("guest-return");
    p.rt.listening.lost_peer = LostPeer::at_start(Some("AA:BB".into()), true, Instant::now());
    p.rt.listening.lost_peer.as_mut().unwrap().play = Some(Instant::now());
    leave(&mut p);
    assert!(
        p.rt.listening.lost_peer.as_ref().unwrap().play.is_none(),
        "its Play is gone"
    );
}

#[test]
fn the_sleep_timer_silences_a_guest_with_music_paused() {
    let (mut p, guest) = with_guest("guest-timer");
    guest.see().sounding = true;
    p.rt.set_sleep_timer(reborn_core::SleepChoice::Minutes(1));
    p.pass();
    assert!(guest.see().quiet.is_empty());
    p.rt.model.sleep_timer.as_mut().unwrap().until = Some(Instant::now());
    p.pass();
    assert_eq!(guest.see().quiet, [Quiet::SleepTimer]);
    assert_eq!(p.rt.ui.notice, "Sleep timer paused playback");
}

#[test]
fn a_sounding_guest_keeps_the_player_awake_and_a_silent_one_is_closed_for_sleep() {
    let (mut p, guest) = with_guest("guest-sleep");
    p.rt.model.screen_off = true;
    guest.see().sounding = true;
    assert!(p.rt.audible());
    let need = p.rt.awake_need(Instant::now()).unwrap();
    assert_eq!(need.why, reborn_platform::power::AwakeReason::Playing);
    assert_eq!(p.rt.prepare_sleep(), Err("playback_active".into()));
    assert_eq!(guest.see().released, 0, "still playing");
    guest.see().sounding = false;
    guest.see().stuck = true;
    assert_eq!(p.rt.prepare_sleep(), Err("still open".into()));
    assert!(!p.rt.sleep_prepared);
    guest.see().stuck = false;
    p.rt.prepare_sleep().unwrap();
    assert_eq!(guest.see().released, 2);
}

#[test]
fn a_sleep_request_closes_a_guest_before_the_platform_looks() {
    let (mut p, guest) = with_guest("guest-request");
    // No platform service here: the request itself fails after the preparation.
    let _ =
        p.rt.effect(Effect::Platform(reborn_core::PlatformTask::SleepRequest));
    assert_eq!(guest.see().released, 1);
}

#[test]
fn a_guest_waiting_to_come_or_go_keeps_the_loop_quick() {
    let mut p = quiet_player("guest-quick");
    p.rt.play_control(PlaybackAction::Stop).unwrap();
    p.rt.model.screen_off = true;
    p.rt.headless = false;
    assert!(p.rt.dark_and_quiet());
    p.rt.listening
        .sound
        .enter(Box::new(Stand::default()))
        .unwrap();
    assert!(!p.rt.dark_and_quiet());
    p.rt.headless = true;
    p.pass();
    p.rt.headless = false;
    assert!(p.rt.dark_and_quiet());
    p.rt.listening.sound.leave(true);
    assert!(!p.rt.dark_and_quiet());
}

#[test]
fn loud_listening_counts_a_guest() {
    let (mut p, guest) = with_guest("guest-loud");
    p.rt.model.settings.loud_ok = true;
    p.rt.model.settings.volume = 100;
    p.rt.loud_listening_tick(Duration::from_secs(5));
    assert_eq!(p.rt.model.settings.loud_seconds, 0);
    guest.see().sounding = true;
    p.rt.loud_listening_tick(Duration::from_secs(5));
    assert_eq!(p.rt.model.settings.loud_seconds, 5);
}

#[test]
fn a_stop_closes_a_guest() {
    let (mut p, guest) = with_guest("guest-stop");
    let log = p.main.log.clone();
    assert!(shut_down(&mut p.rt, &log, None).is_none());
    assert_eq!(guest.see().released, 1);
}

#[test]
fn a_guest_after_another_keeps_the_music_waiting() {
    for (name, sounded) in [("silent", false), ("heard", true)] {
        let (mut p, first) = with_guest(&format!("guest-two-{name}"));
        p.rt.listening.sound.leave(true);
        let second = Stand::default();
        p.rt.listening
            .sound
            .enter(Box::new(second.clone()))
            .unwrap();
        p.pass();
        assert_eq!(first.see().released, 1);
        assert_eq!(second.see().admitted, [Ok(())], "in the same pass");
        assert!(!went_on(&p), "no music in between");
        second.see().last = sounded.then(Instant::now);
        leave(&mut p);
        assert_eq!(went_on(&p), !sounded, "{name}");
    }
}

#[test]
fn a_guest_that_leaves_before_it_was_let_in_changes_nothing() {
    let mut p = Player::new("guest-brief", &[20], 0, RepeatMode::Off, false);
    p.until(1, 200);
    let guest = Stand::default();
    p.rt.listening.sound.enter(Box::new(guest.clone())).unwrap();
    p.rt.listening.sound.leave(true);
    p.pass();
    assert!(guest.see().admitted.is_empty());
    assert_eq!(p.rt.model.playback, PlaybackState::Playing);
}

#[test]
fn nobody_comes_while_a_sleep_is_prepared() {
    let mut p = quiet_player("guest-asleep");
    p.rt.pause();
    p.rt.sleep_prepared = true;
    let guest = Stand::default();
    p.rt.listening.sound.enter(Box::new(guest.clone())).unwrap();
    p.pass();
    assert!(guest.see().admitted.is_empty());
    assert!(!p.rt.sound_due(), "the loop does not spin on it");
    p.rt.sleep_prepared = false;
    assert!(p.rt.sound_due());
    p.pass();
    assert_eq!(guest.see().admitted, [Ok(())]);
    p.rt.sleep_prepared = true;
    p.rt.listening.sound.leave(true);
    assert!(p.rt.sound_due(), "one that goes is not kept");
}

#[test]
fn a_switch_moves_a_guest_and_starts_no_music() {
    let (mut p, guest) = with_guest("guest-switch");
    let headphones = AudioOutput::Bluetooth("01:02:03:04:05:06".into());
    p.rt.bt_state = crate::bluetooth_epoch_tests::status(10);
    p.rt.model.settings.speaker = true;
    p.rt.listening.headphones = Some(false);
    p.rt.listening.lost_peer =
        LostPeer::at_start(Some("01:02:03:04:05:06".into()), true, Instant::now());
    p.rt.listening.lost_peer.as_mut().unwrap().play = Some(Instant::now());
    p.rt.sound_tick();
    p.rt.switch(headphones).unwrap();
    assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    p.rt.sound_tick();
    p.rt.bt_state = crate::bluetooth_epoch_tests::status(11);
    p.rt.sound_tick();
    assert_eq!(guest.see().outputs, 2, "the headphones, then a new stream");
    p.rt.switch(AudioOutput::Wired).unwrap();
    p.rt.sound_tick();
    assert_eq!(guest.see().outputs, 3, "the speaker, chosen");
    assert!(guest.see().quiet.is_empty());
}

#[test]
fn the_pass_that_lets_a_guest_in_or_out_comes_at_once() {
    let mut p = quiet_player("guest-at-once");
    p.rt.pause();
    p.rt.model.screen_off = true;
    let wait = |p: &mut Player| {
        let from = Instant::now();
        p.main.wait(&mut p.rt);
        from.elapsed()
    };
    p.rt.ui.playlists.loaded = true;
    while p.rt.ui.prewarm(&p.rt.model, &p.rt.model.library.tracks) {}
    const LONG: Duration = Duration::from_millis(400);
    assert!(wait(&mut p) >= LONG, "nothing to do");
    p.rt.listening
        .sound
        .enter(Box::new(Stand::default()))
        .unwrap();
    assert!(wait(&mut p) < LONG, "one comes");
    p.pass();
    p.rt.dirty.render = false;
    assert!(wait(&mut p) >= LONG, "it is in");
    p.rt.listening.sound.leave(true);
    assert!(wait(&mut p) < LONG, "it goes");
}

#[test]
fn a_guest_gone_silent_holds_the_headset_awake_as_a_pause_does() {
    let (mut p, guest) = with_guest("guest-headset");
    p.rt.headless = false;
    let paused = p.rt.listening.paused_at.unwrap();
    p.rt.automatic_sleep_tick();
    assert_eq!(p.rt.listening.headset_paused, None, "on the jack");
    p.rt.bt_state = crate::bluetooth_epoch_tests::status(10);
    p.rt.model.output = AudioOutput::Bluetooth("01:02:03:04:05:06".into());
    p.rt.automatic_sleep_tick();
    assert_eq!(p.rt.listening.headset_paused, Some(paused));
    let last = paused + Duration::from_millis(1);
    guest.see().last = Some(last);
    p.rt.automatic_sleep_tick();
    assert_eq!(p.rt.listening.headset_paused, Some(last));
}

#[test]
fn a_book_goes_on_a_little_before_where_a_guest_stopped_it() {
    use reborn_platform::sound::Interrupted;
    let (mut p, _guest) = with_guest("guest-book");
    let part = p.rt.model.current().unwrap().path.clone();
    p.rt.model.book = Some(reborn_core::books::Listening {
        key: "book".into(),
        title: "Book".into(),
        author: String::new(),
        parts: vec![part],
        part_ms: vec![20_000],
        chapters: Vec::new(),
        speed: 1.0,
    });
    p.rt.listening.sound.leave(false);
    p.pass();
    assert!(!went_on(&p));
    p.rt.model.position_ms = 12_000;
    let paused_at = Instant::now().checked_sub(Duration::from_secs(31));
    p.rt.listening.paused_at = paused_at;
    // A start that fails would put the position back; one that waits for headphones does not.
    p.rt.listening.headphones = Some(false);
    p.rt.listening.lost_peer = LostPeer::at_start(Some("AA:BB".into()), true, Instant::now());
    p.rt.music_goes_on(Interrupted {
        paused_at,
        speaker: false,
    });
    assert!(p.rt.listening.lost_peer.as_ref().unwrap().play.is_some());
    assert_eq!(p.rt.model.position_ms, 7_000);
}

/// The screen over a guest is this player's own; only the platform's apps read the time.
#[test]
fn the_screen_timeout_is_left_for_the_platforms_apps_alone() {
    let (mut p, _guest) = with_guest("guest-screen-timeout");
    p.rt.screen_timeout_tick();
    assert_eq!(p.rt.timeout_published, None);
    p.rt.model.platform.snapshot.apps = Some(Default::default());
    p.rt.screen_timeout_tick();
    let time = p.rt.model.effective_screen_timeout();
    assert_eq!(p.rt.timeout_published, Some(time));
}
