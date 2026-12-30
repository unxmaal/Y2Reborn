//! The stopwatch and the timer in the whole player: what keeps it awake, and the timer's end.
use super::guest_tests::{went_on, with_guest};
use super::*;
use crate::playback::tone::Way;
use reborn_core::platform::{ChargingState, LowBattery};
use reborn_core::stopwatch::Timer;
use reborn_core::{NormalizedInput as N, PhysicalControl as C};
use reborn_platform::{power::AwakeReason, scrobble::boottime_ms};

pub(super) fn dark(name: &str) -> Player {
    let mut p = Player::new(name, &[2], 0, RepeatMode::Off, false);
    p.rt.play_control(PlaybackAction::Stop).unwrap();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    p.rt.model.playback = PlaybackState::Stopped;
    p.rt.model.screen_off = true;
    p.rt.headless = false;
    p.rt.model.platform.battery.cable = false;
    p.rt.model.platform.battery.charging = ChargingState::OnBattery;
    p.rt.dark_since = Instant::now().checked_sub(Duration::from_secs(3));
    p
}

pub(super) fn why(p: &Player) -> Option<AwakeReason> {
    p.rt.awake_need(Instant::now()).map(|need| need.why)
}

#[test]
fn a_running_stopwatch_never_keeps_the_player_awake() {
    let mut p = dark("clocks-watch");
    let timers = p.rt.dark_timers().count();
    p.rt.ui.clocks.stopwatch.toggle(boottime_ms());
    assert!(p.rt.ui.clocks.stopwatch.running());
    assert_eq!((why(&p), p.rt.dark_timers().count()), (None, timers));
    assert!(p.rt.dark_and_quiet());
    p.rt.headless = true;
}

#[test]
fn a_timer_keeps_the_player_awake_only_while_it_runs_and_leaves_wifi_alone() {
    let mut p = dark("clocks-timer");
    p.rt.wifi_state.enabled = true;
    assert_eq!((why(&p), p.rt.dark_timers().count()), (None, 2));
    p.rt.ui.clocks.timer = Some(Timer::new(5, boottime_ms()));
    assert_eq!(why(&p), Some(AwakeReason::Busy));
    assert!(!p.rt.wifi_wanted(Instant::now()));
    assert!(p.rt.dark_and_quiet(), "the loop rests");
    // Wi-Fi's idle end and the timer's; the sleep waits.
    let due: Vec<_> = p.rt.dark_timers().collect();
    assert_eq!(due.len(), 2);
    let end = Instant::now() + Duration::from_secs(300);
    let near = |at: &&Instant| {
        let off = at.saturating_duration_since(end) + end.saturating_duration_since(**at);
        off < Duration::from_secs(2)
    };
    assert_eq!(due.iter().filter(near).count(), 1);
    assert_eq!(p.rt.sleep_objection(), None, "asked for, the sleep comes");
    p.rt.ui.clocks.timer = None;
    assert_eq!((why(&p), p.rt.dark_timers().count()), (None, 2));
    p.rt.headless = true;
}

#[test]
fn a_nearly_empty_battery_goes_before_the_timer() {
    let mut p = dark("clocks-battery");
    p.rt.ui.clocks.timer = Some(Timer::new(5, boottime_ms()));
    p.rt.model.platform.battery.level = LowBattery::Low;
    assert_eq!(why(&p), Some(AwakeReason::Busy));
    p.rt.model.platform.battery.level = LowBattery::Critical;
    assert_eq!(why(&p), None);
    assert!(p.rt.ui.clocks.timer.is_some(), "it still ends when awake");
    p.rt.model.platform.battery.charging = ChargingState::Charging;
    assert_eq!(why(&p), Some(AwakeReason::Busy));
    p.rt.headless = true;
}

