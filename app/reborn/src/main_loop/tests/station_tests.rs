//! A station in the restored queue: Previous, Next and favorites work without what a restart forgets.
use super::*;

/// A start with a station in the restored queue: neither it nor its list is remembered.
fn restored_station(name: &str, station: &reborn_core::RadioStation) -> Player {
    let mut p = Player::new(name, &[2], 0, RepeatMode::Off, false);
    p.rt.model
        .replace_queue(vec![Track::radio(station)], 0)
        .unwrap();
    p.rt.ui.wifi.status = WifiStatus::Connected("Home".into());
    p.rt.wifi_state = at_home();
    assert!(p.rt.radio_current.is_none() && p.rt.radio_list.is_empty());
    p
}
/// The Wi-Fi state with a working connection.
fn at_home() -> wifi::Status {
    wifi::Status {
        ssid: "Home".into(),
        readiness: "Online".into(),
        ..Default::default()
    }
}
fn station(uuid: &str, port: u16) -> reborn_core::RadioStation {
    reborn_core::RadioStation {
        uuid: uuid.into(),
        name: format!("Station {port}"),
        url: format!("http://127.0.0.1:{port}/live"),
        ..Default::default()
    }
}
fn playing(p: &Player) -> String {
    let track = p.rt.model.current().unwrap();
    track.path.to_string_lossy().into_owned()
}

#[test]
fn a_restored_station_steps_through_the_favorites() {
    for uuid in ["", "u-1"] {
        let list = vec![station(uuid, 1), station("", 2), station("", 3)];
        let mut p = restored_station(&format!("zap-fav{uuid}"), &list[0]);
        p.rt.radio_favorites = list.clone();
        assert_eq!(p.rt.zap(1), Ok(true));
        assert_eq!(playing(&p), list[1].url);
        assert_eq!(p.rt.zap(1), Ok(true));
        assert_eq!(playing(&p), list[2].url);
    }
}

#[test]
fn a_restored_station_steps_through_the_owners_own_stations() {
    let first = station("", 1);
    let mut p = restored_station("zap-own", &first);
    p.rt.radio_favorites = vec![station("", 8), station("", 9)];
    let folder = p.root.join("music/Radio");
    fs::create_dir_all(&folder).unwrap();
    let second = station("", 2);
    let text = format!(
        "#EXTM3U\n#EXTINF:-1,A\n{}\n#EXTINF:-1,B\n{}\n",
        first.url, second.url
    );
    fs::write(folder.join("mine.m3u"), text).unwrap();
    assert_eq!(p.rt.zap(-1), Ok(true));
    assert_eq!(playing(&p), second.url);
}

#[test]
fn a_restored_station_in_no_list_stays() {
    let first = station("", 1);
    let mut p = restored_station("zap-none", &first);
    p.rt.radio_favorites = vec![station("", 8), station("", 9)];
    assert_eq!(p.rt.zap(1), Ok(false));
    assert_eq!(playing(&p), first.url);
}

#[test]
fn a_restored_favorite_can_be_removed_from_now_playing() {
    let list = vec![station("", 1), station("", 2)];
    let mut p = restored_station("zap-toggle", &list[0]);
    p.rt.radio_favorites = list.clone();
    p.rt.radio(reborn_core::RadioRequest::ToggleFavoriteCurrent)
        .unwrap();
    assert_eq!(p.rt.radio_favorites, list[1..]);
}

#[test]
fn a_station_that_never_starts_is_told_in_the_log() {
    let mut p = restored_station("still", &station("", 1));
    p.rt.model.playback = PlaybackState::Buffering;
    p.rt.automatic_sleep_tick();
    assert!(!p.rt.progress.told);
    p.rt.progress.since = Instant::now().checked_sub(Duration::from_secs(121));
    p.rt.automatic_sleep_tick();
    assert!(p.rt.progress.told);
    assert_eq!(p.rt.model.playback, PlaybackState::Buffering, "only told");
    p.rt.model.playback = PlaybackState::Paused;
    p.rt.automatic_sleep_tick();
    assert!(!p.rt.progress.told);
}

const NO_WIFI: &str = "Connect to Wi-Fi to listen to radio";

#[test]
fn a_station_starts_by_the_wifi_state_not_the_page() {
    let mut p = Player::new("wifi-state", &[2], 0, RepeatMode::Off, false);
    p.rt.wifi_state = at_home();
    p.rt.ui.wifi.status = WifiStatus::Disconnected;
    let played = p.rt.play_radio(station("", 1));
    assert_ne!(played, Err(NO_WIFI.to_string()));
    assert_eq!(playing(&p), station("", 1).url);
}

#[test]
fn no_wifi_state_refuses_a_station() {
    let mut p = Player::new("wifi-page", &[2], 0, RepeatMode::Off, false);
    p.rt.wifi_state = wifi::Status::default();
    p.rt.ui.wifi.status = WifiStatus::Connected("Home".into());
    let before = playing(&p);
    let played = p.rt.play_radio(station("", 1));
    assert_eq!(played, Err(NO_WIFI.to_string()));
    assert_eq!(playing(&p), before);
}
