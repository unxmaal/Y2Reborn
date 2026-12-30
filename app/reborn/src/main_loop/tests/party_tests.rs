//! A stand-in party in the whole player: needs, sleep, power-off and stop.
use super::*;
use reborn_platform::party::{Answer, For, Need, Party};
use reborn_platform::power::AwakeReason;

/// What a stand-in does and what was asked of it; `order` is shared by all of one test.
struct Seen {
    sounding: bool,
    need: Option<Need>,
    answer: Answer,
    began: Vec<(For, Duration)>,
    resumed: usize,
}
#[derive(Clone)]
struct Guest {
    name: &'static str,
    seen: Arc<Mutex<Seen>>,
    order: Arc<Mutex<Vec<String>>>,
}
impl Party for Guest {
    fn need(&self, _: Instant) -> Option<Need> {
        self.seen.lock().unwrap().need
    }
    fn audible(&self, _: Instant) -> bool {
        self.seen.lock().unwrap().sounding
    }
    fn begin(&mut self, what: For, deadline: Instant) {
        let mut seen = self.seen.lock().unwrap();
        seen.sounding = false;
        seen.began
            .push((what, deadline.saturating_duration_since(Instant::now())));
        self.order
            .lock()
            .unwrap()
            .push(format!("begin {}", self.name));
    }
    fn poll(&mut self) -> Answer {
        self.order
            .lock()
            .unwrap()
            .push(format!("poll {}", self.name));
        self.seen.lock().unwrap().answer.clone()
    }
    fn resume(&mut self) {
        self.seen.lock().unwrap().resumed += 1;
    }
}

/// A dark, silent player with one guest per answer.
fn dark_player(name: &str, answers: &[Answer]) -> (Player, Vec<Guest>) {
    let mut p = quiet_player(name);
    p.rt.play_control(PlaybackAction::Stop).unwrap();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    p.rt.model.screen_off = true;
    let order = Arc::new(Mutex::new(vec![]));
    let guests: Vec<Guest> = ["a", "b", "c"]
        .into_iter()
        .zip(answers)
        .map(|(name, answer)| Guest {
            name,
            seen: Arc::new(Mutex::new(Seen {
                sounding: false,
                need: None,
                answer: answer.clone(),
                began: vec![],
                resumed: 0,
            })),
            order: order.clone(),
        })
        .collect();
    for guest in &guests {
        p.rt.parties.add(Box::new(guest.clone()));
    }
    (p, guests)
}
fn need(why: AwakeReason, until: Option<Instant>) -> Option<Need> {
    Some(Need {
        until,
        ..Need::open(why)
    })
}
const MARGIN: Duration = Duration::from_millis(900);

#[test]
fn a_refused_sleep_leaves_a_sounding_party_playing() {
    let (mut p, guests) = dark_player("party-sound", &[Answer::Ready, Answer::Ready]);
    guests[1].seen.lock().unwrap().sounding = true;
    assert_eq!(p.rt.prepare_sleep(), Err("playback_active".into()));
    guests[1].seen.lock().unwrap().sounding = false;
    guests[0].seen.lock().unwrap().need = need(AwakeReason::Busy, None);
    assert_eq!(p.rt.prepare_sleep(), Err("sleep_preparation_busy".into()));
    // The player's own work objects before any guest is told.
    guests[0].seen.lock().unwrap().need = None;
    p.rt.model.library.scanning = true;
    assert_eq!(p.rt.prepare_sleep(), Err("sleep_preparation_busy".into()));
    guests[1].seen.lock().unwrap().sounding = true;
    assert_eq!(p.rt.prepare_sleep(), Err("playback_active".into()));
    for guest in &guests {
        assert!(guest.seen.lock().unwrap().began.is_empty(), "never told");
    }
    assert!(guests[1].seen.lock().unwrap().sounding);
    assert!(!p.rt.sleep_prepared);
}

#[test]
fn a_sleep_reaches_all_before_the_first_poll_and_a_wake_starts_no_sound() {
    let (mut p, guests) = dark_player("party-sleep", &[Answer::Ready, Answer::Ready]);
    p.rt.prepare_sleep().unwrap();
    let order = guests[0].order.lock().unwrap().clone();
    assert_eq!(order, ["begin a", "begin b", "poll a", "poll b"]);
    let written = p.written();
    p.rt.restore_sleep(true).unwrap();
    p.run(Duration::from_millis(200));
    for guest in &guests {
        let seen = guest.seen.lock().unwrap();
        assert_eq!((seen.resumed, seen.sounding), (1, false));
        assert_eq!(seen.began[0].0, For::Sleep);
    }
    assert_eq!(p.written(), written, "no music either");
    assert_eq!(p.rt.model.playback, PlaybackState::Stopped);
}

