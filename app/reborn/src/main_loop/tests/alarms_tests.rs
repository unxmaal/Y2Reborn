//! The alarm clock in the whole player: the chip, the ringing, its outputs and its answers.
use super::clocks_tests::{dark, listen, passes, sounds, why, Heard};
use super::*;
use reborn_core::alarms::{Alarm, Sound, SNOOZE_S, WEEKDAYS};
use reborn_core::platform::{ChargingState, LowBattery};
use reborn_core::{NormalizedInput as N, PhysicalControl as C};
use reborn_platform::power::AwakeReason;
use reborn_ui::Alert;
use std::sync::atomic::{AtomicBool, Ordering};

/// 29 December 2026, 20:00 UTC.
const EVENING: i64 = 1_798_574_400;
const SEVEN: i64 = EVENING + 11 * 3600;

struct Set {
    p: Player,
    heard: Arc<Mutex<Heard>>,
    /// What the clock chip was asked for.
    chip: Arc<Mutex<Vec<i64>>>,
    refused: Arc<AtomicBool>,
}

/// Dark and idle in the evening, with an alarm at 7:00.
fn evening(name: &str) -> Set {
    evening_of(dark(name))
}
fn evening_of(mut p: Player) -> Set {
    let heard = listen(&mut p);
    let (chip, refused) = (
        Arc::new(Mutex::new(vec![])),
        Arc::new(AtomicBool::new(false)),
    );
    let (asked, no) = (chip.clone(), refused.clone());
    p.rt.listening.alarm.set_chip = Arc::new(move |seconds| {
        asked.lock().unwrap().push(seconds);
        match no.load(Ordering::SeqCst) {
            true => Err("invalid_request".into()),
            false => Ok(()),
        }
    });
    p.rt.model.settings.time_zone = "UTC".into();
    p.rt.model.alarms.put(None, Alarm::new(7, 0), EVENING);
    let mut set = Set {
        p,
        heard,
        chip,
        refused,
    };
    set.at(EVENING);
    // The second time after a start is a test of its own.
    set.p.rt.listening.alarm.again = None;
    set
}

impl Set {
    fn at(&mut self, now: i64) {
        self.p.rt.model.alarms.clock_set = true;
        self.p.rt.ui.clock_fixed = Some(now);
        self.p.rt.alarms_tick();
        self.settle();
    }
    /// Until the chip has answered.
    fn settle(&mut self) {
        let limit = Instant::now() + Duration::from_secs(5);
        while self.p.rt.listening.alarm.unanswered() {
            assert!(Instant::now() < limit, "no answer");
            thread::sleep(Duration::from_millis(2));
            self.p.rt.alarms_tick();
        }
    }
    fn asked(&self) -> Vec<i64> {
        std::mem::take(&mut *self.chip.lock().unwrap())
    }
    fn rings(&self) -> bool {
        self.p.rt.ui.alarm_rings()
    }
    fn input(&mut self, input: N) -> bool {
        self.p.rt.locked_out(input)
    }
    fn until_it_sounds(&mut self) {
        self.p.rt.headless = true;
        passes(&mut self.p, "tone", sounds(&self.heard));
    }
}
impl Drop for Set {
    fn drop(&mut self) {
        self.p.rt.headless = true;
    }
}

#[test]
fn the_chip_is_set_once_and_the_player_may_sleep() {
    let mut s = evening("alarm-chip");
    assert_eq!(s.asked(), [11 * 3600 - 3]);
    for later in 1..20 {
        s.at(EVENING + later);
    }
    assert_eq!(s.asked(), [0; 0], "not again and again");
    assert_eq!(why(&s.p), None);
    assert_eq!(s.p.rt.sleep_objection(), None);
    assert!(s.p.rt.dark_and_quiet());
    s.at(SEVEN - 121);
    assert_eq!(why(&s.p), None);
    s.at(SEVEN - 120);
    assert_eq!(
        why(&s.p),
        Some(AwakeReason::Busy),
        "too late to fall asleep"
    );
    assert!(!s.p.rt.wifi_wanted(Instant::now()));
}

