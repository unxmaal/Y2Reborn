//! Wi-Fi without a network switches itself off and stays off.
use super::*;
use crate::runtime::{WifiAlone, ALONE_LIMIT};
use std::sync::mpsc::Receiver;

const S: Duration = Duration::from_secs(1);

fn on(state: &str) -> wifi::Status {
    wifi::Status {
        available: true,
        enabled: state != "OFF",
        state: state.into(),
        ..Default::default()
    }
}

/// A player with Wi-Fi on and no network, and what its Wi-Fi worker is asked.
fn searching(name: &str) -> (Player, Receiver<wifi::Command>) {
    let mut p = quiet_player(name);
    let (commands, asked) = std::sync::mpsc::sync_channel(8);
    let (_, events) = std::sync::mpsc::channel();
    p.rt.wifi = Some(wifi::Wifi { commands, events });
    p.rt.headless = false;
    p.rt.model.screen = Screen::NowPlaying;
    p.rt.wifi_state = on("SCANNING");
    (p, asked)
}

fn switched_off(asked: &Receiver<wifi::Command>) -> bool {
    let commands: Vec<_> = asked.try_iter().collect();
    let off = |c: &wifi::Command| matches!(c, wifi::Command::Power(false));
    assert!(commands.iter().all(off));
    assert!(commands.len() < 2, "asked twice");
    !commands.is_empty()
}

#[test]
fn only_time_on_without_a_network_counts_and_only_a_network_ends_it() {
    let start = Instant::now();
    let mut alone = WifiAlone::default();
    for (at, state, spent) in [
        (0, "SCANNING", 0),
        (60, "DISCONNECTED", 60),
        // The platform's own switching, or a sleep.
        (100, "OFF", 100),
        (900, "OFF", 100),
        (1000, "ERROR", 100),
        (1050, "ASSOCIATING", 150),
        (1060, "COMPLETED", 0),
        (2000, "COMPLETED", 0),
        (2001, "DISCONNECTED", 0),
        (2011, "SCANNING", 10),
    ] {
        let now = start + S * at;
        alone.look(&on(state), now);
        assert_eq!(alone.time(now), S * spent, "{at} {state}");
    }
}

#[test]
fn wifi_without_a_network_goes_off_once_and_says_so() {
    let (mut p, asked) = searching("alone-off");
    let start = Instant::now();
    p.rt.wifi_alone_tick(start);
    p.rt.wifi_alone_tick(start + ALONE_LIMIT - S);
    assert!(!switched_off(&asked) && p.rt.ui.notice.is_empty());
    p.rt.wifi_alone_tick(start + ALONE_LIMIT);
    p.rt.wifi_alone_tick(start + ALONE_LIMIT + S);
    assert!(switched_off(&asked));
    assert_eq!(p.rt.ui.notice, "Wi-Fi off: no network found");
    p.rt.headless = true;
}

#[test]
fn in_the_dark_it_goes_off_too_and_says_so_when_the_screen_is_on() {
    let (mut p, asked) = searching("alone-dark");
    let start = Instant::now();
    p.rt.model.screen_off = true;
    p.rt.wifi_alone_tick(start);
    p.rt.wifi_alone_tick(start + ALONE_LIMIT);
    assert!(switched_off(&asked) && p.rt.ui.notice.is_empty());
    p.rt.wifi_state = on("OFF");
    p.rt.model.screen_off = false;
    p.rt.wifi_alone_tick(start + ALONE_LIMIT * 2);
    assert_eq!(p.rt.ui.notice, "Wi-Fi off: no network found");
    assert!(!switched_off(&asked));
    p.rt.headless = true;
}

