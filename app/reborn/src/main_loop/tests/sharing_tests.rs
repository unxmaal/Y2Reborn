//! The Wi-Fi Share page when its port cannot be had.
use super::*;
use std::net::{Ipv4Addr, TcpListener};

#[test]
fn a_taken_port_says_that_sharing_could_not_start() {
    // Held here, or somebody else's already, or not to be had by this user: all the same.
    let _held = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 80));
    let mut p = quiet_player("share-port");
    p.rt.model.screen = Screen::SettingsLibrary;
    p.rt.model.navigation.filter = reborn_ui::SHARE.into();
    p.rt.ui.wifi.status = reborn_ui::WifiStatus::Connected("Home".into());
    p.rt.share_tick();
    let view = &p.rt.ui.share;
    let error = "Wi-Fi Share couldn't start. Try again.";
    assert_eq!(view.error.as_deref(), Some(error));
    assert_eq!((&*view.address, &*view.code), ("", ""));
}
