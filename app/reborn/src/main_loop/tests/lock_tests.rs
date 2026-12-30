//! Power, the lock and the dark: every button in every state, as the main loop passes it on.
use super::guest_tests::with_guest;
use super::*;
use reborn_core::{Action, NormalizedInput as N, PhysicalControl as C};
use reborn_platform::input::{ActionRouter, InputEvent, POWER_TAPS};

pub(super) struct Keys {
    router: ActionRouter,
    now: u64,
}
impl Keys {
    pub(super) fn new() -> Self {
        Self {
            router: ActionRouter::default(),
            now: 1_000_000_000,
        }
    }
    /// As `MainLoop::input`, `ms` after the one before.
    fn send(&mut self, p: &mut Player, ms: u64, input: N) -> Vec<Action> {
        self.now += ms * 1000;
        let event = InputEvent {
            device: "test".into(),
            kernel_mono_us: Some(self.now),
            input,
        };
        if p.rt.sleep_prepared || p.rt.locked_out(input) {
            return vec![];
        }
        self.router.set_context(p.rt.ui.button_context(&p.rt.model));
        let actions = self.router.route(&event, !p.rt.model.screen_off);
        for &action in &actions {
            let effect = p.rt.ui.model_action(&mut p.rt.model, action);
            let _ = p.rt.effect(effect);
        }
        actions
    }
    pub(super) fn tap(&mut self, p: &mut Player, ms: u64, key: C) -> Vec<Action> {
        let mut actions = self.send(p, ms, N::Press(key));
        actions.extend(self.send(p, 60, N::Release(key)));
        actions
    }
}

fn dark(p: &mut Player, dark: bool) {
    let _ = p.rt.effect(if dark {
        Effect::ScreenSleep
    } else {
        Effect::ScreenWake
    });
    assert_eq!(p.rt.model.screen_off, dark);
}
fn stopped(name: &str) -> Player {
    let mut p = quiet_player(name);
    p.rt.model.playback = PlaybackState::Stopped;
    p
}

const KEYS: [C; 7] = [
    C::Select,
    C::Back,
    C::Previous,
    C::Next,
    C::PlayPause,
    C::VolumeUp,
    C::VolumeDown,
];
/// What a button does in the dark besides lighting the screen.
fn act(key: C) -> Option<Action> {
    match key {
        C::Previous => Some(Action::PreviousTrack),
        C::Next => Some(Action::NextTrack),
        C::PlayPause => Some(Action::PlayPause),
        C::VolumeUp => Some(Action::VolumeUp),
        C::VolumeDown => Some(Action::VolumeDown),
        _ => None,
    }
}

#[test]
fn every_button_in_every_state() {
    for guest in [false, true] {
        for (off, locked, rings) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, false),
            (false, false, true),
            (false, true, true),
        ] {
            for key in KEYS.into_iter().chain([C::Power]) {
                let what =
                    format!("{key:?} guest {guest} dark {off} locked {locked} rings {rings}");
                let (mut p, _guest) = if guest {
                    let (p, stand) = with_guest("lock-table-guest");
                    (p, Some(stand))
                } else {
                    (stopped("lock-table"), None)
                };
                dark(&mut p, off);
                p.rt.ui.locked = locked;
                if rings {
                    p.rt.ui.show_timer_over("5 minutes".into());
                }
                let actions = Keys::new().tap(&mut p, 0, key);
                let lit = !p.rt.model.screen_off;
                let page = p.rt.ui.lock_page_shows();
                assert_eq!(p.rt.ui.locked, locked, "{what}");
                if rings {
                    // It closes the alert and does nothing else.
                    assert!(actions.is_empty() && lit && !page, "{what}: {actions:?}");
                    assert!(!p.rt.ui.timer_rings(), "{what}");
                } else if key == C::Power {
                    assert_eq!(lit, off || locked, "{what}");
                    assert_eq!(page, locked, "{what}");
                } else if locked {
                    assert!(actions.is_empty() && lit != off && page == lit, "{what}");
                } else if off {
                    let mut expected = vec![Action::ScreenWake];
                    expected.extend(act(key));
                    assert_eq!(actions, expected, "{what}");
                    assert!(lit, "{what}");
                } else {
                    assert!(!actions.is_empty() && lit, "{what}");
                    assert!(!actions.contains(&Action::ScreenWake), "{what}");
                }
            }
        }
    }
}