#[test]
fn a_network_the_wifi_page_a_join_and_the_switch_give_it_the_whole_time_again() {
    type Set = fn(&mut Runtime);
    let cases: [(&str, Set); 4] = [
        ("network", |rt| rt.wifi_state = on("COMPLETED")),
        ("page", |rt| rt.model.screen = Screen::Wifi),
        ("join", |rt| {
            rt.wifi_state.join = Some(wifi::Join {
                attempt: 1,
                ssid: "Home".into(),
                outcome: wifi::JoinOutcome::Checking,
                unsaved: false,
            })
        }),
        ("switch", |rt| rt.wifi_by_hand()),
    ];
    for (name, set) in cases {
        let (mut p, asked) = searching(&format!("alone-{name}"));
        let start = Instant::now();
        p.rt.wifi_alone_tick(start);
        set(&mut p.rt);
        p.rt.wifi_alone_tick(start + ALONE_LIMIT);
        p.rt.model.screen = Screen::NowPlaying;
        p.rt.wifi_state = on("SCANNING");
        p.rt.wifi_alone_tick(start + ALONE_LIMIT + S);
        p.rt.wifi_alone_tick(start + ALONE_LIMIT * 2 - S);
        assert!(!switched_off(&asked), "{name}");
        p.rt.wifi_alone_tick(start + ALONE_LIMIT * 2 + S);
        assert!(switched_off(&asked), "{name}: only put off");
        p.rt.headless = true;
    }
}

#[test]
fn the_listeners_switch_is_seen_by_the_time_without_a_network() {
    let (mut p, asked) = searching("alone-by-hand");
    let start = Instant::now();
    p.rt.wifi_alone.look(&on("SCANNING"), start);
    assert!(p.rt.wifi_alone.time(start + S) == S);
    p.rt.effect(Effect::WifiPower).unwrap();
    assert_eq!(p.rt.wifi_alone.time(start + S), Duration::ZERO);
    assert!(switched_off(&asked));
    p.rt.headless = true;
}

/// A player whose Wi-Fi went off for want of a network, and the session it was saved in.
fn off_by_itself(name: &str) -> (Player, Receiver<wifi::Command>) {
    let (mut p, asked) = searching(name);
    let start = Instant::now();
    p.rt.wifi_alone_tick(start);
    p.rt.wifi_alone_tick(start + ALONE_LIMIT);
    assert!(switched_off(&asked));
    assert!(!p.rt.model.wifi_off_by_itself, "only asked for");
    told(&mut p, "OFF");
    assert!(p.rt.model.wifi_off_by_itself && p.rt.dirty.persistence);
    p.rt.ui.notice.clear();
    (p, asked)
}
/// The worker's next word, and a pass after it.
fn told(p: &mut Player, state: &str) {
    p.rt.wifi_state = on(state);
    p.rt.wifi_alone_tick(Instant::now());
}
fn woken(asked: &Receiver<wifi::Command>) -> Vec<bool> {
    let wake = |c| match c {
        wifi::Command::Wake(on) => on,
        _ => panic!("not a search's command"),
    };
    asked.try_iter().map(wake).collect()
}

#[test]
fn a_search_wakes_wifi_that_went_off_by_itself_and_puts_it_back() {
    let (mut p, asked) = off_by_itself("alone-search");
    p.rt.wifi_wake_for_search().unwrap();
    told(&mut p, "OFF"); // From before the wake.
    assert_eq!(woken(&asked), [true]);
    let start = Instant::now();
    p.rt.wifi_state = on("SCANNING");
    for minute in 0..10 {
        p.rt.wifi_alone_tick(start + S * 60 * minute);
    }
    assert!(woken(&asked).is_empty(), "a search is not alone");
    p.rt.wifi_rest_after_search();
    p.rt.wifi_alone_tick(start + S * 600);
    p.rt.wifi_alone_tick(start + S * 601);
    assert_eq!(woken(&asked), [false]);
    assert!(p.rt.model.wifi_off_by_itself);
    told(&mut p, "OFF");
    assert!(p.rt.model.wifi_off_by_itself, "the next search may too");
    assert_eq!(p.rt.ui.notice, "", "said once, long ago");
    p.rt.wifi_wake_for_search().unwrap();
    assert_eq!(woken(&asked), [true]);
    p.rt.headless = true;
}

