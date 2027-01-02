//! A search of the app in front (y2r-j9cz.7): may it, what it hears, who ends it, and its light.
use super::*;
use crate::runtime::{NearDark, NearHeard, NearNo};
use reborn_core::platform::LowBattery;
use reborn_platform::Radio;
use std::sync::mpsc::Receiver;
use std::sync::Arc;

const S: Duration = Duration::from_secs(1);

struct Near {
    p: Player,
    wifi: Receiver<wifi::Command>,
    bluetooth: Receiver<bluetooth::Command>,
    now: Instant,
}

impl Drop for Near {
    fn drop(&mut self) {
        self.p.rt.headless = true;
    }
}

fn near(name: &str) -> Near {
    let mut p = quiet_player(name);
    let (commands, wifi) = std::sync::mpsc::sync_channel(8);
    let (_, events) = std::sync::mpsc::channel();
    p.rt.wifi = Some(wifi::Wifi { commands, events });
    let (service, bluetooth) = bluetooth::Bluetooth::detached().unwrap();
    p.rt.bluetooth = Some(service);
    p.rt.headless = false;
    p.rt.model.screen = Screen::NowPlaying;
    p.rt.last_activity = Instant::now();
    p.rt.wifi_state = wifi::Status {
        available: true,
        enabled: true,
        state: "COMPLETED".into(),
        ..Default::default()
    };
    p.rt.bt_state = bluetooth::Status {
        available: true,
        powered: true,
        wanted: true,
        service: "ready".into(),
        ..Default::default()
    };
    let now = Instant::now();
    Near {
        p,
        wifi,
        bluetooth,
        now,
    }
}

impl Near {
    fn search(&mut self, radio: Radio) {
        self.p.rt.near_search(Some(radio)).unwrap();
        self.now = self.now.max(Instant::now());
    }
    fn after(&mut self, wait: Duration) {
        self.now += wait;
        self.p.rt.near_tick(self.now);
    }
    /// The caller comes back in time.
    fn heard(&mut self) -> Option<NearHeard> {
        let heard = self.p.rt.near_heard();
        self.p.rt.near.asked_at(self.now);
        heard
    }
    /// How often a scan was asked for; the end of them is a none.
    fn scans(&self) -> Vec<Option<()>> {
        let hear = |c| match c {
            wifi::Command::Hear(on) => Some(on.then_some(())),
            _ => None,
        };
        self.wifi.try_iter().filter_map(hear).collect()
    }
    fn strengths(&self) -> Vec<bool> {
        let on = |c| match c {
            bluetooth::Command::Strengths(on) => Some(on),
            _ => None,
        };
        self.bluetooth.try_iter().filter_map(on).collect()
    }
    fn scanned(&mut self, run: u64, found: Result<Vec<wifi::Heard>, String>) {
        self.p.rt.wifi_state.heard = Some(Arc::new(wifi::Hearing { run, found }));
    }
    fn ended(&mut self) -> Option<NearNo> {
        self.p.rt.near_search_ended()
    }
}

/// The radio service hears headphones now.
fn heard_cans() -> bluetooth::Status {
    bluetooth::Status {
        available: true,
        powered: true,
        wanted: true,
        service: "ready".into(),
        devices: vec![bluetooth::Device {
            path: "/dev_2".into(),
            address: "00:00:00:00:00:02".into(),
            name: "Cans".into(),
            ..Default::default()
        }],
        strengths: Some(vec![bluetooth::Strength {
            path: "/dev_2".into(),
            dbm: -61,
            boottime_s: reborn_platform::scrobble::boottime_ms() / 1000,
        }]),
        ..Default::default()
    }
}

fn point(dbm: i32) -> wifi::Heard {
    wifi::Heard {
        address: "00:00:00:00:00:01".into(),
        name: "Made up".into(),
        dbm,
        mhz: 2412,
    }
}