#[test]
fn one_slow_party_does_not_lengthen_the_sleep_deadline_for_the_others() {
    let slow = [Answer::Pending, Answer::Pending, Answer::Ready];
    let (mut p, guests) = dark_player("party-slow", &slow);
    let started = Instant::now();
    assert_eq!(p.rt.prepare_sleep(), Err("sleep_preparation_busy".into()));
    let took = started.elapsed();
    assert!(took >= For::Sleep.limit() && took < For::Sleep.limit() + MARGIN);
    for guest in &guests {
        let seen = guest.seen.lock().unwrap();
        assert!(seen.began[0].1 > For::Sleep.limit() - MARGIN);
        assert_eq!(seen.resumed, 1, "told that the sleep is off");
    }
    let order = guests[0].order.lock().unwrap();
    assert_eq!(order.iter().filter(|o| *o == "poll c").count(), 1);
    assert!(order.len() < 450, "polled {} times", order.len());
    assert!(!p.rt.sleep_prepared);
}

#[test]
fn a_party_that_refuses_ends_the_sleep_at_once() {
    let no = Answer::Refused("saving".into());
    let (mut p, guests) = dark_player("party-no", &[Answer::Pending, no]);
    let started = Instant::now();
    assert_eq!(p.rt.prepare_sleep(), Err("sleep_preparation_busy".into()));
    assert!(started.elapsed() < For::Sleep.limit() / 2);
    assert_eq!(guests[0].seen.lock().unwrap().resumed, 1);
}

#[test]
fn a_stop_ends_in_half_a_second_with_a_party_that_never_answers() {
    assert_eq!(For::Stop.limit(), Duration::from_millis(500));
    let no = Answer::Refused("busy".into());
    let (mut p, guests) = dark_player("party-stop", &[no, Answer::Pending, Answer::Ready]);
    let log = p.main.log.clone();
    let started = Instant::now();
    assert!(shut_down(&mut p.rt, &log, None).is_none());
    let took = started.elapsed();
    assert!(took >= For::Stop.limit() && took < For::Stop.limit() + MARGIN);
    let order = guests[0].order.lock().unwrap();
    assert_eq!(order[..3], ["begin a", "begin b", "begin c"]);
    assert_eq!(order.iter().filter(|o| *o == "poll a").count(), 1);
    assert_eq!(guests[1].seen.lock().unwrap().began[0].0, For::Stop);
}

#[test]
fn a_power_off_waits_two_seconds_and_no_refusal_stops_it() {
    let intent = reborn_core::platform::ShutdownIntent {
        id: "off".into(),
        restart: false,
        low_battery: false,
    };
    assert_eq!(ending(Some(&intent)), For::PowerOff);
    assert_eq!(ending(None), For::Stop);
    let no = Answer::Refused("busy".into());
    let (mut p, _) = dark_player("party-off", &[no, Answer::Pending]);
    let started = Instant::now();
    let deadline = p.rt.parties.begin(For::PowerOff);
    assert_eq!(p.rt.parties.settle(For::PowerOff, deadline), Ok(()));
    let took = started.elapsed();
    assert!(took >= For::PowerOff.limit() && took < For::PowerOff.limit() + MARGIN);
}

