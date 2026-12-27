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