#[test]
fn the_chip_is_set_again_after_everything_that_moves_the_alarm() {
    type Act = fn(&mut Set);
    let cases: [(&str, Act, i64); 7] = [
        (
            "network time",
            |s| s.p.rt.ui.clock_fixed = Some(EVENING + 40),
            0,
        ),
        (
            "by hand",
            |s| s.p.rt.ui.clock_fixed = Some(EVENING + 7200),
            0,
        ),
        (
            "zone",
            |s| s.p.rt.model.settings.time_zone = "Europe/Paris".into(),
            10 * 3600 - 3,
        ),
        (
            "woken by a key",
            |s| drop(s.p.rt.restore_sleep(true)),
            11 * 3600 - 3,
        ),
        ("off", |s| s.change(0, |a| a.on = false), 0),
        ("deleted", |s| s.p.rt.model.alarms.remove(0, EVENING), 0),
        ("later", |s| s.change(0, |a| a.hour = 8), 12 * 3600 - 3),
    ];
    for (what, act, wanted) in cases {
        let mut s = evening(&format!("alarm-again-{}", what.replace(' ', "-")));
        s.asked();
        act(&mut s);
        // The time since the start goes on as before.
        let now = s.p.rt.ui.clock_fixed.unwrap();
        s.p.rt.alarms_at(now, EVENING);
        s.answered_at(now, EVENING);
        let wanted = match what {
            "network time" | "by hand" => SEVEN - now - 3,
            _ => wanted,
        };
        assert_eq!(s.asked(), [wanted], "{what}");
    }
}
impl Set {
    fn change(&mut self, at: usize, change: fn(&mut Alarm)) {
        let mut alarm = self.p.rt.model.alarms.list()[at].clone();
        change(&mut alarm);
        self.p.rt.model.alarms.put(Some(at), alarm, EVENING);
    }
    fn answered_at(&mut self, now: i64, running: i64) {
        let limit = Instant::now() + Duration::from_secs(5);
        while self.p.rt.listening.alarm.unanswered() {
            assert!(Instant::now() < limit, "no answer");
            thread::sleep(Duration::from_millis(2));
            self.p.rt.alarms_at(now, running);
        }
    }
}

/// The platform writes a new time into the chip's own clock only after the system's has jumped: an
/// alarm set in between is off by the jump.
#[test]
fn after_a_clock_change_the_chip_is_set_a_second_time() {
    let mut s = evening("alarm-jump");
    s.asked();
    for (now, wanted) in [
        (EVENING + 7200, 9 * 3600 - 3),
        (EVENING + 7230, 9 * 3600 - 33),
    ] {
        s.p.rt.alarms_at(now, now - 7200);
        s.answered_at(now, now - 7200);
        assert_eq!(s.asked(), [wanted]);
        let due = &mut s.p.rt.listening.alarm.again;
        *due = due.and(Some(Instant::now()));
    }
    assert!(!s.p.rt.listening.alarm.asking());
    s.p.rt.alarms_at(EVENING + 7260, EVENING + 60);
    assert_eq!(s.asked(), [0; 0], "twice, no more");
}

#[test]
fn a_restarted_player_reads_its_alarms_and_sets_the_chip() {
    let mut s = evening("alarm-restart");
    s.p.rt.save_marks_soon();
    s.p.rt.write_marks();
    s.asked();
    s.p.rt.model.alarms = crate::alarms::load(&s.p.root);
    let set_chip = s.p.rt.listening.alarm.set_chip.clone();
    s.p.rt.listening.alarm = Default::default();
    s.p.rt.listening.alarm.set_chip = set_chip;
    s.at(EVENING + 60);
    assert_eq!(s.asked(), [11 * 3600 - 63]);
}

#[test]
fn a_snooze_sets_the_chip_too() {
    let mut s = evening("alarm-snooze-chip");
    s.at(SEVEN);
    assert!(s.rings());
    s.asked();
    s.input(N::Press(C::Back));
    s.at(SEVEN + 1);
    assert_eq!(s.asked(), [SNOOZE_S - 1 - 3]);
}

#[test]
fn farther_than_the_chip_goes_it_is_set_anew_a_day_before_it_ends() {
    let mut s = evening("alarm-far");
    // Tuesday evening; the next one rings on Tuesday in a week.
    s.change(0, |a| (a.hour, a.days) = (21, 1 << 2));
    s.at(SEVEN - 9 * 3600);
    let next = EVENING + 3600 + 7 * 86_400;
    let now = SEVEN - 9 * 3600;
    assert!(next - now > 6 * 86_400);
    s.asked();
    s.change(0, |a| (a.hour, a.days) = (19, 1 << 2));
    s.at(EVENING + 1);
    let asked = s.asked();
    assert_eq!(asked, [7 * 86_400 - 3600 - 1 - 3]);
    // The range of the platform is never left.
    s.change(0, |a| (a.hour, a.minute, a.days) = (20, 0, 1 << 2));
    s.at(EVENING + 2);
    assert_eq!(s.asked(), [7 * 86_400 - 60 - 3]);
    s.at(EVENING + 5 * 86_400);
    assert_eq!(s.asked(), [0; 0]);
    s.at(EVENING + 6 * 86_400);
    assert_eq!(s.asked(), [86_400 - 3]);
}