#[test]
fn a_need_keeps_the_player_awake_until_it_ends() {
    let (mut p, guests) = dark_player("party-need", &[Answer::Ready]);
    let now = Instant::now();
    let later = now + Duration::from_secs(600);
    let why = |p: &Player, at| p.rt.awake_need(at).map(|need| need.why);
    let set = |need| guests[0].seen.lock().unwrap().need = need;
    p.rt.headless = false;
    p.rt.dark_since = now.checked_sub(Duration::from_secs(70));
    p.rt.last_activity = now - Duration::from_secs(70);
    let due = p.rt.dark_timers().min().unwrap();
    assert!(due <= now, "nothing else holds the sleep");
    assert_eq!(why(&p, now), None);

    set(need(AwakeReason::Busy, Some(later)));
    assert_eq!(why(&p, now), Some(AwakeReason::Busy));
    assert_eq!(why(&p, later), None, "over at its end");
    assert_eq!(
        p.rt.dark_timers().min(),
        Some(later),
        "the loop waits for it"
    );
    assert!(p.rt.dark_and_quiet(), "a silent need may wait long");
    let _ = p.rt.unused.seconds(false, now - Duration::from_secs(60));
    p.rt.automatic_sleep_tick();
    assert_eq!(p.rt.unused.seconds(false, now), 0, "a need is use");
    assert!(p.rt.sleep_requested_at.is_none(), "no sleep asked for");
    assert!(p.rt.sleep_attempt.is_some(), "work: a minute more after it");

    p.rt.sleep_attempt = None;
    set(need(AwakeReason::HeadsetPause, None));
    assert_eq!(p.rt.dark_timers().min(), None, "an open need has no timer");
    p.rt.model.library.scanning = true;
    assert_eq!(why(&p, now), Some(AwakeReason::Busy), "the first in order");
    assert!(!p.rt.dark_and_quiet());
    p.rt.model.library.scanning = false;

    set(None);
    guests[0].seen.lock().unwrap().sounding = true;
    assert_eq!(why(&p, now), Some(AwakeReason::Playing));
    assert!(p.rt.audible() && !p.rt.dark_and_quiet());
    p.rt.headless = true;
}

#[test]
fn a_need_for_wifi_holds_its_idle_power_down() {
    let (mut p, guests) = dark_player("party-wifi", &[Answer::Ready]);
    let now = Instant::now();
    p.rt.dark_since = now.checked_sub(Duration::from_secs(3));
    p.rt.wifi_state.enabled = true;
    p.rt.model.platform.battery.charging = reborn_core::platform::ChargingState::OnBattery;
    assert_eq!(p.rt.dark_timers().count(), 2, "sleep and Wi-Fi");
    let wants = |keep_wifi| Need {
        keep_wifi,
        ..Need::open(AwakeReason::Busy)
    };
    guests[0].seen.lock().unwrap().need = Some(wants(false));
    assert_eq!(p.rt.dark_timers().count(), 1, "only the sleep waits");
    assert!(!p.rt.wifi_wanted(now));
    guests[0].seen.lock().unwrap().need = Some(wants(true));
    assert_eq!(p.rt.dark_timers().count(), 0);
    assert!(p.rt.wifi_wanted(now));
}

#[test]
fn the_players_own_reasons_keep_their_order_and_ends() {
    let (mut p, _) = dark_player("party-own", &[]);
    let now = Instant::now();
    let hold = Duration::from_secs(reborn_core::platform::HEADSET_PAUSE_AWAKE_SECS);
    let why = |p: &Player, at| p.rt.awake_need(at).map(|need| need.why);
    assert_eq!(why(&p, now), None);
    p.rt.sleep_refused_for_charger = true;
    p.rt.model.platform.battery.cable = true;
    assert_eq!(why(&p, now), Some(AwakeReason::ChargerHold));
    p.rt.listening.headset_paused = Some(now);
    let last = now + hold - Duration::from_millis(1);
    assert_eq!(why(&p, last), Some(AwakeReason::HeadsetPause));
    assert_eq!(why(&p, now + hold), Some(AwakeReason::ChargerHold));
    assert_eq!(p.rt.sleep_objection(), None, "Power still sleeps at once");
    p.rt.model.platform.busy = Some(reborn_core::PlatformTask::Refresh);
    assert_eq!(why(&p, now), Some(AwakeReason::Busy));
    assert_eq!(p.rt.sleep_objection(), None, "the sleep's own task");
    p.rt.model.playback = PlaybackState::Buffering;
    assert_eq!(why(&p, now), Some(AwakeReason::Playing));
    assert_eq!(p.rt.sleep_objection(), Some("playback_active"));
    p.rt.model.screen_off = false;
    assert_eq!(why(&p, now), Some(AwakeReason::ScreenOn));
}

#[test]
fn power_over_a_sounding_party_leaves_the_screen_and_the_sound() {
    let (mut p, guests) = dark_player("party-power", &[Answer::Ready]);
    p.rt.model.screen_off = false;
    guests[0].seen.lock().unwrap().sounding = true;
    let request = Effect::Platform(reborn_core::PlatformTask::SleepRequest);
    assert_eq!(p.rt.effect(request), Ok(()));
    assert!(!p.rt.model.screen_off && guests[0].seen.lock().unwrap().sounding);
    assert_eq!(
        p.rt.model.platform.snapshot.sleep.problem,
        Some(reborn_core::platform::SleepProblem::PlaybackActive)
    );
}