#[test]
fn a_search_is_refused_for_each_reason_and_asks_nothing_of_a_radio() {
    use reborn_core::BluetoothPcm;
    type Set = fn(&mut Runtime);
    let sound: Set = |rt| {
        rt.bt_state.pcms.push(BluetoothPcm {
            running: Some(true),
            ..Default::default()
        })
    };
    let both: [(NearNo, Set); 4] = [
        (NearNo::Hidden, |rt| rt.model.screen_off = true),
        (NearNo::Hidden, |rt| rt.sleep_prepared = true),
        (NearNo::BluetoothSound, sound),
        (NearNo::Connecting, |rt| {
            rt.model.platform.busy = Some(reborn_core::PlatformTask::UpdateApply)
        }),
    ];
    let wifi: [(NearNo, Set); 5] = [
        (NearNo::RadioOff, |rt| rt.wifi_state.enabled = false),
        // The platform's own restart, or back from a rest: still chosen.
        (NearNo::Connecting, |rt| {
            rt.wifi_state.enabled = false;
            rt.bt_state.wifi_wanted = true;
        }),
        (NearNo::Failed, |rt| rt.wifi_state.available = false),
        (NearNo::Connecting, |rt| {
            rt.wifi_state.scan = reborn_core::RadioScan::Scanning
        }),
        (NearNo::Connecting, |rt| {
            rt.wifi_state.join = Some(wifi::Join {
                attempt: 1,
                ssid: "Made up".into(),
                outcome: wifi::JoinOutcome::Checking,
                unsaved: false,
            })
        }),
    ];
    let bluetooth: [(NearNo, Set); 6] = [
        (NearNo::RadioOff, |rt| rt.bt_state.wanted = false),
        (NearNo::RadioOff, |rt| rt.bluetooth_off_by_user = true),
        (NearNo::Failed, |rt| rt.bt_state.service = "failed".into()),
        (NearNo::Connecting, |rt| rt.bt_state.powered = false),
        (NearNo::Connecting, |rt| rt.bt_state.connecting = true),
        (NearNo::Connecting, |rt| {
            rt.bt_state.scan = reborn_core::RadioScan::Scanning
        }),
    ];
    let cases = (both.iter().map(|c| (Radio::Wifi, c)))
        .chain(both.iter().map(|c| (Radio::Bluetooth, c)))
        .chain(wifi.iter().map(|c| (Radio::Wifi, c)))
        .chain(bluetooth.iter().map(|c| (Radio::Bluetooth, c)));
    for (n, (radio, (no, set))) in cases.enumerate() {
        let mut t = near(&format!("near-no-{n}"));
        assert_eq!(t.p.rt.near_refusal(radio, true), None);
        assert_eq!(t.p.rt.near_refusal(radio, false), Some(NearNo::Hidden));
        set(&mut t.p.rt);
        assert_eq!(t.p.rt.near_refusal(radio, true), Some(*no), "{n}");
        let refused = t.p.rt.near_search(Some(radio));
        assert_eq!(refused, Err(no.as_str().to_string()), "{n}");
        t.after(S);
        assert!(t.wifi.try_iter().next().is_none(), "{n}");
        assert!(t.bluetooth.try_iter().next().is_none(), "{n}");
        assert_eq!(t.ended(), None, "said already");
    }
}

/// Headphones that are chosen refuse only while something is to be heard on them.
#[test]
fn chosen_headphones_refuse_only_while_something_plays() {
    let mut t = near("near-headphones");
    t.p.rt.model.output = AudioOutput::Bluetooth("00:00:00:00:00:02".into());
    for (playback, no) in [
        (PlaybackState::Paused, None),
        (PlaybackState::Playing, Some(NearNo::BluetoothSound)),
    ] {
        t.p.rt.model.playback = playback;
        for radio in [Radio::Wifi, Radio::Bluetooth] {
            assert_eq!(
                t.p.rt.near_refusal(radio, true),
                no,
                "{playback:?} {radio:?}"
            );
        }
    }
}

/// The radio service may call an app's own search a search.
#[test]
fn the_own_bluetooth_search_does_not_end_itself() {
    let mut t = near("near-own");
    t.search(Radio::Bluetooth);
    t.p.rt.bt_state = heard_cans();
    t.p.rt.bt_state.scan = reborn_core::RadioScan::Scanning;
    t.after(S);
    assert_eq!(t.ended(), None);
    assert!(t.heard().is_some());
}