#[test]
fn without_the_chip_it_stays_awake_only_for_a_near_one_and_says_so() {
    let mut s = evening("alarm-unset");
    s.refused.store(true, Ordering::SeqCst);
    s.p.rt.listening.alarm.woke();
    s.at(EVENING + 1);
    assert!(s.p.rt.ui.clocks.unsure);
    assert_eq!(s.p.rt.ui.notice, reborn_ui::alarms::UNSURE);
    s.asked();
    s.at(EVENING + 2);
    assert_eq!(s.asked(), [0; 0], "not in every pass");
    // The next try is neither said nor logged again.
    let logged = |s: &Set| {
        let events = s.p.rt.log.events(500, None, None, None);
        let ours = events.iter().filter(|e| e.event == "wake_alarm");
        ours.count()
    };
    let (before, _) = (logged(&s), std::mem::take(&mut s.p.rt.ui.notice));
    s.p.rt.listening.alarm.woke();
    s.at(EVENING + 3);
    assert_eq!((s.asked().len(), logged(&s)), (1, before));
    assert_eq!(s.p.rt.ui.notice, "");
    assert_eq!(why(&s.p), None, "eleven hours: asleep");
    s.at(SEVEN - 8 * 3600);
    assert_eq!(why(&s.p), Some(AwakeReason::Busy));
    assert!(s.p.rt.sleep_objection().is_some(), "not on Power either");
    s.p.rt.model.platform.battery.level = LowBattery::Critical;
    assert_eq!(why(&s.p), None, "not on an empty battery");
    s.p.rt.model.platform.battery.level = LowBattery::Normal;
    s.refused.store(false, Ordering::SeqCst);
    s.p.rt.listening.alarm.woke();
    s.at(SEVEN - 7 * 3600);
    assert!(!s.p.rt.ui.clocks.unsure);
    assert_eq!(why(&s.p), None);
}

#[test]
fn switched_off_the_chip_is_cleared() {
    let mut s = evening("alarm-power-off");
    s.asked();
    s.p.rt.clear_wake_alarm();
    assert_eq!(s.asked(), [0]);
    s.p.rt.clear_wake_alarm();
    assert_eq!(s.asked(), [0; 0]);
}

#[test]
fn it_lights_the_screen_rings_and_any_button_snoozes_it_locked_or_not() {
    for (i, key) in [C::Back, C::Power, C::PlayPause, C::VolumeUp]
        .into_iter()
        .enumerate()
    {
        let mut s = evening(&format!("alarm-snooze-{i}"));
        s.p.rt.ui.locked = i % 2 == 0;
        s.p.rt.headless = true;
        s.at(SEVEN);
        assert!(s.rings() && !s.p.rt.model.screen_off);
        s.until_it_sounds();
        assert!(s.input(N::Press(key)));
        assert!(!s.rings());
        assert!(s.input(N::LongPress(key)) && s.input(N::Release(key)));
        assert_eq!(s.p.rt.ui.locked, i % 2 == 0, "the lock stays");
        assert_eq!(s.p.rt.ui.notice, "Snoozed until 07:09");
        passes(&mut s.p, "closed", |p| p.rt.listening.alarm.rings.is_none());
        s.at(SEVEN + SNOOZE_S - 1);
        assert!(!s.rings());
        s.at(SEVEN + SNOOZE_S);
        assert!(s.rings());
    }
}

/// The press that answers it is the alarm's; the lock wants three more.
#[test]
fn power_three_times_snoozes_and_the_lock_stays_as_it_was() {
    for locked in [false, true] {
        let mut s = evening(&format!("alarm-triple-{locked}"));
        s.p.rt.ui.locked = locked;
        s.at(SEVEN);
        assert!(!s.p.rt.ui.lock_page_shows());
        let mut keys = super::lock_tests::Keys::new();
        for _ in 0..3 {
            keys.tap(&mut s.p, 200, C::Power);
        }
        assert_eq!(s.p.rt.ui.locked, locked);
        assert_eq!(s.p.rt.model.alarms.snoozed_until(), Some(SEVEN + SNOOZE_S));
    }
    let mut s = evening("alarm-then-lock");
    s.at(SEVEN);
    let mut keys = super::lock_tests::Keys::new();
    keys.tap(&mut s.p, 0, C::Power);
    for _ in 0..3 {
        keys.tap(&mut s.p, 200, C::Power);
    }
    assert!(s.p.rt.ui.locked, "three more lock it");
}

#[test]
fn a_player_that_cannot_sleep_stays_on_for_an_alarm_within_a_day() {
    let mut s = evening("alarm-sleepless");
    assert!(s.p.rt.alarm_keeps_on());
    s.p.rt.model.platform.battery.level = LowBattery::Low;
    assert!(!s.p.rt.alarm_keeps_on());
    s.p.rt.model.platform.battery.level = LowBattery::Normal;
    s.change(0, |a| (a.hour, a.days) = (21, 1 << 3));
    assert!(!s.p.rt.alarm_keeps_on(), "tomorrow at nine in the evening");
    s.p.rt.model.alarms.remove(0, EVENING);
    assert!(!s.p.rt.alarm_keeps_on());
}

#[test]
fn hours_without_sleep_do_not_switch_it_off_before_an_alarm() {
    use reborn_core::platform::{SleepPhase, SleepProblem};
    for alarm in [true, false] {
        let mut s = evening("alarm-sleepless-off");
        s.p.rt.headless = true;
        if !alarm {
            s.p.rt.model.alarms.remove(0, EVENING);
        }
        let sleep = &mut s.p.rt.model.platform.snapshot.sleep;
        sleep.phase = SleepPhase::SleepRefused;
        sleep.problem = Some(SleepProblem::RetriesExhausted);
        s.p.rt.power_off_without_sleep(1 << 20);
        assert_eq!(s.p.rt.sleepless_off_asked, !alarm);
    }
}