/// y2r-tub: in the pocket the reports, the battery and the card's list are looked at seldom.
#[test]
fn a_song_in_the_dark_lets_the_reports_and_the_battery_rest() {
    let mut p = dark("clocks-song");
    let long = |s| Instant::now().checked_sub(Duration::from_secs(s)).unwrap();
    p.rt.model.playback = PlaybackState::Playing;
    assert!(p.rt.audible() && p.rt.dark_at_rest() && !p.rt.dark_and_quiet());
    let mut reports = 0;
    for _ in 0..5 {
        *p.main.last_snapshot.lock().unwrap() = json!(null);
        p.main.periodic = long(3);
        p.main.periodic(&mut p.rt);
        reports += usize::from(!p.main.last_snapshot.lock().unwrap().is_null());
    }
    assert_eq!(reports, 1, "once as it begins");
    p.main.snapshot_taken = long(31);
    p.main.periodic = long(3);
    p.main.periodic(&mut p.rt);
    assert!(!p.main.last_snapshot.lock().unwrap().is_null(), "seldom");
    // The battery and the media.
    p.main.observed = long(3);
    assert!(!p.main.observation_due(p.rt.dark_at_rest()));
    p.main.last_sd = true;
    assert!(p.main.observation_due(p.rt.dark_at_rest()), "the card went");
    p.main.card_here = || true;
    assert!(!p.main.observation_due(p.rt.dark_at_rest()));
    p.main.observed = long(11);
    assert!(p.main.observation_due(p.rt.dark_at_rest()));
    // Lit, at once again.
    p.rt.model.screen_off = false;
    p.main.observed = long(3);
    assert!(!p.rt.dark_at_rest() && p.main.observation_due(p.rt.dark_at_rest()));
    p.rt.model.playback = PlaybackState::Stopped;
    p.rt.headless = true;
}

/// y2r-r5b, y2r-tub: the battery is looked at seldom while a song plays in the dark; Wi-Fi's wait
/// after a glance ends on time all the same, and the usual one is not cut short.
#[test]
fn a_song_in_the_dark_does_not_lengthen_the_wait_after_a_glance() {
    let mut p = dark("clocks-song-glance");
    let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
    p.rt.model.playback = PlaybackState::Playing;
    p.rt.wifi_state.enabled = true;
    let mut tried_off = |glance, dark_secs| {
        p.rt.wifi_glance = glance;
        (p.rt.wifi_idle_off, p.rt.wifi_idle_failed) = (false, false);
        p.rt.dark_since = ago(dark_secs);
        // Just looked at the battery: the next look is ten seconds away.
        p.main.observed = Instant::now();
        p.main.periodic = ago(3).unwrap();
        assert!(p.rt.audible() && p.rt.dark_at_rest());
        p.main.periodic(&mut p.rt);
        assert!(!p.main.observation_due(p.rt.dark_at_rest()));
        p.main.ui_and_jack(&mut p.rt);
        p.rt.wifi_idle_off || p.rt.wifi_idle_failed
    };
    assert!(!tried_off(true, 55), "not before the minute");
    assert!(tried_off(true, 61), "a glance");
    assert!(!tried_off(false, 61), "a long look");
    assert!(tried_off(false, 301), "the usual wait");
    p.rt.model.playback = PlaybackState::Stopped;
    p.rt.headless = true;
}