#[test]
fn with_the_setting_off_only_power_lights_the_screen() {
    let mut p = stopped("lock-setting");
    p.rt.effect(Effect::SetButtonsWake(false)).unwrap();
    dark(&mut p, true);
    let mut keys = Keys::new();
    for key in KEYS {
        let actions = keys.tap(&mut p, 500, key);
        assert_eq!(actions, act(key).into_iter().collect::<Vec<_>>(), "{key:?}");
        assert!(p.rt.model.screen_off, "{key:?}");
    }
    assert!(keys.send(&mut p, 500, N::WheelClockwise(1)).is_empty());
    // The Pocket layout is the same with the setting on.
    p.rt.model.settings.buttons_wake = true;
    p.rt.model.settings.buttons.active = "pocket".into();
    for key in KEYS {
        keys.tap(&mut p, 500, key);
        assert!(p.rt.model.screen_off, "{key:?} in Pocket");
    }
    keys.tap(&mut p, 2000, C::Power);
    assert!(!p.rt.model.screen_off);
}

#[test]
fn a_turn_that_lights_the_screen_moves_nothing() {
    let mut p = stopped("lock-turn");
    dark(&mut p, true);
    let mut keys = Keys::new();
    let turn = N::WheelClockwise(1);
    assert_eq!(keys.send(&mut p, 0, turn), [Action::ScreenWake]);
    for _ in 0..20 {
        assert!(keys.send(&mut p, 100, turn).is_empty());
    }
    assert_eq!(keys.send(&mut p, 500, turn), [Action::WheelClockwise(1)]);
}

#[test]
fn three_presses_lock_from_both_sides_and_the_first_acts_at_once() {
    for off in [false, true] {
        let mut p = stopped("lock-triple");
        dark(&mut p, off);
        let mut keys = Keys::new();
        keys.tap(&mut p, 0, C::Power);
        assert_eq!(p.rt.model.screen_off, !off, "at once");
        keys.tap(&mut p, 200, C::Power);
        assert!(!p.rt.ui.locked);
        assert_eq!(keys.tap(&mut p, 200, C::Power), [Action::PowerTriple(!off)]);
        assert!(p.rt.ui.locked);
        assert_eq!(p.rt.model.screen_off, off, "as before the first");
        // Lit it stays awake; dark again it sleeps as after any press.
        assert_eq!(p.rt.power_sleep_at.is_some(), off);
        assert!(p.rt.sleep_requested_at.is_none());
        // The same unlocks, and leaves the screen lit.
        for _ in 0..3 {
            keys.tap(&mut p, 200, C::Power);
        }
        assert!(!p.rt.ui.locked && !p.rt.model.screen_off);
    }
}

#[test]
fn slow_presses_and_a_hold_do_not_lock() {
    let mut p = stopped("lock-slow");
    let mut keys = Keys::new();
    for _ in 0..6 {
        keys.tap(&mut p, 600, C::Power);
        assert!(!p.rt.ui.locked);
    }
    keys.tap(&mut p, 5000, C::Power);
    keys.tap(&mut p, 100, C::Power);
    keys.send(&mut p, 100, N::Press(C::Power));
    keys.send(&mut p, 100, N::LongPress(C::Power));
    keys.send(&mut p, 100, N::Release(C::Power));
    keys.tap(&mut p, 100, C::Power);
    assert!(!p.rt.ui.locked);
}

#[test]
fn the_sleep_waits_until_no_third_press_can_follow() {
    let mut p = stopped("lock-sleep");
    let mut keys = Keys::new();
    keys.tap(&mut p, 0, C::Power);
    p.rt.power_tick();
    assert!(p.rt.model.screen_off && p.rt.sleep_requested_at.is_none());
    p.rt.headless = false;
    assert!(!p.rt.dark_and_quiet(), "the loop looks again soon");
    let waits = p.rt.power_sleep_at.take();
    assert!(p.rt.dark_and_quiet());
    p.rt.power_sleep_at = waits;
    p.rt.headless = true;
    p.rt.power_sleep_at = p.rt.power_sleep_at.map(|at| at - POWER_TAPS);
    p.rt.power_tick();
    assert!(p.rt.sleep_requested_at.is_some());
    // Lit again before: no sleep.
    let mut p = stopped("lock-sleep-not");
    keys.tap(&mut p, 5000, C::Power);
    keys.tap(&mut p, 900, C::Select);
    assert!(!p.rt.model.screen_off && p.rt.power_sleep_at.is_none());
    // Music plays: dark only.
    p.rt.model.playback = PlaybackState::Playing;
    keys.tap(&mut p, 5000, C::Power);
    assert!(p.rt.model.screen_off && p.rt.power_sleep_at.is_none());
}