#[test]
fn select_snoozes_when_let_go_and_stops_when_held_never_both() {
    let mut s = evening("alarm-select");
    s.at(SEVEN);
    assert!(s.input(N::Press(C::Select)));
    assert!(s.rings(), "not yet known which");
    assert!(s.input(N::Release(C::Select)));
    assert_eq!(s.p.rt.model.alarms.snoozed_until(), Some(SEVEN + SNOOZE_S));
    s.at(SEVEN + SNOOZE_S);
    assert!(s.rings());
    s.input(N::Press(C::Select));
    assert!(s.input(N::LongPress(C::Select)) && !s.rings());
    assert!(s.input(N::Repeat(C::Select)) && s.input(N::Release(C::Select)));
    assert_eq!(
        s.p.rt.model.alarms.snoozed_until(),
        None,
        "the hold is no tap"
    );
    s.at(SEVEN + 2 * SNOOZE_S);
    assert!(!s.rings());
}

#[test]
fn a_press_from_before_the_alarm_and_the_wheel_answer_nothing() {
    let mut s = evening("alarm-before");
    s.p.rt.model.screen_off = false;
    s.input(N::Press(C::Select));
    s.at(SEVEN);
    assert!(!s.input(N::Release(C::Select)), "its own press takes it");
    assert!(s.input(N::WheelClockwise(3)));
    assert!(s.rings() && s.p.rt.model.alarms.snoozed_until().is_none());
}

#[test]
fn after_three_snoozes_only_stop_ends_it() {
    let mut s = evening("alarm-last");
    for n in 0..3 {
        s.at(SEVEN + n * SNOOZE_S);
        assert!(matches!(
            s.p.rt.ui.alert,
            Some(Alert::AlarmRings { last: false, .. })
        ));
        s.input(N::Press(C::Back));
    }
    s.at(SEVEN + 3 * SNOOZE_S);
    assert!(matches!(
        s.p.rt.ui.alert,
        Some(Alert::AlarmRings { last: true, .. })
    ));
    assert!(s.input(N::Press(C::Back)) && s.rings());
    s.input(N::Press(C::Select));
    s.input(N::LongPress(C::Select));
    assert!(!s.rings());
    assert_eq!(s.p.rt.model.alarms.snoozed_until(), None);
    assert!(!s.p.rt.model.alarms.no_more_snoozing(), "the next one may");
}

#[test]
fn a_missed_one_is_told_when_the_screen_is_lit() {
    let mut s = evening("alarm-told-lit");
    s.p.rt.model.alarms.unanswered(EVENING - 60);
    s.at(EVENING + 1);
    assert!(s.p.rt.ui.alert.is_none() && s.p.rt.model.screen_off);
    s.p.rt.model.screen_off = false;
    s.at(EVENING + 2);
    assert!(matches!(s.p.rt.ui.alert, Some(Alert::AlarmMissed { .. })));
}

/// Dark and quiet, it sleeps through nothing: not while the chip is asked, not shortly before.
#[test]
fn a_dark_player_wakes_for_it_and_does_not_sleep_shortly_before() {
    let mut s = evening("alarm-dark-timers");
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(600))
        .unwrap();
    s.p.rt.dark_since = Some(long_ago);
    s.p.rt.last_activity = long_ago;
    s.p.rt.wifi_state.enabled = false;
    let first = |s: &Set| {
        let left = |at: Instant| at.saturating_duration_since(Instant::now());
        s.p.rt.dark_timers().map(left).min().unwrap().as_secs()
    };
    assert!(first(&s) < 60, "the automatic sleep");
    s.at(SEVEN - 100);
    assert!((95..=100).contains(&first(&s)), "{}", first(&s));
}

