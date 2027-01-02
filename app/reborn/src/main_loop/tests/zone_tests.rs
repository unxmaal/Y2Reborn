//! When the automatic time zone is looked up.
use super::*;

fn wifi(p: &mut Player, status: WifiStatus) {
    p.rt.ui.wifi.status = status;
    p.main.usb_and_time_zone(&mut p.rt);
}
fn phone() -> WifiStatus {
    WifiStatus::Connected("Phone".into())
}
/// Its zone was found on the phone's network, `ago` seconds back.
fn found(name: &str, ago: u64) -> Player {
    let mut p = quiet_player(name);
    p.rt.model.settings.time_zone = "Europe/Lisbon".into();
    p.rt.model.settings.time_zone_auto = Some(true);
    p.main.zone_found_on = Some("Phone".into());
    p.main.zone_tried = Instant::now().checked_sub(Duration::from_secs(ago));
    wifi(&mut p, phone());
    assert!(!asked(&p), "the same connection is not asked about again");
    p
}
fn asked(p: &Player) -> bool {
    p.main
        .zone_tried
        .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
}

#[test]
fn the_same_network_name_in_another_place_is_looked_up_again() {
    let mut p = found("zone-again", 700);
    wifi(&mut p, WifiStatus::Disconnected);
    wifi(&mut p, phone());
    assert!(asked(&p));
}

#[test]
fn a_connection_that_comes_and_goes_is_not_asked_about_each_time() {
    let mut p = found("zone-limit", 120);
    for _ in 0..3 {
        wifi(&mut p, WifiStatus::Disconnected);
        wifi(&mut p, phone());
    }
    assert!(!asked(&p));
}

#[test]
fn a_connection_that_loses_the_internet_for_a_moment_keeps_its_zone() {
    let mut p = found("zone-blip", 700);
    wifi(&mut p, WifiStatus::NoInternet("Phone".into()));
    wifi(&mut p, phone());
    assert!(!asked(&p));
}
