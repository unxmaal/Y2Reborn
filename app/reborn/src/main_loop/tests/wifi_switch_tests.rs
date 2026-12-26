//! What the listener reads when the radio daemon, which owns Wi-Fi's switch, is not there.
use super::*;
use reborn_core::RadioScan;

fn told(scan: RadioScan) -> wifi::Status {
    wifi::Status {
        available: true,
        enabled: true,
        scan,
        error: Some(wifi::NO_RADIO_SERVICE.into()),
        ..Default::default()
    }
}

#[test]
fn a_scan_without_the_radio_daemon_says_that_it_could_not_search() {
    let mut p = quiet_player("scan-without-radiod");
    p.rt.ui = Ui::default();
    p.rt.wifi_told(told(RadioScan::Failed {
        message: wifi::NO_RADIO_SERVICE.into(),
    }));
    let line = reborn_ui::pages::wifi_status_line(&p.rt.ui);
    assert_eq!(line.as_deref(), Some("Couldn't search. Try again."));
    assert_eq!(p.rt.ui.notice, "", "said twice");
}

#[test]
fn a_switch_without_the_radio_daemon_says_that_wifi_is_starting() {
    let mut p = quiet_player("switch-without-radiod");
    p.rt.ui = Ui::default();
    p.rt.wifi_told(told(RadioScan::Idle));
    let text = "Wi-Fi is starting. Try again in a moment.";
    assert_eq!(p.rt.ui.notice, text);
    assert_eq!(reborn_ui::pages::wifi_status_line(&p.rt.ui), None);
    // Told again every few seconds, said once.
    p.rt.ui = Ui::default();
    p.rt.wifi_told(told(RadioScan::Idle));
    assert_eq!(p.rt.ui.notice, "");
}