#[test]
fn it_waits_for_the_chips_answer_before_it_is_quiet() {
    let mut s = evening("alarm-asking");
    s.p.rt.boot_fade = 0;
    assert!(s.p.rt.dark_and_quiet());
    let (answer, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    s.p.rt.listening.alarm.set_chip = Arc::new(move |_| {
        let _ = wait.lock().unwrap().recv();
        Ok(())
    });
    s.p.rt.model.alarms.put(Some(0), Alarm::new(6, 0), EVENING);
    s.p.rt.alarms_tick();
    assert!(!s.p.rt.dark_and_quiet());
    assert!(s.p.rt.sleep_objection().is_some());
    answer.send(()).unwrap();
    s.settle();
    assert!(s.p.rt.dark_and_quiet());
    s.p.rt.listening.alarm.set_chip = Arc::new(|_| Ok(()));
}

#[test]
fn unanswered_for_ten_minutes_it_is_missed_and_told_once() {
    let mut s = evening("alarm-unanswered");
    s.p.rt.headless = true;
    s.at(SEVEN);
    let ago = Instant::now()
        .checked_sub(Duration::from_secs(600))
        .unwrap();
    s.p.rt.listening.alarm.rings.as_mut().unwrap().began = ago;
    s.at(SEVEN + 600);
    assert!(!s.rings());
    assert_eq!(s.p.rt.model.alarms.missed(), Some(SEVEN));
    s.at(SEVEN + 601);
    let told = |s: &Set| matches!(s.p.rt.ui.alert, Some(Alert::AlarmMissed { .. }));
    assert!(told(&s));
    s.p.rt.ui.alert = None;
    s.at(SEVEN + 602);
    assert_eq!((told(&s), s.p.rt.model.alarms.missed()), (false, None));
}

#[test]
fn an_empty_battery_goes_first_and_the_next_start_tells_it() {
    let mut s = evening("alarm-empty");
    s.p.rt.model.platform.battery.level = LowBattery::Critical;
    s.at(SEVEN);
    assert!(!s.rings() && s.p.rt.model.screen_off);
    let events = s.p.rt.log.events(500, None, None, None);
    assert!(events.iter().all(|e| e.event != "alarm_rings"));
    s.p.rt.write_marks();
    let again = crate::alarms::load(&s.p.root);
    assert_eq!(again.missed(), Some(SEVEN));
    let mut s = evening("alarm-charging");
    s.p.rt.model.platform.battery.level = LowBattery::Critical;
    s.p.rt.model.platform.battery.charging = ChargingState::Charging;
    s.at(SEVEN);
    assert!(s.rings());
}

#[test]
fn an_empty_jack_gets_the_speaker_and_a_plug_never_does() {
    let mut s = evening("alarm-jack");
    s.p.rt.model.settings.speaker = false;
    s.p.rt.model.settings.volume = 0;
    s.p.rt.listening.headphones = Some(false);
    s.at(SEVEN);
    s.until_it_sounds();
    let ways = |s: &Set| -> Vec<bool> {
        s.heard
            .lock()
            .unwrap()
            .opened
            .iter()
            .map(|w| w.speaker)
            .collect()
    };
    assert_eq!(ways(&s), [true]);
    let (_, loud) = s.p.rt.alarm_shape(&s.p.rt.alarm_way(Instant::now()));
    assert_eq!(loud, 70);
    for (plugged, now) in [(true, vec![true, false]), (false, vec![true, false, true])] {
        s.p.rt.listening.headphones = Some(plugged);
        s.p.rt.listening.alarm.rings.as_mut().unwrap().opened = None;
        let (heard, n) = (s.heard.clone(), now.len());
        passes(&mut s.p, "the other", move |_| {
            let h = heard.lock().unwrap();
            h.opened.len() == n && h.closed == n - 1
        });
        assert_eq!(ways(&s), now);
        if plugged {
            let (shape, soft) = s.p.rt.alarm_shape(&s.p.rt.alarm_way(Instant::now()));
            assert_eq!((soft, shape.level), (40, 0.3));
            s.p.rt.model.settings.volume = 100;
            let limit = s.p.rt.model.settings.wired_volume_limit();
            let (_, most) = s.p.rt.alarm_shape(&s.p.rt.alarm_way(Instant::now()));
            assert_eq!(most, limit);
        }
    }
    // Not known yet: no speaker.
    s.p.rt.listening.headphones = None;
    assert!(!s.p.rt.alarm_way(Instant::now()).speaker);
}

#[test]
fn a_refused_output_is_tried_again() {
    let mut s = evening("alarm-refused");
    s.heard.lock().unwrap().refuse = true;
    s.at(SEVEN);
    s.p.rt.headless = true;
    let h = s.heard.clone();
    passes(&mut s.p, "refused", move |_| {
        !h.lock().unwrap().opened.is_empty()
    });
    s.p.run(Duration::from_millis(300));
    assert_eq!(s.heard.lock().unwrap().opened.len(), 1, "not in every pass");
    s.heard.lock().unwrap().refuse = false;
    s.p.rt.listening.alarm.rings.as_mut().unwrap().opened = None;
    s.until_it_sounds();
}

#[test]
fn the_motor_pulses_unless_it_is_off() {
    let mut s = evening("alarm-motor");
    s.at(SEVEN);
    let began = s.p.rt.listening.alarm.rings.as_ref().unwrap().began;
    let felt = |s: &mut Set| -> Vec<u64> {
        let times = (0..2000).step_by(20);
        let felt = times.filter(|ms| s.p.rt.alarm_felt(began + Duration::from_millis(*ms)));
        felt.collect()
    };
    assert_eq!(felt(&mut s), [0, 200, 400, 1000, 1200, 1400]);
    s.p.rt.listening.alarm.rings.as_mut().unwrap().began = began;
    s.p.rt.model.alarms.without_motor = true;
    assert_eq!(felt(&mut s), [0; 0]);
}

#[test]
fn the_timer_gives_way_and_a_headphone_button_snoozes() {
    let mut s = evening("alarm-timer");
    s.p.rt.headless = true;
    s.p.rt.ui.show_timer_over("5 min".into());
    s.at(SEVEN);
    assert!(s.rings());
    assert_eq!(s.p.rt.ui.notice, "The timer ended");
    assert!(s.p.rt.silence_timer());
    assert!(!s.rings() && s.p.rt.model.alarms.snoozed_until().is_some());
}

#[test]
fn nothing_rings_while_the_clock_is_not_set_or_a_sleep_is_prepared() {
    let mut s = evening("alarm-not-yet");
    s.p.rt.sleep_prepared = true;
    s.at(SEVEN);
    assert!(!s.rings());
    s.p.rt.sleep_prepared = false;
    s.at(SEVEN + 2);
    assert!(s.rings());
    let mut s = evening("alarm-no-clock");
    s.p.rt.model.alarms.clock_set = false;
    s.p.rt.ui.clock_fixed = Some(SEVEN);
    s.p.rt.alarms_tick();
    assert!(!s.rings());
    assert_eq!(why(&s.p), None);
}

#[test]
fn one_that_comes_while_the_last_still_closes_is_not_lost() {
    let mut s = evening("alarm-next");
    s.p.rt.headless = true;
    s.p.rt.model.alarms.put(None, Alarm::new(7, 1), EVENING);
    s.at(SEVEN);
    s.until_it_sounds();
    s.p.rt.stop_alarm();
    s.p.rt.alarms_at(SEVEN + 60, SEVEN + 60);
    assert!(!s.rings(), "its output is not closed yet");
    let closed = |p: &Player| p.rt.listening.alarm.rings.is_none();
    passes(&mut s.p, "closed", closed);
    s.at(SEVEN + 61);
    assert!(s.rings());
}

/// The test player's own song as the sound, in the library.
fn with_song(name: &str) -> (Set, PathBuf) {
    // Paused, so its output is still the test's own.
    let mut p = Player::new(name, &[2], 0, RepeatMode::Off, false);
    p.until(1, 100);
    p.rt.pause();
    p.rt.model.screen_off = true;
    let mut s = evening_of(p);
    s.p.rt.headless = true;
    let song = s.p.rt.model.queue[0].clone();
    s.p.rt.model.library.tracks = vec![song.clone()];
    let path = song.path.to_string_lossy().into_owned();
    let sound = Sound::Song {
        path,
        title: song.title.clone(),
    };
    let alarm = Alarm {
        sound,
        ..Alarm::new(7, 0)
    };
    s.p.rt.model.alarms.put(Some(0), alarm, EVENING);
    (s, song.path)
}
fn opened(s: &Set) -> usize {
    s.heard.lock().unwrap().opened.len()
}

#[test]
fn the_song_chosen_plays_softly_first_and_ends_with_the_answer() {
    let (mut s, _) = with_song("alarm-song");
    s.at(SEVEN);
    let plays = |p: &Player| p.rt.model.playback == PlaybackState::Playing;
    let loudest = std::cell::Cell::new(0);
    passes(&mut s.p, "song", |p| {
        if p.rt.listening.playback.has_pending_start() {
            loudest.set(loudest.get().max(p.rt.sink_volume()));
        }
        plays(p)
    });
    assert!(loudest.get() < 10, "it starts softly: {}", loudest.get());
    assert!(s.p.rt.sink_volume() < 10, "softly");
    s.p.run(Duration::from_millis(200));
    assert!(s.rings() && opened(&s) == 0, "no tone beside it");
    s.input(N::Press(C::Back));
    let closed = |p: &Player| p.rt.listening.alarm.rings.is_none();
    passes(&mut s.p, "closed", closed);
    assert_ne!(s.p.rt.model.playback, PlaybackState::Playing);
    assert_eq!(s.p.rt.sink_volume(), s.p.rt.model.settings.volume);
}

#[test]
fn after_the_last_song_the_tone_goes_on() {
    let (mut s, _) = with_song("alarm-song-ends");
    s.at(SEVEN);
    let plays = |p: &Player| p.rt.model.playback == PlaybackState::Playing;
    passes(&mut s.p, "song", plays);
    s.until_it_sounds();
    assert!(s.rings() && opened(&s) == 1);
    assert_eq!(s.p.rt.sink_volume(), s.p.rt.model.settings.volume);
}

#[test]
fn music_that_played_makes_way_and_stays_paused() {
    let mut p = Player::new("alarm-music", &[20], 0, RepeatMode::Off, false);
    p.until(1, 100);
    let mut s = evening_of(p);
    s.at(SEVEN);
    s.until_it_sounds();
    assert!(s.rings());
    assert_eq!(s.p.rt.model.playback, PlaybackState::Paused);
    s.input(N::Press(C::PlayPause));
    let closed = |p: &Player| p.rt.listening.alarm.rings.is_none();
    passes(&mut s.p, "closed", closed);
    s.p.run(Duration::from_millis(200));
    assert_eq!(s.p.rt.model.playback, PlaybackState::Paused);
}

/// The player itself plays the song, so it never goes where only the tone may.
#[test]
fn a_song_plays_only_where_the_player_plays() {
    let (mut s, _) = with_song("alarm-song-way");
    let mut way = s.p.rt.alarm_way(Instant::now());
    s.p.rt.start_song(0, &way);
    assert!(s.p.rt.listening.playback.has_pending_start());
    s.p.rt.pause();
    let (mut s, _) = with_song("alarm-song-speaker");
    way.speaker = !way.speaker;
    s.p.rt.start_song(0, &way);
    assert!(!s.p.rt.listening.playback.has_pending_start());
}

#[test]
fn a_song_that_is_gone_makes_way_for_the_next_of_the_playlist() {
    use reborn_core::playlist::{Playlist, PlaylistEntry};
    let (mut s, path) = with_song("alarm-song-next");
    let mut gone = s.p.rt.model.library.tracks[0].clone();
    gone.path = path.with_file_name("gone.flac");
    let list = path.with_file_name("Morning.m3u8");
    let entry = |path: &Path| PlaylistEntry {
        location: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let entries = vec![entry(&gone.path), entry(&path)];
    s.p.rt.model.library.tracks.insert(0, gone);
    s.p.rt.ui.playlists.set_lists(vec![Playlist {
        path: list.clone(),
        name: "Morning".into(),
        entries,
        ..Default::default()
    }]);
    let (path, name) = (list.to_string_lossy().into_owned(), "Morning".into());
    let alarm = Alarm {
        sound: Sound::Playlist { path, name },
        ..Alarm::new(7, 0)
    };
    s.p.rt.model.alarms.put(Some(0), alarm, EVENING);
    assert_eq!(s.p.rt.ui.alarm_songs(&s.p.rt.model, 0), [0, 1]);
    s.at(SEVEN);
    let plays = |p: &Player| p.rt.model.playback == PlaybackState::Playing;
    passes(&mut s.p, "the second", plays);
    assert!(s.rings() && opened(&s) == 0);
}

#[test]
fn a_song_that_cannot_play_is_the_tone_at_once() {
    type Act = fn(&mut Set, &Path);
    let cases: [(&str, Act); 4] = [
        ("gone", |_, path| fs::remove_file(path).unwrap()),
        ("card-out", |s, _| {
            s.p.rt.model.library.tracks[0].online = false;
        }),
        ("empty-list", |s, _| {
            let (path, name) = ("/none.m3u8".to_owned(), "None".to_owned());
            let alarm = Alarm {
                sound: Sound::Playlist { path, name },
                ..Alarm::new(7, 0)
            };
            s.p.rt.model.alarms.put(Some(0), alarm, EVENING);
        }),
        ("damaged", |_, path| fs::write(path, "no music").unwrap()),
    ];
    for (what, act) in cases {
        let (mut s, path) = with_song(&format!("alarm-{what}"));
        act(&mut s, &path);
        s.at(SEVEN);
        let begun = Instant::now();
        s.until_it_sounds();
        assert!(begun.elapsed() < Duration::from_secs(4), "{what}");
        assert!(s.rings());
        assert_ne!(s.p.rt.model.playback, PlaybackState::Playing, "{what}");
    }
}

/// An app is open: the alert comes first, then the app's sound is released, then it rings. Answered,
/// the app has not been told to go and nothing of Reborn's plays.
fn over_an_app(name: &str, sounding: bool, dark: bool) {
    let (mut p, guest) = super::guest_tests::with_guest(name);
    guest.see().sounding = sounding;
    p.rt.model.screen_off = dark;
    let mut s = evening_of(p);
    s.p.rt.model.screen_off = dark;
    s.at(SEVEN);
    assert!(s.rings() && !s.p.rt.model.screen_off);
    assert_eq!(guest.see().released, 0, "the alert comes first");
    s.until_it_sounds();
    assert!(guest.see().released == 1 && !guest.see().sounding);
    assert!(s.input(N::Press(C::PlayPause)) && !s.rings());
    let closed = |p: &Player| p.rt.listening.alarm.rings.is_none();
    passes(&mut s.p, "closed", closed);
    assert!(s.p.rt.listening.sound.taken(), "the app is still there");
    assert!(guest.see().quiet.is_empty() && guest.see().admitted.len() == 1);
    assert_ne!(s.p.rt.model.playback, PlaybackState::Playing);
    let events = s.p.rt.log.events(500, None, None, None);
    let ours = events.iter().filter(|e| e.event.starts_with("alarm_"));
    let ours: Vec<_> = ours.map(|e| e.event.as_str()).collect();
    assert_eq!(ours, ["alarm_rings", "alarm_answered"]);
}

#[test]
fn it_rings_over_an_open_app() {
    over_an_app("alarm-app", false, false);
}

#[test]
fn it_rings_over_an_app_that_makes_sound() {
    over_an_app("alarm-app-sound", true, false);
}

#[test]
fn it_rings_over_an_app_in_the_dark() {
    over_an_app("alarm-app-dark", true, true);
}

/// The player cannot play the song there: the tone, and no word about music under the alarm.
#[test]
fn a_song_over_an_app_that_makes_sound_is_the_tone_without_a_message() {
    let (mut s, _) = with_song("alarm-song-app");
    let guest = super::guest_tests::Stand::default();
    let entered = s.p.rt.listening.sound.enter(Box::new(guest.clone()));
    entered.unwrap();
    s.p.pass();
    assert_eq!(guest.see().admitted, [Ok(())]);
    guest.see().sounding = true;
    s.p.rt.ui.notice.clear();
    s.at(SEVEN);
    s.until_it_sounds();
    assert!(s.rings() && guest.see().released == 1);
    assert_eq!(s.p.rt.ui.notice, "");
}

#[test]
fn an_app_that_opens_while_it_rings_gets_the_output_after_it() {
    let mut s = evening("alarm-late-app");
    s.at(SEVEN);
    s.until_it_sounds();
    let guest = super::guest_tests::Stand::default();
    let entered = s.p.rt.listening.sound.enter(Box::new(guest.clone()));
    entered.unwrap();
    s.p.run(Duration::from_millis(60));
    assert!(guest.see().admitted.is_empty(), "the alarm has it");
    s.input(N::Press(C::Back));
    let seen = guest.clone();
    passes(&mut s.p, "let in", move |_| seen.see().admitted == [Ok(())]);
}

/// A zone further east: seven o'clock is over there, and was never due here.
#[test]
fn a_new_zone_rings_nothing_that_lies_between() {
    let mut s = evening("alarm-zone");
    s.at(SEVEN - 600);
    s.p.rt.model.settings.time_zone = "Europe/Paris".into();
    s.at(SEVEN - 599);
    assert!(!s.rings() && s.p.rt.model.alarms.missed().is_none());
    assert!(s.p.rt.model.alarms.list()[0].on, "it waits for tomorrow");
}

#[test]
fn a_chip_that_cannot_be_cleared_is_no_reason_to_stay_awake_or_try_again() {
    let mut s = evening("alarm-no-clear");
    s.refused.store(true, Ordering::SeqCst);
    s.p.rt.model.alarms.remove(0, EVENING);
    s.at(EVENING + 1);
    assert_eq!(s.p.rt.listening.alarm.failed, None);
    assert!(!s.p.rt.ui.clocks.unsure);
    assert_eq!(why(&s.p), None);
}

#[test]
fn a_battery_that_empties_while_it_rings_ends_it() {
    let mut s = evening("alarm-empties");
    s.p.rt.headless = true;
    s.at(SEVEN);
    s.until_it_sounds();
    s.p.rt.model.platform.battery.level = LowBattery::Critical;
    s.at(SEVEN + 5);
    assert!(!s.rings());
    assert_eq!(s.p.rt.model.alarms.missed(), Some(SEVEN));
}

#[test]
fn the_screen_stays_lit_while_it_rings() {
    let mut s = evening("alarm-lit");
    s.at(SEVEN);
    s.until_it_sounds();
    let long_ago = Instant::now().checked_sub(Duration::from_secs(120));
    s.p.rt.last_activity = long_ago.unwrap();
    s.at(SEVEN + 30);
    assert!(s.p.rt.last_activity.elapsed() < Duration::from_secs(5));
}

/// Half a minute on the headphones, then where somebody may hear it.
#[test]
fn bluetooth_has_thirty_seconds() {
    let mut s = evening("alarm-bluetooth");
    let (address, path) = ("AA:BB:CC:DD:EE:FF", "/org/bluez/hci0/dev_AA");
    let status = &mut s.p.rt.bt_state;
    (status.powered, status.bluealsa) = (true, true);
    status.devices.push(bluetooth::Device {
        address: address.into(),
        path: path.into(),
        connected: true,
        audio: true,
        ..Default::default()
    });
    status.pcms.push(reborn_core::BluetoothPcm {
        device: path.into(),
        transport: "A2DP-source".into(),
        mode: "sink".into(),
        ..Default::default()
    });
    s.p.rt.model.output = AudioOutput::Bluetooth(address.into());
    s.p.rt.listening.headphones = Some(false);
    let half = Instant::now().checked_sub(Duration::from_secs(30)).unwrap();
    let first = s.p.rt.alarm_way(Instant::now());
    assert!(first.pcm.is_some() && !first.speaker);
    let then = s.p.rt.alarm_way(half);
    assert!(then.pcm.is_none() && then.speaker && then.output == AudioOutput::Wired);
    s.p.rt.listening.headphones = Some(true);
    assert!(!s.p.rt.alarm_way(half).speaker, "a plug: never the speaker");
}

#[test]
fn a_weekday_alarm_stays_on() {
    let mut s = evening("alarm-weekday");
    s.change(0, |a| a.days = WEEKDAYS);
    s.at(EVENING + 1);
    s.at(SEVEN);
    assert!(s.rings() && s.p.rt.model.alarms.list()[0].on);
}