#[test]
fn a_sleep_that_is_due_is_not_asked_for_when_things_changed() {
    type Change = fn(&mut Player);
    let changes: [(&str, Change, bool); 4] = [
        ("nothing", |_| (), true),
        ("lit", |p| p.rt.model.screen_off = false, false),
        ("asleep", |p| p.rt.sleep_prepared = true, false),
        (
            "music",
            |p| p.rt.model.playback = PlaybackState::Playing,
            false,
        ),
    ];
    for (what, change, sleeps) in changes {
        let mut p = stopped("lock-due");
        dark(&mut p, true);
        p.rt.power_sleep_at = Some(Instant::now());
        change(&mut p);
        p.rt.power_tick();
        assert_eq!(p.rt.sleep_requested_at.is_some(), sleeps, "{what}");
        assert_eq!(
            p.rt.sleep_attempt.is_some(),
            sleeps,
            "{what}: not even refused"
        );
        assert!(p.rt.power_sleep_at.is_none());
    }
}

#[test]
fn a_locked_player_woken_from_sleep_shows_the_lock_and_goes_dark_again() {
    let mut p = stopped("lock-woken");
    p.rt.ui.locked = true;
    dark(&mut p, true);
    p.rt.sleep_prepared = true;
    p.rt.restore_sleep(false).unwrap();
    assert!(!p.rt.model.screen_off && p.rt.ui.lock_page_shows());
    p.rt.ui.lock_page = p.rt.ui.lock_page.map(|at| at - Duration::from_secs(5));
    p.rt.power_tick();
    assert!(p.rt.model.screen_off);
}

#[test]
fn a_refused_press_on_a_lit_screen_shows_the_lock_once() {
    let mut p = stopped("lock-says");
    p.rt.ui.locked = true;
    let before = p.rt.last_activity;
    for input in KEYS
        .map(N::Press)
        .into_iter()
        .chain([N::WheelClockwise(1), N::WheelCounterClockwise(1)])
    {
        p.rt.ui.lock_page = None;
        p.rt.dirty.render = false;
        assert!(p.rt.locked_out(input), "{input:?}");
        assert!(p.rt.dirty.render && p.rt.ui.lock_page_shows(), "{input:?}");
        // More of them neither draw again nor make it stay longer.
        let until = p.rt.ui.lock_page;
        p.rt.dirty.render = false;
        assert!(p.rt.locked_out(input) && p.rt.locked_out(N::WheelClockwise(1)));
        assert!(
            !p.rt.dirty.render && p.rt.ui.lock_page == until,
            "{input:?}"
        );
    }
    assert_eq!(p.rt.last_activity, before, "the screen's time runs on");
    // The rest of a press says nothing.
    p.rt.ui.lock_page = None;
    for input in [
        N::LongPress(C::Next),
        N::Repeat(C::Next),
        N::Release(C::Next),
    ] {
        assert!(p.rt.locked_out(input), "{input:?}");
    }
    assert!(p.rt.ui.lock_page.is_none());
    // The timer's alert takes the press alone.
    p.rt.ui.show_timer_over("5 minutes".into());
    assert!(p.rt.locked_out(N::Press(C::Select)));
    assert!(p.rt.ui.lock_page.is_none());
    // Unlocked, a press is not refused.
    p.rt.ui.locked = false;
    assert!(!p.rt.locked_out(N::Press(C::Back)) && p.rt.ui.lock_page.is_none());
}

#[test]
fn a_refused_press_does_not_lengthen_a_look_from_the_dark() {
    let mut p = stopped("lock-says-glance");
    dark(&mut p, true);
    p.rt.ui.locked = true;
    Keys::new().tap(&mut p, 0, C::Power);
    p.rt.ui.lock_page = p.rt.ui.lock_page.map(|at| at - Duration::from_secs(5));
    assert!(p.rt.locked_out(N::WheelClockwise(1)));
    p.rt.power_tick();
    assert!(p.rt.model.screen_off);
}

#[test]
fn a_look_at_the_lock_from_the_dark_ends_in_the_dark() {
    let mut p = stopped("lock-glance");
    dark(&mut p, true);
    p.rt.ui.locked = true;
    let mut keys = Keys::new();
    keys.tap(&mut p, 0, C::Power);
    p.rt.power_tick();
    assert!(!p.rt.model.screen_off && p.rt.ui.lock_page_shows());
    p.rt.ui.lock_page = p.rt.ui.lock_page.map(|at| at - Duration::from_secs(5));
    p.rt.power_tick();
    assert!(p.rt.model.screen_off && p.rt.ui.locked);
    assert!(
        p.rt.power_sleep_at.is_some(),
        "and asleep again, as after Power"
    );
}