/// What the tone's stand-in output saw.
#[derive(Default)]
pub(super) struct Heard {
    pub(super) opened: Vec<Way>,
    pub(super) written: u64,
    pub(super) closed: usize,
    pub(super) refuse: bool,
}
struct Out(Arc<Mutex<Heard>>);
impl reborn_audio::AudioSink for Out {
    fn parameters(&self) -> reborn_audio::Parameters {
        reborn_audio::Parameters {
            rate: 44_100,
            period: 512,
            buffer: 4096,
            format: reborn_core::PcmFormat::S16LE,
            channels: 2,
            hardware_mixer_gain_db: None,
            device: "test".into(),
            fallback: false,
            fallback_reason: String::new(),
            hp_level_live: None,
            level_raised: false,
        }
    }
    fn write(&mut self, pcm: &[u8]) -> Result<usize, String> {
        thread::sleep(Duration::from_millis(3));
        self.0.lock().unwrap().written += pcm.len() as u64 / 4;
        Ok(pcm.len() / 4)
    }
    fn discard(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn delay(&self) -> u64 {
        0
    }
}
impl Drop for Out {
    fn drop(&mut self) {
        self.0.lock().unwrap().closed += 1;
    }
}
pub(super) fn listen(p: &mut Player) -> Arc<Mutex<Heard>> {
    let heard = Arc::new(Mutex::new(Heard::default()));
    let seen = heard.clone();
    p.rt.listening.headphones = Some(true);
    p.rt.listening.tone_open = Arc::new(move |way, _| {
        let mut h = seen.lock().unwrap();
        h.opened.push(way.clone());
        if h.refuse {
            return Err("busy".into());
        }
        Ok(Box::new(Out(seen.clone())))
    });
    heard
}
fn end_timer(p: &mut Player) {
    p.rt.ui.clocks.timer = Some(Timer::new(5, 0));
    p.rt.clocks_at(300_000);
    assert!(p.rt.ui.timer_rings());
}
/// Passes with their frames drawn, until `done`.
pub(super) fn passes(p: &mut Player, what: &str, done: impl Fn(&Player) -> bool) {
    let limit = Instant::now() + Duration::from_secs(8);
    while !done(p) {
        let state = (
            &p.rt.ui.notice,
            p.rt.model.playback,
            p.rt.listening.paused_at,
        );
        assert!(Instant::now() < limit, "{what}: {state:?}");
        p.rt.dirty.render = false;
        p.pass();
        thread::sleep(Duration::from_millis(5));
    }
}
pub(super) fn sounds(heard: &Arc<Mutex<Heard>>) -> impl Fn(&Player) -> bool {
    let heard = heard.clone();
    move |_| heard.lock().unwrap().written > 2_000
}
fn press(p: &mut Player, key: C) -> bool {
    p.rt.locked_out(N::Press(key))
}

#[test]
fn the_end_waits_for_its_time_lights_the_screen_and_changes_no_page() {
    let mut p = dark("clocks-end");
    p.rt.headless = true;
    p.rt.ui.clocks.timer = Some(Timer::new(5, 1_000));
    p.rt.clocks_at(300_999);
    assert!(p.rt.model.screen_off && !p.rt.ui.timer_rings());
    let screen = p.rt.model.screen;
    p.rt.model.navigation.modal = Some(reborn_core::Modal::QuickMenu);
    // An hour late, as after a sleep.
    p.rt.clocks_at(4_000_000);
    assert!(!p.rt.model.screen_off && p.rt.ui.clocks.timer.is_none());
    assert!(p.rt.ui.timer_rings() && p.rt.model.screen == screen);
    assert!(
        p.rt.model.navigation.modal.is_some(),
        "still there after it"
    );
    let now = p.rt.last_activity;
    let mut felt = |secs| p.rt.timer_felt(now + Duration::from_secs(secs));
    assert!(felt(0) && !felt(0) && felt(1), "one a second");
    assert!((2..=60).filter(|&s| felt(s)).count() == 18);
    p.rt.model.screen_off = true;
    assert_eq!(why(&p), Some(AwakeReason::Busy), "until it was heard");
    press(&mut p, C::Select);
    assert!(!p.rt.timer_felt(now + Duration::from_secs(3)));
}

#[test]
fn a_prepared_sleep_is_finished_before_the_timer_ends() {
    let mut p = dark("clocks-asleep");
    p.rt.headless = true;
    p.rt.ui.clocks.timer = Some(Timer::new(5, 0));
    p.rt.sleep_prepared = true;
    p.rt.clocks_at(400_000);
    assert!(!p.rt.ui.timer_rings() && p.rt.ui.clocks.timer.is_some());
    p.rt.sleep_prepared = false;
    p.rt.clocks_at(400_001);
    assert!(p.rt.ui.timer_rings() && !p.rt.model.screen_off);
}

#[test]
fn music_pauses_after_the_alert_is_drawn_and_goes_on_when_it_is_closed() {
    let mut p = Player::new("clocks-music", &[20], 0, RepeatMode::Off, false);
    let heard = listen(&mut p);
    p.until(1, 200);
    end_timer(&mut p);
    p.rt.dirty.render = true;
    p.pass();
    assert_eq!(p.rt.model.playback, PlaybackState::Playing, "not drawn yet");
    passes(&mut p, "tone", sounds(&heard));
    assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    assert_eq!(heard.lock().unwrap().opened.len(), 1);
    assert!(p.rt.ringing());
    assert!(press(&mut p, C::PlayPause), "not a Play of its own");
    p.rt.ring_tick();
    let early = heard.lock().unwrap().closed == 0;
    assert!(
        !early || p.rt.model.playback == PlaybackState::Paused,
        "never both"
    );
    passes(&mut p, "music", went_on);
    assert_eq!(heard.lock().unwrap().closed, 1);
    assert!(!p.rt.ringing() && p.rt.listening.ring.is_none());
}

#[test]
fn an_output_that_never_answers_does_not_hold_the_player_awake_for_good() {
    let mut p = dark("clocks-stuck");
    p.rt.headless = true;
    listen(&mut p);
    let (_hold, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    p.rt.listening.tone_open = Arc::new(move |_, _| {
        let _ = held.lock().unwrap().recv();
        Err("late".into())
    });
    end_timer(&mut p);
    p.rt.dirty.render = false;
    p.pass();
    press(&mut p, C::Back);
    p.run(Duration::from_millis(60));
    assert!(p.rt.ringing(), "its output may still be open");
    let ring = p.rt.listening.ring.as_mut().unwrap();
    ring.closed = Instant::now().checked_sub(Duration::from_secs(11));
    p.pass();
    assert!(!p.rt.ringing() && p.rt.listening.ring.is_none());
}

#[test]
fn paused_music_stays_paused_after_the_timer() {
    let mut p = Player::new("clocks-paused", &[20], 0, RepeatMode::Off, false);
    let heard = listen(&mut p);
    p.until(1, 200);
    p.rt.effect(Effect::TogglePlayback).unwrap();
    end_timer(&mut p);
    passes(&mut p, "tone", sounds(&heard));
    press(&mut p, C::Back);
    passes(&mut p, "end", |p| p.rt.listening.ring.is_none());
    p.run(Duration::from_millis(100));
    assert!(!went_on(&p));
}

#[test]
fn an_app_is_released_before_the_tone_and_stays_quiet() {
    for stuck in [false, true] {
        let (mut p, guest) = with_guest("clocks-guest");
        let heard = listen(&mut p);
        guest.see().sounding = true;
        guest.see().stuck = stuck;
        end_timer(&mut p);
        assert_eq!(guest.see().released, 0, "the alert comes first");
        if stuck {
            let released = guest.clone();
            passes(&mut p, "release", move |_| released.see().released == 1);
            p.run(Duration::from_millis(100));
            assert!(heard.lock().unwrap().opened.is_empty(), "no tone over it");
            assert!(p.rt.ui.timer_rings());
        } else {
            passes(&mut p, "tone", sounds(&heard));
        }
        assert_eq!(guest.see().released, 1);
        assert!(p.rt.listening.sound.taken() && !guest.see().sounding);
        press(&mut p, C::Back);
        passes(&mut p, "end", |p| p.rt.listening.ring.is_none());
        assert!(!went_on(&p));
        assert!(guest.see().quiet.is_empty() && guest.see().admitted.len() == 1);
    }
}

#[test]
fn an_app_that_opens_while_it_rings_waits_for_the_output() {
    let mut p = Player::new("clocks-late-app", &[20], 0, RepeatMode::Off, false);
    let heard = listen(&mut p);
    end_timer(&mut p);
    passes(&mut p, "tone", sounds(&heard));
    let guest = super::guest_tests::Stand::default();
    p.rt.listening.sound.enter(Box::new(guest.clone())).unwrap();
    p.run(Duration::from_millis(60));
    assert!(guest.see().admitted.is_empty(), "the tone has it");
    press(&mut p, C::Back);
    let seen = guest.clone();
    passes(&mut p, "let in", move |_| seen.see().admitted == [Ok(())]);
    assert_eq!(heard.lock().unwrap().closed, 1);
}

#[test]
fn any_button_silences_it_locked_or_not_and_does_nothing_else() {
    for key in [
        C::PlayPause,
        C::Next,
        C::VolumeUp,
        C::Power,
        C::Back,
        C::Select,
    ] {
        let mut p = dark("clocks-keys");
        p.rt.headless = true;
        p.rt.ui.locked = true;
        // Held as the timer ends: its release is nobody's.
        assert!(!p.rt.timer_takes(N::Press(C::Previous)));
        end_timer(&mut p);
        assert!(!p.rt.timer_takes(N::Release(C::Previous)) && p.rt.ui.timer_rings());
        p.rt.model.screen_off = true;
        p.rt.ui.notice.clear();
        assert!(press(&mut p, key), "{key:?}");
        assert!(!p.rt.ui.timer_rings() && !p.rt.model.screen_off);
        assert_eq!(p.rt.ui.notice, "The timer ended", "not the lock's words");
        // Power held on is no unlocking and no menu.
        for rest in [N::LongPress(key), N::Repeat(key), N::Release(key)] {
            assert!(p.rt.locked_out(rest), "{rest:?}");
        }
        assert!(p.rt.ui.locked && p.rt.model.navigation.modal.is_none());
        assert_eq!(p.rt.locked_out(N::Press(key)), key != C::Power, "as before");
    }
}

const KEYS: [C; 8] = [
    C::Select,
    C::Back,
    C::Previous,
    C::Next,
    C::PlayPause,
    C::Power,
    C::VolumeUp,
    C::VolumeDown,
];

#[test]
fn a_press_belongs_to_the_side_of_the_alert_it_began_on() {
    let mut p = dark("clocks-sides");
    p.rt.headless = true;
    let reached = |p: &mut Player, input: N| !p.rt.locked_out(input);
    for key in KEYS {
        // Down before the alert, which begins and stays: all of it still arrives.
        assert!(reached(&mut p, N::Press(key)));
        end_timer(&mut p);
        for input in [N::LongPress(key), N::Repeat(key), N::Release(key)] {
            assert!(reached(&mut p, input) && p.rt.ui.timer_rings(), "{input:?}");
        }
        // The press that closes it, and what follows with the alert gone, reach nobody.
        for input in [
            N::Press(key),
            N::LongPress(key),
            N::Repeat(key),
            N::Release(key),
        ] {
            assert!(
                !reached(&mut p, input) && !p.rt.ui.timer_rings(),
                "{input:?}"
            );
        }
        assert!(p.rt.listening.ring.take().is_some());
        // The next one is an ordinary press again.
        assert!(reached(&mut p, N::Press(key)) && reached(&mut p, N::Release(key)));
        // The alert begins and is closed by another button while this one is down.
        let other = if key == C::Back { C::Next } else { C::Back };
        assert!(reached(&mut p, N::Press(key)));
        end_timer(&mut p);
        assert!(!reached(&mut p, N::Press(other)));
        assert!(reached(&mut p, N::Repeat(key)) && reached(&mut p, N::Release(key)));
        assert!(!reached(&mut p, N::Release(other)));
        p.rt.listening.ring = None;
        // Given up rather than let go.
        end_timer(&mut p);
        assert!(!reached(&mut p, N::Press(key)) && !reached(&mut p, N::Cancel(key)));
        p.rt.listening.ring = None;
        assert!(reached(&mut p, N::Press(key)) && reached(&mut p, N::Cancel(key)));
    }
}

#[test]
fn a_turn_closes_it_and_the_rest_of_the_turn_does_nothing() {
    let mut p = dark("clocks-turn");
    p.rt.headless = true;
    end_timer(&mut p);
    assert!(p.rt.locked_out(N::WheelClockwise(2)) && !p.rt.ui.timer_rings());
    assert!(p.rt.locked_out(N::WheelClockwise(1)), "the same turn");
    thread::sleep(Duration::from_millis(450));
    assert!(!p.rt.locked_out(N::WheelClockwise(1)));
}

#[test]
fn headphone_buttons_and_the_socket_silence_it() {
    let mut p = dark("clocks-remote");
    p.rt.headless = true;
    end_timer(&mut p);
    p.rt.remote_button(avrcp::RemoteAction::Next).unwrap();
    assert!(!p.rt.ui.timer_rings());
    p.pass();
    end_timer(&mut p);
    p.rt.play_control(PlaybackAction::Stop).unwrap();
    assert!(!p.rt.ui.timer_rings());
}

#[test]
fn the_tone_goes_where_the_music_goes_or_nowhere() {
    let mut p = dark("clocks-way");
    p.rt.headless = true;
    let heard = listen(&mut p);
    p.rt.listening.headphones = Some(false);
    p.rt.model.settings.speaker = false;
    end_timer(&mut p);
    p.rt.dirty.render = false;
    p.run(Duration::from_millis(100));
    assert!(
        heard.lock().unwrap().opened.is_empty(),
        "nothing plugged in"
    );
    press(&mut p, C::Back);
    passes(&mut p, "end", |p| p.rt.listening.ring.is_none());
    p.rt.model.settings.speaker = true;
    end_timer(&mut p);
    passes(&mut p, "tone", sounds(&heard));
    assert!(heard.lock().unwrap().opened[0].speaker);
    // Plugged in meanwhile: silent, the alert stays.
    p.rt.listening.headphones = Some(true);
    let h = heard.clone();
    passes(&mut p, "stop", move |_| h.lock().unwrap().closed == 1);
    assert!(p.rt.ui.timer_rings());
}

#[test]
fn an_output_that_refuses_leaves_the_alert_and_the_music_goes_on() {
    let mut p = Player::new("clocks-refused", &[20], 0, RepeatMode::Off, false);
    let heard = listen(&mut p);
    heard.lock().unwrap().refuse = true;
    p.until(1, 200);
    end_timer(&mut p);
    passes(&mut p, "pause", |p| {
        p.rt.model.playback == PlaybackState::Paused
    });
    p.run(Duration::from_millis(100));
    assert!(p.rt.ui.timer_rings() && !went_on(&p));
    assert_eq!(heard.lock().unwrap().opened.len(), 1, "asked for once");
    let began = p.rt.listening.ring.as_ref().unwrap().began;
    let felt = (0..60).filter(|&s| p.rt.timer_felt(began + Duration::from_secs(s)));
    assert_eq!(felt.count(), 20, "felt all the same");
    press(&mut p, C::Select);
    passes(&mut p, "music", went_on);
}

#[test]
fn only_an_open_lit_page_is_drawn_again_each_second() {
    let mut p = dark("clocks-draw");
    p.rt.ui.clocks.stopwatch.toggle(0);
    let mut drawn = |lit: bool, filter: &str, at: u64| {
        p.rt.model.screen_off = !lit;
        p.rt.model.screen = Screen::DateTime;
        p.rt.model.navigation.filter = filter.into();
        p.rt.dirty.render = false;
        p.rt.clocks_at(at);
        p.rt.dirty.render
    };
    drawn(true, "stopwatch", 1_000);
    assert!(!drawn(true, "stopwatch", 1_900), "the same second");
    assert!(drawn(true, "stopwatch", 2_000));
    assert!(!drawn(true, "", 3_000) && !drawn(false, "stopwatch", 5_000));
    p.rt.headless = true;
}