#[test]
fn a_search_that_ends_before_wifi_is_on_still_puts_it_back() {
    let (mut p, asked) = off_by_itself("alone-short");
    p.rt.wifi_wake_for_search().unwrap();
    p.rt.wifi_rest_after_search();
    told(&mut p, "OFF"); // From before the wake: that "off" ends nothing.
    assert_eq!(woken(&asked), [true]);
    told(&mut p, "STARTING");
    told(&mut p, "STARTING");
    assert_eq!(woken(&asked), [false]);
    told(&mut p, "OFF");
    assert!(p.rt.model.wifi_off_by_itself);
    p.rt.headless = true;
}

#[test]
fn a_search_leaves_wifi_off_that_the_listener_switched_off() {
    let (mut p, asked) = searching("alone-owner");
    p.rt.effect(Effect::WifiPower).unwrap();
    assert!(switched_off(&asked));
    told(&mut p, "OFF");
    assert!(!p.rt.model.wifi_off_by_itself);
    assert!(p.rt.wifi_wake_for_search().is_err());
    assert!(woken(&asked).is_empty());
    p.rt.wifi_rest_after_search();
    told(&mut p, "OFF");
    assert!(woken(&asked).is_empty());
    p.rt.headless = true;
}

#[test]
fn a_search_with_wifi_on_leaves_it_on_and_its_time_alone_waits() {
    let (mut p, asked) = searching("alone-on");
    let start = Instant::now();
    p.rt.wifi_alone_tick(start);
    p.rt.wifi_alone_tick(start + S * 100);
    p.rt.wifi_wake_for_search().unwrap();
    p.rt.wifi_alone_tick(start + S * 100);
    p.rt.wifi_alone_tick(start + S * 900);
    p.rt.wifi_rest_after_search();
    p.rt.wifi_alone_tick(start + S * 900);
    p.rt.wifi_alone_tick(start + S * 979);
    assert!(!switched_off(&asked));
    p.rt.wifi_alone_tick(start + S * 980);
    assert!(switched_off(&asked));
    p.rt.headless = true;
}

#[test]
fn wifi_that_is_on_again_by_any_way_has_no_mark() {
    type Set = fn(&mut Player);
    let cases: [(&str, Set); 3] = [
        ("outside", |p| told(p, "SCANNING")),
        ("switch", |p| p.rt.effect(Effect::WifiPower).unwrap()),
        ("search by hand", |p| p.rt.effect(Effect::WifiScan).unwrap()),
    ];
    for (name, set) in cases {
        let (mut p, _asked) = off_by_itself(&format!("alone-mark-{}", name.len()));
        p.rt.dirty.persistence = false;
        set(&mut p);
        assert!(!p.rt.model.wifi_off_by_itself, "{name}");
        assert!(p.rt.dirty.persistence, "{name}");
        p.rt.headless = true;
    }
}

/// A network found, or the Wi-Fi page opened, during a search: Wi-Fi is the listener's again.
#[test]
fn a_network_joined_during_a_search_keeps_wifi_on() {
    for page in [false, true] {
        let (mut p, asked) = off_by_itself(&format!("alone-joined-{page}"));
        p.rt.wifi_wake_for_search().unwrap();
        assert_eq!(woken(&asked), [true]);
        if page {
            p.rt.model.screen = Screen::Wifi;
            told(&mut p, "SCANNING");
            p.rt.model.screen = Screen::NowPlaying;
            assert_eq!(asked.try_iter().count(), 0, "no network to keep yet");
        }
        told(&mut p, "COMPLETED");
        // The search had not switched it on for good.
        let kept: Vec<_> = asked.try_iter().collect();
        assert!(matches!(kept[..], [wifi::Command::Power(true)]), "{page}");
        assert!(!p.rt.model.wifi_off_by_itself);
        p.rt.wifi_rest_after_search();
        told(&mut p, "COMPLETED");
        told(&mut p, "DISCONNECTED");
        assert_eq!(asked.try_iter().count(), 0, "{page}");
        p.rt.headless = true;
    }
}