#[test]
fn only_a_playing_station_wants_wifi() {
    let (mut p, _) = dark_player("party-station", &[]);
    let now = Instant::now();
    p.rt.model.playback = PlaybackState::Playing;
    assert!(!p.rt.wifi_wanted(now), "a song");
    let place = p.rt.model.queue_position;
    p.rt.model.queue[place].source_id = reborn_core::RADIO_SOURCE.into();
    assert!(p.rt.model.current().unwrap().is_radio());
    assert!(p.rt.wifi_wanted(now));
    p.rt.model.playback = PlaybackState::Paused;
    assert!(!p.rt.wifi_wanted(now));
}

/// Unused seconds a minute after three dark hours in which a guest was in `state`.
/// The runtime itself keeps a sleep state that can never ask for a power-off.
fn unused_after_hours(name: &str, state: impl Fn(&mut Seen)) -> u64 {
    let (mut p, guests) = dark_player(name, &[Answer::Ready]);
    let now = Instant::now();
    let ago = |seconds| now.checked_sub(Duration::from_secs(seconds)).unwrap();
    assert_eq!(p.rt.unused.seconds(false, ago(3 * 3600)), 0);
    p.rt.headless = false;
    p.rt.last_activity = ago(3 * 3600);
    state(&mut guests[0].seen.lock().unwrap());
    p.rt.automatic_sleep_tick();
    let mut seen = guests[0].seen.lock().unwrap();
    (seen.need, seen.sounding) = (None, false);
    drop(seen);
    p.rt.automatic_sleep_tick();
    assert!(!p.rt.sleepless_off_asked);
    p.rt.headless = true;
    let minute = Instant::now() + Duration::from_secs(60);
    p.rt.unused.seconds(false, minute)
}
/// What a player that cannot sleep any more would do after `unused` seconds.
fn would_power_off(unused: u64) -> bool {
    use reborn_core::platform::*;
    let sleep = SleepState {
        phase: SleepPhase::SleepRefused,
        problem: Some(SleepProblem::RetriesExhausted),
        ..Default::default()
    };
    let battery = BatteryState {
        charging: ChargingState::OnBattery,
        ..Default::default()
    };
    no_sleep_power_off_due(&sleep, unused, &battery)
}

#[test]
fn hours_of_a_partys_need_are_use() {
    let unused = unused_after_hours("party-hours", |seen| {
        seen.need = need(AwakeReason::HeadsetPause, None);
    });
    assert!((59..=61).contains(&unused), "{unused} s unused");
    assert!(!would_power_off(unused) && would_power_off(3 * 3600));
}

#[test]
fn hours_of_a_partys_sound_are_use() {
    let unused = unused_after_hours("party-heard", |seen| seen.sounding = true);
    assert!((59..=61).contains(&unused), "{unused} s unused");
    assert!(!would_power_off(unused));
}

#[test]
fn a_partys_need_for_wifi_stops_the_idle_tick_and_brings_the_radio_back() {
    let (mut p, guests) = dark_player("party-radio", &[Answer::Ready]);
    let now = Instant::now();
    let long = Duration::from_secs(reborn_core::platform::WIFI_IDLE_OFF_SECS);
    p.rt.headless = false;
    p.rt.dark_since = now.checked_sub(long);
    p.rt.wifi_state.enabled = true;
    p.rt.model.platform.battery.charging = reborn_core::platform::ChargingState::OnBattery;
    let wants = |keep_wifi| {
        guests[0].seen.lock().unwrap().need = Some(Need {
            keep_wifi,
            ..Need::open(AwakeReason::Busy)
        })
    };
    wants(false);
    assert_eq!(p.rt.wifi_idle_switch(now), Some(false), "off");
    wants(true);
    assert_eq!(p.rt.wifi_idle_switch(now), None, "kept");
    p.rt.wifi_idle_off = true;
    assert_eq!(p.rt.wifi_idle_switch(now), Some(true), "on again");
    wants(false);
    assert_eq!(p.rt.wifi_idle_switch(now), None, "stays off");
    p.rt.headless = true;
}