#[test]
fn wifi_is_scanned_every_four_seconds_and_each_list_is_given_once() {
    let mut t = near("near-wifi");
    t.search(Radio::Wifi);
    for run in 1..=5 {
        t.after(Duration::ZERO);
        assert_eq!(t.scans(), [Some(())], "{run}");
        t.after(S);
        assert_eq!(t.heard(), None);
        t.scanned(run, Ok(vec![point(-40 - run as i32)]));
        t.after(S);
        let list = Some(NearHeard::Wifi(vec![point(-40 - run as i32)]));
        assert_eq!(t.heard(), list);
        assert_eq!(t.heard(), None, "once");
        t.after(S);
        assert!(t.scans().is_empty());
        t.now += S;
    }
    t.p.rt.near_search(None).unwrap();
    t.after(S * 60);
    assert_eq!(t.scans(), [None], "no more");
    assert_eq!(t.ended(), None, "its caller ended it");
}

#[test]
fn a_forgotten_search_ends_after_ten_seconds() {
    for radio in [Radio::Wifi, Radio::Bluetooth] {
        let mut t = near(&format!("near-forgotten-{radio:?}"));
        t.search(radio);
        t.now = Instant::now();
        t.after(S * 9);
        assert_eq!(t.ended(), None);
        t.after(S);
        assert_eq!(t.ended(), Some(NearNo::Hidden));
        assert_eq!(t.ended(), None, "once");
        let stopped = match radio {
            Radio::Wifi => t.scans().last() == Some(&None),
            Radio::Bluetooth => t.strengths() == [true, false],
        };
        assert!(stopped, "{radio:?}");
    }
}

#[test]
fn a_forgotten_light_ends_after_ten_seconds_with_a_search_and_without() {
    for search in [false, true] {
        let mut t = near(&format!("near-light-forgotten-{search}"));
        if search {
            t.search(Radio::Wifi);
        }
        t.p.rt.near_light(true).unwrap();
        t.now = Instant::now();
        t.after(S * 9);
        assert!(t.p.rt.near_holds_light());
        assert_eq!(t.p.rt.near_heard(), None); // Asking keeps it, also without a search.
        t.p.rt.near.asked_at(t.now);
        t.after(S * 9);
        assert!(t.p.rt.near_holds_light());
        t.after(S);
        assert!(!t.p.rt.near_holds_light());
        assert_eq!(t.p.rt.near_light_ended(), Some(NearDark::Hidden));
        assert_eq!(t.ended(), search.then_some(NearNo::Hidden));
    }
}

/// Also when the caller never hears of it: off is off before a sleep can begin.
#[test]
fn the_dark_ends_a_search_and_the_light_at_once() {
    let mut t = near("near-dark");
    t.p.rt.model.wifi_off_by_itself = true;
    t.p.rt.wifi_state.enabled = false;
    t.search(Radio::Wifi);
    t.p.rt.near_light(true).unwrap();
    t.p.rt.wifi_state.enabled = true;
    t.p.rt.wifi_state.state = "DISCONNECTED".into();
    t.p.rt.headless = true; // No panel here to switch off.
    t.p.rt.effect(Effect::ScreenSleep).unwrap();
    let sent: Vec<_> = t.wifi.try_iter().collect();
    use wifi::Command as C;
    assert!(matches!(
        sent[..],
        [C::Wake(true), C::Hear(false), C::Wake(false), ..]
    ));
    assert_eq!(t.ended(), Some(NearNo::Hidden));
    assert_eq!(t.p.rt.near_light_ended(), Some(NearDark::Hidden));
    assert!(!t.p.rt.near_holds_light());
}