#[test]
fn a_switch_off_that_is_refused_leaves_no_mark() {
    let (mut p, asked) = searching("alone-refused");
    let start = Instant::now();
    p.rt.wifi_alone_tick(start);
    p.rt.wifi_alone_tick(start + ALONE_LIMIT);
    assert!(switched_off(&asked));
    p.rt.wifi_state.error = Some(wifi::NO_RADIO_SERVICE.into());
    p.rt.wifi_alone_tick(start + ALONE_LIMIT + S);
    // Off later, and not by this.
    told(&mut p, "OFF");
    assert!(!p.rt.model.wifi_off_by_itself);
    p.rt.headless = true;
}

#[test]
fn a_busy_worker_is_asked_again_to_put_wifi_back() {
    let (mut p, _) = off_by_itself("alone-busy");
    let (commands, asked) = std::sync::mpsc::sync_channel(1);
    let (_, events) = std::sync::mpsc::channel();
    p.rt.wifi = Some(wifi::Wifi { commands, events });
    p.rt.wifi_wake_for_search().unwrap();
    p.rt.wifi_rest_after_search();
    told(&mut p, "SCANNING");
    assert_eq!(woken(&asked), [true]);
    told(&mut p, "SCANNING");
    assert_eq!(woken(&asked), [false]);
    p.rt.headless = true;
}

/// The next search comes while the worker still switches off.
#[test]
fn a_search_finds_wifi_on_that_is_just_going_off() {
    let (mut p, asked) = off_by_itself("alone-again");
    p.rt.wifi_wake_for_search().unwrap();
    told(&mut p, "SCANNING");
    p.rt.wifi_rest_after_search();
    p.rt.wifi_wake_for_search().unwrap();
    told(&mut p, "SCANNING");
    assert_eq!(
        woken(&asked),
        [true],
        "wanted again before it was asked off"
    );
    p.rt.wifi_rest_after_search();
    told(&mut p, "SCANNING");
    p.rt.wifi_wake_for_search().unwrap();
    assert_eq!(woken(&asked), [false, true]);
    p.rt.headless = true;
}

/// The listener looks for networks while an app does: what the app's search woke is theirs.
#[test]
fn a_search_by_hand_during_an_apps_keeps_wifi_on() {
    let (mut p, asked) = off_by_itself("alone-both");
    p.rt.wifi_wake_for_search().unwrap();
    told(&mut p, "SCANNING");
    p.rt.effect(Effect::WifiScan).unwrap();
    p.rt.wifi_rest_after_search();
    told(&mut p, "SCANNING");
    told(&mut p, "COMPLETED");
    let sent: Vec<_> = asked.try_iter().collect();
    use wifi::Command as C;
    assert!(matches!(sent[..], [C::Wake(true), C::Scan, C::Power(true)]));
    p.rt.headless = true;
}

/// A sleep takes Wi-Fi down right after a search: the next search wakes it all the same.
#[test]
fn a_search_after_a_sleep_wakes_wifi_again() {
    for wait in [1, 30] {
        let (mut p, asked) = off_by_itself(&format!("alone-slept-{wait}"));
        p.rt.wifi_wake_for_search().unwrap();
        p.rt.wifi_rest_after_search();
        p.rt.wifi_alone_tick(Instant::now() + S * wait);
        assert!(p.rt.model.wifi_off_by_itself, "{wait}");
        p.rt.wifi_wake_for_search().unwrap();
        assert_eq!(woken(&asked), [true, true], "{wait}");
        p.rt.headless = true;
    }
    // On again long after, and not by us: the search that ended has no say in it.
    let (mut p, asked) = off_by_itself("alone-slept-on");
    p.rt.wifi_wake_for_search().unwrap();
    p.rt.wifi_rest_after_search();
    p.rt.wifi_alone_tick(Instant::now() + S * 30);
    told(&mut p, "SCANNING");
    assert_eq!(woken(&asked), [true]);
    p.rt.headless = true;
}