/// y2r-r5b: a look at the screen brings Wi-Fi back; unused, it does not stay as long again.
#[test]
fn after_a_glance_an_unused_wifi_goes_off_sooner_and_a_used_one_does_not() {
    let (mut p, guests) = dark_player("party-glance", &[Answer::Ready]);
    let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
    p.rt.headless = false;
    p.rt.wifi_state.enabled = true;
    p.rt.model.platform.battery.charging = reborn_core::platform::ChargingState::OnBattery;
    let glance = |p: &mut Player, lit: u64, screen: Screen| {
        (p.rt.wifi_glance, p.rt.wifi_idle_off) = (true, false);
        (p.rt.dark_since, p.rt.woke_at) = (None, ago(lit));
        p.rt.model.screen = screen;
        p.rt.wifi_idle_tick();
        p.rt.dark_since = ago(61);
        p.rt.wifi_idle_switch(Instant::now())
    };
    assert_eq!(glance(&mut p, 5, Screen::NowPlaying), Some(false), "off");
    assert!(p.rt.dark_timers().any(|at| at <= Instant::now()), "awaited");
    assert_eq!(glance(&mut p, 5, Screen::Wifi), None, "its page was open");
    assert_eq!(glance(&mut p, 90, Screen::NowPlaying), None, "a long look");
    guests[0].seen.lock().unwrap().need = Some(Need {
        keep_wifi: true,
        ..Need::open(AwakeReason::Busy)
    });
    glance(&mut p, 5, Screen::NowPlaying);
    guests[0].seen.lock().unwrap().need = None;
    assert_eq!(p.rt.wifi_idle_switch(Instant::now()), None, "used");
    p.rt.dark_since = ago(reborn_core::platform::WIFI_IDLE_OFF_SECS);
    assert_eq!(p.rt.wifi_idle_switch(Instant::now()), Some(false));
    p.rt.headless = true;
    // The wake itself says whether it brought Wi-Fi back.
    for off in [false, true] {
        (p.rt.wifi_glance, p.rt.wifi_idle_off) = (false, off);
        p.rt.model.screen_off = true;
        p.rt.effect(Effect::ScreenWake).unwrap();
        assert_eq!(p.rt.wifi_glance, off);
        assert!(!p.rt.wifi_idle_off);
    }
}

/// How long the loop waits in the dark once its lists are made.
fn dark_wait(p: &mut Player) -> Duration {
    for _ in 0..500 {
        let started = Instant::now();
        p.main.wait(&mut p.rt);
        let took = started.elapsed();
        if took >= DARK_PLAYBACK_INTERVAL {
            return took;
        }
    }
    panic!("the lists were never done");
}

#[test]
fn the_dark_loop_looks_twice_a_second_while_a_party_sounds() {
    let (mut p, guests) = dark_player("party-interval", &[Answer::Ready]);
    let silent = Duration::from_secs(1);
    assert!(dark_wait(&mut p) >= silent);
    guests[0].seen.lock().unwrap().sounding = true;
    let took = dark_wait(&mut p);
    assert!(took < silent, "waited {took:?}");
}

#[test]
fn a_sounding_party_refuses_the_audio_test() {
    let (mut p, guests) = dark_player("party-audio", &[Answer::Ready]);
    let socket = p.root.join("run/s.sock");
    // The Bluetooth test without Bluetooth headphones never opens an output.
    let mut ask = || {
        let socket = socket.clone();
        let request = reborn_control::Request {
            version: 1,
            id: 1,
            command: Command::Test {
                name: reborn_control::Test::AudioBluetooth,
                seconds: None,
                saved: None,
            },
        };
        let client = thread::spawn(move || reborn_control::call(&socket, &request));
        while !client.is_finished() {
            p.main.control_requests(&mut p.rt);
            thread::sleep(Duration::from_millis(10));
        }
        client.join().unwrap().unwrap().error.unwrap()
    };
    assert!(ask().contains("select a connected Bluetooth"));
    guests[0].seen.lock().unwrap().sounding = true;
    assert!(ask().contains("pause playback"));
}