#[test]
fn whatever_else_needs_the_radio_ends_a_search_and_nothing_starts_again() {
    type Set = fn(&mut Runtime);
    let cases: [(Radio, NearNo, Set); 5] = [
        (Radio::Wifi, NearNo::Connecting, |rt| {
            rt.wifi_state.scan = reborn_core::RadioScan::Starting
        }),
        (Radio::Wifi, NearNo::RadioOff, |rt| {
            rt.wifi_state.enabled = false
        }),
        (Radio::Bluetooth, NearNo::Connecting, |rt| {
            rt.bt_state.connecting = true
        }),
        (Radio::Bluetooth, NearNo::RadioOff, |rt| {
            rt.bt_state.wanted = false
        }),
        (Radio::Bluetooth, NearNo::BluetoothSound, |rt| {
            rt.bt_state.pcms.push(reborn_core::BluetoothPcm {
                running: Some(true),
                ..Default::default()
            })
        }),
    ];
    for (n, (radio, no, set)) in cases.into_iter().enumerate() {
        let mut t = near(&format!("near-wins-{n}"));
        let (wifi, bt) = (t.p.rt.wifi_state.clone(), t.p.rt.bt_state.clone());
        t.search(radio);
        t.after(S);
        set(&mut t.p.rt);
        t.after(S);
        assert_eq!(t.ended(), Some(no), "{n}");
        (t.p.rt.wifi_state, t.p.rt.bt_state) = (wifi, bt);
        let _ = (t.scans(), t.strengths());
        t.after(S * 5);
        assert!(t.scans().is_empty() && t.strengths().is_empty(), "{n}");
        assert_eq!(t.p.rt.near_heard(), None);
        t.search(radio);
    }
}

/// The worker's queue is full at the end of a search: it hears of it later, once.
#[test]
fn a_busy_bluetooth_worker_is_told_again_of_the_end() {
    let mut t = near("near-busy");
    t.search(Radio::Bluetooth);
    assert_eq!(t.strengths(), [true]);
    let service = t.p.rt.bluetooth.as_ref().unwrap().commands.clone();
    while service.try_send(bluetooth::Command::Refresh).is_ok() {}
    t.p.rt.near_search(None).unwrap();
    assert!(t.strengths().is_empty(), "there was no room");
    t.after(S);
    assert_eq!(t.strengths(), [false]);
    t.after(S);
    assert!(t.strengths().is_empty());
}

#[test]
fn a_scan_that_fails_and_one_that_never_answers_end_as_failed() {
    let mut t = near("near-failed");
    t.search(Radio::Wifi);
    t.after(S);
    // One may fail while Wi-Fi starts anew: the next is asked, and its answer counts.
    let failed = || Err("Wi-Fi scan failed; try again".into());
    t.scanned(1, failed());
    t.after(S);
    assert_eq!(t.ended(), None);
    assert!(t.heard().is_none(), "nothing new to tell");
    t.after(S * 4);
    assert_eq!(t.scans(), [Some(()), Some(())]);
    for run in 2..8 {
        t.p.rt.near.asked_at(t.now);
        t.scanned(run, failed());
        t.after(S * 5);
    }
    assert_eq!(t.ended(), Some(NearNo::Failed));
    for radio in [Radio::Wifi, Radio::Bluetooth] {
        let mut t = near(&format!("near-silent-{radio:?}"));
        t.search(radio);
        for _ in 0..6 {
            t.after(S * 5);
            t.p.rt.near.asked_at(t.now);
        }
        assert_eq!(t.ended(), Some(NearNo::Failed), "{radio:?}");
    }
}

#[test]
fn bluetooth_is_told_with_ages_and_its_end_is_noticed() {
    let mut t = near("near-bluetooth");
    t.search(Radio::Bluetooth);
    assert_eq!(t.strengths(), [true]);
    let quiet = t.p.rt.bt_state.clone();
    let heard = heard_cans();
    t.p.rt.bt_state = heard.clone();
    t.after(S);
    let Some(NearHeard::Bluetooth(list)) = t.p.rt.near_heard() else {
        panic!("nothing heard");
    };
    assert_eq!(
        (&*list[0].name, list[0].dbm, list[0].age_s),
        ("Cans", -61, 0)
    );
    assert_eq!(t.p.rt.near_heard(), None);
    // Silent since: the list comes again, because its ages grow.
    t.now = Instant::now();
    t.after(S * 2);
    assert!(t.p.rt.near_heard().is_some());
    t.p.rt.bt_state = quiet;
    t.after(S);
    assert_eq!(
        t.ended(),
        Some(NearNo::Connecting),
        "the radio service ended it"
    );
}

