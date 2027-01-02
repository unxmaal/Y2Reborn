//! A cable that gives no power, or not to the battery.
use super::*;
use reborn_core::platform::{BatteryState, ChargingState, LowBattery};

fn battery(level: LowBattery, cable: bool) -> BatteryState {
    BatteryState {
        percent: Some(9),
        charging: ChargingState::OnBattery,
        cable,
        level,
        ..Default::default()
    }
}

#[test]
fn a_low_battery_asks_for_a_charger_only_without_a_cable() {
    let mut p = Player::new("battery-cable", &[31], 0, RepeatMode::Off, false);
    for level in [LowBattery::Low, LowBattery::Critical] {
        for cable in [true, false] {
            p.rt.present_battery(battery(LowBattery::Normal, cable));
            p.rt.present_battery(battery(level, cable));
            let said = p.rt.ui.notice.clone();
            assert!(said.contains("attery"), "{said}");
            assert_eq!(said.contains("Connect a charger"), !cable, "{said}");
        }
    }
}

/// The battery empties on such a cable, so an unused Wi-Fi goes off on it as it does without one.
#[test]
fn a_cable_that_does_not_charge_keeps_no_radio_on() {
    let mut p = Player::new("battery-radio", &[31], 0, RepeatMode::Off, false);
    p.rt.model.playback = PlaybackState::Stopped;
    p.rt.model.screen_off = true;
    p.rt.wifi_state.enabled = true;
    p.rt.headless = false;
    let long = Duration::from_secs(reborn_core::platform::WIFI_IDLE_OFF_SECS + 1);
    p.rt.dark_since = Instant::now().checked_sub(long);
    p.rt.model.platform.battery = battery(LowBattery::Normal, true);
    let switch = p.rt.wifi_idle_switch(Instant::now());
    p.rt.headless = true;
    assert_eq!(switch, Some(false));
}