#[test]
fn only_a_partys_work_or_sound_refuses_an_asked_sleep() {
    let (mut p, guests) = dark_player("party-asked", &[Answer::Ready]);
    let now = Instant::now();
    let set = |why| guests[0].seen.lock().unwrap().need = need(why, None);
    for (why, objection) in [
        (AwakeReason::Playing, "playback_active"),
        (AwakeReason::Busy, "sleep_preparation_busy"),
    ] {
        set(why);
        assert_eq!(p.rt.sleep_objection(), Some(objection));
        assert_eq!(p.rt.prepare_sleep(), Err(objection.into()));
    }
    for why in [
        AwakeReason::ScreenOn,
        AwakeReason::ChargerHold,
        AwakeReason::RecentActivity,
        AwakeReason::RetryWait,
        AwakeReason::Requested,
        AwakeReason::HeadsetPause,
    ] {
        set(why);
        assert_eq!(p.rt.sleep_objection(), None, "{why:?}");
    }
    let ago = now.checked_sub(Duration::from_secs(70));
    (p.rt.dark_since, p.rt.last_activity) = (ago, ago.unwrap());
    p.rt.headless = false;
    p.rt.automatic_sleep_tick();
    p.rt.headless = true;
    assert!(p.rt.sleep_requested_at.is_none(), "the automatic one waits");
    assert!(p.rt.prepare_sleep().is_ok());
}

#[test]
fn an_open_need_that_ends_unheard_lets_the_dark_loop_ask_for_sleep() {
    let (mut p, guests) = dark_player("party-unheard", &[Answer::Ready]);
    while p.rt.ui.prewarm(&p.rt.model, &p.rt.model.library.tracks) {}
    p.rt.checkpoint();
    let ago = Instant::now().checked_sub(Duration::from_secs(70));
    (p.rt.dark_since, p.rt.last_activity) = (ago, ago.unwrap());
    p.rt.headless = false;
    p.main.inputs = Some(input::InputManager::open());
    p.main.server.drain_wake();
    guests[0].seen.lock().unwrap().need = need(AwakeReason::HeadsetPause, None);
    p.rt.automatic_sleep_tick();
    assert!(p.rt.sleep_requested_at.is_none());
    let seen = guests[0].seen.clone();
    let ends = Duration::from_secs(1);
    let ending = thread::spawn(move || {
        thread::sleep(ends);
        seen.lock().unwrap().need = None;
    });
    let started = Instant::now();
    p.main.wait(&mut p.rt);
    let took = started.elapsed();
    ending.join().unwrap();
    assert!(p.main.dark_quiet.load(std::sync::atomic::Ordering::Relaxed));
    assert!(took > ends && took < dark::PASS + MARGIN, "{took:?}");
    p.main.periodic(&mut p.rt);
    p.rt.headless = true;
    assert!(p.rt.sleep_requested_at.is_some(), "asked in that pass");
}

#[test]
fn power_over_a_party_that_still_buffers_leaves_the_screen() {
    let (mut p, guests) = dark_player("party-buffers", &[Answer::Ready]);
    p.rt.model.screen_off = false;
    guests[0].seen.lock().unwrap().need = need(AwakeReason::Playing, None);
    let asked = p.rt.on_platform(reborn_core::PlatformTask::SleepRequest);
    assert!(asked.is_ok() && !p.rt.model.screen_off);
}

/// y2r-r5b: a short visit to a page that is there for the network is no glance.
#[test]
fn a_short_visit_to_a_store_or_to_sync_music_keeps_wifi_as_long_as_before() {
    let (mut p, _) = dark_player("party-glance-pages", &[Answer::Ready]);
    let mut visit = |screen, filter: &str| {
        p.rt.wifi_glance = true;
        p.rt.dark_since = None;
        p.rt.woke_at = Instant::now().checked_sub(Duration::from_secs(5));
        p.rt.model.screen = screen;
        p.rt.model.navigation.filter = filter.into();
        p.rt.wifi_idle_tick();
        p.rt.wifi_glance
    };
    let mut glances = vec![];
    for (screen, filter) in [
        (Screen::Theme, "skins:store"),
        (Screen::SettingsSystem, "apps:store"),
        (Screen::SettingsLibrary, reborn_ui::SYNC),
    ] {
        if visit(screen, filter) {
            glances.push(filter);
        }
        assert!(visit(screen, ""), "the page before {filter} asks nothing");
    }
    assert!(glances.is_empty(), "{glances:?}");
}