/// Off and on again at once: what is left of the last one is neither a result nor an end.
#[test]
fn a_bluetooth_search_right_after_another_starts_clean() {
    let mut t = near("near-again");
    let quiet = t.p.rt.bt_state.clone();
    let heard = heard_cans();
    t.search(Radio::Bluetooth);
    t.p.rt.bt_state = heard.clone();
    t.after(S);
    t.p.rt.near_search(None).unwrap();
    t.search(Radio::Bluetooth);
    assert_eq!(t.strengths(), [true, false, true]);
    t.now = Instant::now();
    t.after(S);
    assert_eq!(t.p.rt.near_heard(), None, "of the last search");
    t.p.rt.bt_state = quiet;
    t.after(S);
    assert_eq!(t.ended(), None);
    t.p.rt.bt_state = heard;
    t.after(Duration::ZERO);
    assert!(t.p.rt.near_heard().is_some());
}

#[test]
fn a_search_wakes_wifi_only_when_it_went_off_by_itself() {
    let mut t = near("near-wakes");
    t.p.rt.wifi_state.enabled = false;
    t.p.rt.wifi_state.state = "OFF".into();
    t.p.rt.model.wifi_off_by_itself = true;
    assert_eq!(t.p.rt.near_refusal(Radio::Wifi, true), None);
    assert!(t.wifi.try_iter().next().is_none(), "asking wakes nothing");
    t.search(Radio::Wifi);
    assert!(matches!(t.wifi.try_recv(), Ok(wifi::Command::Wake(true))));
    t.after(S);
    assert!(t.scans().is_empty(), "not on yet");
    t.p.rt.wifi_state.enabled = true;
    t.after(S);
    assert_eq!(t.scans(), [Some(())]);
}

#[test]
fn the_light_is_held_five_minutes_from_the_last_key() {
    let mut t = near("near-light");
    t.p.rt.model.settings.screen_timeout_seconds = 30;
    t.p.rt.near_light(true).unwrap();
    let key = t.p.rt.last_activity;
    t.p.rt.near.asked_at(key + S * 298);
    t.p.rt.near_tick(key + S * 299);
    assert!(t.p.rt.near_holds_light());
    t.p.rt.last_activity = key + S * 200; // Another key.
    t.p.rt.near.asked_at(key + S * 498);
    t.p.rt.near_tick(key + S * 499);
    assert!(t.p.rt.near_holds_light());
    assert_eq!(t.p.rt.near_light_ended(), None);
    t.p.rt.near_tick(key + S * 500);
    assert!(!t.p.rt.near_holds_light());
    assert_eq!(t.p.rt.near_light_ended(), Some(NearDark::Time));
    assert_eq!(t.p.rt.near_light_ended(), None, "once");
    t.p.rt.last_activity = Instant::now();
    t.p.rt.near_light(true).unwrap();
    t.p.rt.near_light(false).unwrap();
    assert!(!t.p.rt.near_holds_light());
    assert_eq!(t.p.rt.near_light_ended(), None, "let go by its caller");
}

#[test]
fn a_low_battery_and_the_dark_refuse_the_light_and_end_it() {
    for level in [
        LowBattery::Low,
        LowBattery::Critical,
        LowBattery::ShuttingDown,
    ] {
        let mut t = near(&format!("near-battery-{level:?}"));
        t.p.rt.near_light(true).unwrap();
        t.p.rt.model.platform.battery.level = level;
        t.after(S);
        assert_eq!(t.p.rt.near_light_ended(), Some(NearDark::Battery));
        assert_eq!(t.p.rt.near_light(true), Err(NearDark::Battery));
        assert!(!t.p.rt.near_holds_light());
        assert_eq!(t.p.rt.near_light_ended(), None, "said already");
    }
    let mut t = near("near-light-dark");
    t.p.rt.model.screen_off = true;
    assert_eq!(t.p.rt.near_light(true), Err(NearDark::Hidden));
}

/// The main loop: the held light outlasts the time of the display and the return to Now Playing.
#[test]
fn the_held_light_keeps_screen_and_page_and_the_loop_ends_it() {
    let mut t = near("near-loop");
    t.p.rt.model.settings.screen_timeout_seconds = 30;
    t.p.rt.model.playback = PlaybackState::Playing;
    t.p.rt.model.screen = Screen::Artists;
    // The panel is not here to switch off, so the time is asked.
    let round = |t: &mut Near, idle: u64| {
        t.p.rt.last_activity = Instant::now() - S * idle as u32;
        t.p.main.periodic = Instant::now() - PERIODIC_EVERY * 2;
        t.p.main.ui_and_jack(&mut t.p.rt);
        t.p.main.periodic(&mut t.p.rt);
        (t.p.rt.screen_time_is_over(), t.p.rt.model.screen)
    };
    t.p.rt.near_light(true).unwrap();
    assert_eq!(round(&mut t, 299), (false, Screen::Artists));
    assert_eq!(round(&mut t, 300), (true, Screen::NowPlaying));
    assert_eq!(t.p.rt.near_light_ended(), Some(NearDark::Time));
    assert_eq!(round(&mut t, 29), (false, Screen::NowPlaying));
    t.p.rt.model.platform.busy = Some(reborn_core::PlatformTask::UpdateApply);
    assert!(!round(&mut t, 300).0, "an update stays visible");
}