/// y2r-r5b: a session over Tailscale keeps the usual wait after a glance; it is looked for once.
#[test]
fn a_player_reached_from_afar_keeps_wifi_after_a_glance_as_long_as_before() {
    thread_local!(static LOOKED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
    let (mut p, _) = dark_player("party-glance-afar", &[Answer::Ready]);
    let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
    p.rt.reached_from_afar = || {
        LOOKED.set(LOOKED.get() + 1);
        true
    };
    p.rt.headless = false;
    p.rt.wifi_state.enabled = true;
    p.rt.model.platform.battery.charging = reborn_core::platform::ChargingState::OnBattery;
    p.rt.wifi_glance = true;
    p.rt.dark_since = ago(30);
    p.rt.wifi_idle_tick();
    assert_eq!(LOOKED.get(), 0, "not before the wait is over");
    p.rt.dark_since = ago(61);
    for _ in 0..3 {
        p.rt.wifi_idle_tick();
    }
    assert!(!p.rt.wifi_glance && !p.rt.wifi_idle_off && !p.rt.wifi_idle_failed);
    assert_eq!(LOOKED.get(), 1);
    p.rt.dark_since = ago(reborn_core::platform::WIFI_IDLE_OFF_SECS);
    assert_eq!(p.rt.wifi_idle_switch(Instant::now()), Some(false));
    p.rt.headless = true;
}

#[test]
fn at_power_off_queue_and_place_are_on_disk_before_the_answer() {
    let intent = reborn_core::platform::ShutdownIntent {
        id: "off".into(),
        restart: false,
        low_battery: false,
    };
    for queue_changed in [false, true] {
        let mut p = Player::new("power-place", &[2, 2, 2], 0, RepeatMode::Off, false);
        let session = p.root.join("state/session.json");
        p.rt.pause();
        p.rt.checkpoint();
        let written = fs::metadata(&session).unwrap().modified().unwrap();
        let first = p.rt.model.queue[0].clone();
        p.rt.model.note_played(&first);
        (p.rt.model.queue_position, p.rt.model.position_ms) = (1, 1_234);
        if queue_changed {
            p.rt.model.queue_last(vec![first]).unwrap();
        }
        let log = p.main.log.clone();
        assert!(shut_down(&mut p.rt, &log, Some(&intent)).is_none());
        assert!(!p.rt.dirty.persistence, "the answer says Ready");
        let now = fs::metadata(&session).unwrap().modified().unwrap();
        assert_eq!(
            now == written,
            !queue_changed,
            "the whole session only for the queue"
        );
        let back = AppModel::restore(&session).unwrap();
        assert_eq!((back.queue_position, back.position_ms), (1, 1_234));
        assert_eq!(back.queue_entry_ids, p.rt.model.queue_entry_ids);
        assert_eq!(back.history, p.rt.model.history);
    }
}

/// y2r-zr01: whatever moves in the model while the next song starts, only the place is written.
#[test]
fn next_while_playing_never_writes_the_whole_session() {
    use std::os::unix::fs::MetadataExt;
    let mut p = Player::new("next-place", &[4, 4, 4, 4], 0, RepeatMode::Off, false);
    let session = p.root.join("state/session.json");
    let first = p.playing();
    // The first change also notes the output's equalizer, once.
    p.rt.remote_button(avrcp::RemoteAction::Next).unwrap();
    p.until(first + 1, 100);
    p.rt.checkpoint();
    let (text, written) = (
        fs::read(&session).unwrap(),
        fs::metadata(&session).unwrap().ino(),
    );
    let mut seen = vec![];
    for song in 2..=3 {
        p.rt.remote_button(avrcp::RemoteAction::Next).unwrap();
        while p.rt.model.position_ms < 200 || p.playing() == first + song - 1 {
            p.pass();
            p.rt.checkpoint();
            seen.push(p.rt.model.playback);
            thread::sleep(Duration::from_millis(5));
        }
        let now = fs::read(&session).unwrap();
        let parts = |t: &[u8]| -> Vec<String> {
            String::from_utf8_lossy(t)
                .split(',')
                .map(str::to_owned)
                .collect()
        };
        let moved: Vec<_> = std::iter::zip(parts(&text), parts(&now))
            .filter(|(before, after)| before != after)
            .collect();
        assert!(now == text, "{moved:?}");
        assert_eq!(fs::metadata(&session).unwrap().ino(), written);
        assert_eq!(
            AppModel::restore(&session).unwrap().queue_position,
            song as usize
        );
    }
    assert!(
        seen.contains(&PlaybackState::Buffering),
        "saved while loading"
    );
}