/// What the owner reads after `effect`.
fn told(n: &mut Near, effect: Effect) -> String {
    n.p.rt.ui.notice.clear();
    match n.p.rt.effect(effect) {
        Ok(()) => n.p.rt.ui.notice.clone(),
        Err(error) => friendly_error(&error),
    }
}

/// y2r-ski8: the list is empty while Wi-Fi is off, and the passwords are all there.
#[test]
fn networks_are_not_called_forgotten_with_wifi_off() {
    let mut n = near("forget-off");
    n.p.rt.wifi_state.enabled = false;
    n.p.rt.wifi_state.state = "OFF".into();
    let said = told(&mut n, Effect::ForgetAllWifi);
    assert_eq!(n.wifi.try_iter().count(), 0);
    assert_eq!(said, "Turn on Wi-Fi first.");
}

#[test]
fn networks_are_called_forgotten_once_that_is_confirmed() {
    let mut n = near("forget-on");
    for (run, all, said) in [
        (1, false, "Some networks are still saved. Try again."),
        (2, true, "Wi-Fi networks forgotten"),
    ] {
        assert_eq!(told(&mut n, Effect::ForgetAllWifi), "", "only asked so far");
        let asked = n.wifi.try_iter().next();
        assert!(matches!(asked, Some(wifi::Command::ForgetAll)));
        let mut status = n.p.rt.wifi_state.clone();
        status.forgot = Some(wifi::Forgot { run, all });
        n.p.rt.wifi_told(status.clone());
        assert_eq!(n.p.rt.ui.notice, said);
        n.p.rt.ui.notice.clear();
        n.p.rt.wifi_told(status);
        assert_eq!(n.p.rt.ui.notice, "", "said once");
    }
}

/// y2r-xztd.
#[test]
fn pairings_are_not_called_removed_while_nobody_knows_them() {
    let mut n = near("forget-bt");
    n.p.rt.bt_state.available = false;
    n.p.rt.bt_state.service = "starting".into();
    let said = told(&mut n, Effect::ForgetAllBluetooth);
    assert_eq!(n.bluetooth.try_iter().count(), 0);
    assert_eq!(said, "Bluetooth is starting. Try again in a moment.");
}

#[test]
fn pairings_are_called_removed_once_the_list_has_none() {
    let mut n = near("forget-bt-on");
    let paired = |path: &str| bluetooth::Device {
        path: path.into(),
        paired: true,
        ..Default::default()
    };
    n.p.rt.bt_state.devices = vec![paired("/a"), paired("/b")];
    assert_eq!(told(&mut n, Effect::ForgetAllBluetooth), "", "only asked");
    assert_eq!(n.bluetooth.try_iter().count(), 2);
    n.p.rt.bt_state.devices.pop();
    n.p.rt.pairings_told();
    assert_eq!(n.p.rt.ui.notice, "");
    // The list is empty while Bluetooth starts again.
    let left = std::mem::take(&mut n.p.rt.bt_state.devices);
    n.p.rt.bt_state.available = false;
    n.p.rt.pairings_told();
    assert_eq!(n.p.rt.ui.notice, "");
    n.p.rt.bt_state.available = true;
    n.p.rt.pairings_told();
    assert_eq!(n.p.rt.ui.notice, "Bluetooth pairings removed");
    n.p.rt.bt_state.devices = left;
    n.p.rt.unpairing = Instant::now().checked_sub(S * 13);
    n.p.rt.pairings_told();
    assert_eq!(n.p.rt.ui.notice, "Some pairings remain. Try again.");
    assert!(n.p.rt.unpairing.is_none());
}
