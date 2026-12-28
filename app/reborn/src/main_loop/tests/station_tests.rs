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
    assert!(!p.rt.listening.progress.told);
    p.rt.listening.progress.since = Instant::now().checked_sub(Duration::from_secs(121));
    p.rt.automatic_sleep_tick();
    assert!(p.rt.listening.progress.told);
    assert_eq!(p.rt.model.playback, PlaybackState::Buffering, "only told");
    p.rt.model.playback = PlaybackState::Paused;
    p.rt.automatic_sleep_tick();
    assert!(!p.rt.listening.progress.told);
}

const NO_WIFI: &str = "Connect to Wi-Fi to listen to radio";

#[test]
fn a_station_starts_by_the_wifi_state_not_the_page() {
    let mut p = Player::new("wifi-state", &[2], 0, RepeatMode::Off, false);
    p.rt.wifi_state = at_home();
    p.rt.ui.wifi.status = WifiStatus::Disconnected;
    let played = p.rt.play_radio(station("", 1), vec![]);
    assert_ne!(played, Err(NO_WIFI.to_string()));
    assert_eq!(playing(&p), station("", 1).url);
}

#[test]
fn no_wifi_state_refuses_a_station() {
    let mut p = Player::new("wifi-page", &[2], 0, RepeatMode::Off, false);
    p.rt.wifi_state = wifi::Status::default();
    p.rt.ui.wifi.status = WifiStatus::Connected("Home".into());
    let before = playing(&p);
    let played = p.rt.play_radio(station("", 1), vec![]);
    assert_eq!(played, Err(NO_WIFI.to_string()));
    assert_eq!(playing(&p), before);
}

use reborn_core::{RadioRequest, RadioStation};

/// At home, with headphones nobody knows: a station is queued and its start fails at once.
fn unheard(name: &str) -> Player {
    let mut p = Player::new(name, &[2], 0, RepeatMode::Off, false);
    p.rt.wifi_state = at_home();
    p.rt.model.output = AudioOutput::Bluetooth("AA:BB".into());
    p
}
fn queue_station(p: &mut Player, station: &RadioStation) {
    p.rt.model
        .replace_queue(vec![Track::radio(station)], 0)
        .unwrap();
}
fn with_logo(port: u16) -> RadioStation {
    RadioStation {
        favicon: format!("http://127.0.0.1:{port}/logo.png"),
        ..station("", port)
    }
}

#[test]
fn a_failed_switch_still_names_the_old_station() {
    let (a, b) = (station("", 1), station("", 2));
    let mut p = unheard("name-switch");
    queue_station(&mut p, &a);
    p.rt.radio_current = Some(a.clone());
    p.rt.ui.radio.now = Some(a.clone());
    let played =
        p.rt.effect(Effect::Radio(RadioRequest::PlayStation(Box::new(b))));
    assert!(played.is_err());
    assert_ne!(played, Err(NO_WIFI.to_string()));
    p.rt.radio_tick();
    assert_eq!(p.rt.ui.radio.now, Some(a));
}

#[test]
fn a_failed_open_still_names_the_old_station() {
    let (a, b) = (with_logo(1), with_logo(2));
    let mut p = unheard("name-open");
    queue_station(&mut p, &a);
    let previous = p.rt.model.clone();
    assert!(p.rt.play_radio(b.clone(), vec![]).is_err());
    assert_eq!(playing(&p), b.url);
    p.rt.listening.pending_reconfiguration = Some(PendingReconfiguration {
        previous,
        dirty_before: p.rt.dirty,
        generation: p.rt.model.generation,
    });
    p.rt.radio_list = vec![a.clone()];
    p.rt.radio_current = Some(b.clone());
    // What the passes showed while B was opening.
    p.rt.ui.radio.now = Some(b.clone());
    p.rt.ui.radio.set_song(Some("Artist - Song"));
    p.rt.art = true;
    p.rt.radio_art = b.logo_key();
    p.rt.radio_art_pending = b.logo_key();
    p.rt.abandon_pending_reconfiguration();
    p.rt.radio_tick();
    assert_eq!(p.rt.ui.radio.now, Some(a));
    assert_eq!(p.rt.ui.radio.song, None);
    assert!(!p.rt.art);
    assert_eq!(p.rt.radio_art, None);
    assert_eq!(p.rt.radio_art_pending, None);
}

#[test]
fn a_station_after_a_restart_is_named_without_a_page() {
    let favorite = with_logo(1);
    let mut p = restored_station("name-restart", &favorite);
    p.rt.radio_favorites = vec![favorite.clone()];
    p.rt.radio_tick();
    assert_eq!(p.rt.ui.radio.now, Some(favorite));
}

#[test]
fn a_station_in_no_list_is_named_from_the_queue() {
    let lost = station("u-1", 1);
    let mut p = restored_station("name-none", &lost);
    p.rt.radio_tick();
    let now = p.rt.ui.radio.now.clone().expect("no name");
    assert_eq!(now.name, lost.name);
    assert_eq!(now.key(), lost.key());

    // The same station goes on, playing or paused: it is not looked up again.
    p.rt.radio_list = vec![RadioStation {
        name: "Looked up again".into(),
        ..lost.clone()
    }];
    p.rt.art = true;
    p.rt.radio_art_pending = Some(1);
    p.rt.dirty = DirtyState::default();
    for playback in [PlaybackState::Playing, PlaybackState::Paused] {
        p.rt.model.playback = playback;
        p.rt.radio_tick();
    }
    assert_eq!(p.rt.ui.radio.now, Some(now));
    assert!(p.rt.art);
    assert_eq!(p.rt.radio_art_pending, Some(1));
    assert!(!p.rt.dirty.render);
}

#[test]
fn a_station_chosen_again_brings_its_logo() {
    let full = RadioStation {
        uuid: "u-1".into(),
        ..with_logo(1)
    };
    let mut p = restored_station("name-full", &full);
    p.rt.radio_tick();
    let bare = p.rt.ui.radio.now.clone().expect("no name");
    assert_eq!((bare.key(), bare.favicon.as_str()), (full.key(), ""));
    assert_eq!(p.rt.play_radio(full.clone(), vec![]), Ok(()));
    p.rt.radio_tick();
    assert_eq!(p.rt.ui.radio.now, Some(full));
}

#[test]
fn next_stays_in_the_list_it_was_started_from() {
    let [one, two, three] = [1, 2, 3].map(|port| station("", port));
    let mut p = unheard("name-zap");
    p.rt.ui.radio.stations = vec![one.clone(), two.clone(), three.clone()];
    assert!(p.rt.radio(RadioRequest::Play(0)).is_err());
    assert_eq!(playing(&p), one.url);
    p.rt.ui.radio.stations = vec![one, three.clone(), two];
    // Neither step can start here; the queue shows where each went.
    assert!(p.rt.zap(1).is_err());
    assert!(p.rt.zap(1).is_err());
    assert_eq!(playing(&p), three.url);
}

#[test]
fn an_fm_station_is_named_after_a_switch() {
    let fm = reborn_platform::fm::station(98_100);
    let mut p = restored_station("name-fm", &fm);
    p.rt.ui.radio.now = Some(station("", 1));
    assert!(p.rt.fm_tick());
    assert_eq!(p.rt.ui.radio.now, Some(fm.clone()));

    // The same station goes on: nothing of it is dropped, and nothing is drawn.
    p.rt.ui.radio.set_song(Some("Artist - Song"));
    let song = p.rt.ui.radio.song.clone();
    p.rt.art = true;
    p.rt.dirty = DirtyState::default();
    p.rt.radio_tick();
    assert_eq!(p.rt.ui.radio.now, Some(fm));
    assert_eq!(p.rt.ui.radio.song, song);
    assert!(p.rt.art);
    assert!(!p.rt.dirty.render);
}

#[test]
fn a_song_after_a_station_clears_the_name() {
    let mut p = restored_station("name-song", &station("", 1));
    p.rt.radio_tick();
    let songs = p.rt.model.library.tracks.clone();
    p.rt.model.replace_queue(songs, 0).unwrap();
    p.rt.radio_tick();
    assert_eq!(p.rt.ui.radio.now, None);
}

#[test]
fn a_late_directory_answer_leaves_the_favorites_alone() {
    for answer in [Ok(vec![station("other", 9)]), Err("timeout".to_owned())] {
        let mut p = Player::new("late-directory", &[2], 0, RepeatMode::Off, false);
        p.rt.radio_favorites = vec![station("mine", 1)];
        p.rt.radio_sequence += 1; // the popular stations, still on their way
        let asked = p.rt.radio_sequence;
        p.rt.radio(RadioRequest::Favorites).unwrap();
        p.rt.radio_reply(RadioReply::Stations(asked, answer));
        assert_eq!(p.rt.ui.radio.stations, p.rt.radio_favorites);
        assert_eq!(p.rt.ui.radio.error, None);
    }
}

#[test]
fn a_refusal_in_the_owners_words_is_shown_as_it_is() {
    for text in [
        NO_WIFI,
        "Favorites are full (200 stations)",
        "This book is not available",
        "Unplug from the computer first",
        "FM needs the tuner firmware",
    ] {
        assert_eq!(friendly_error(text), text);
    }
}

#[test]
fn radios_off_for_idle_come_back_after_a_restart() {
    let mut p = Player::new("idle-restart", &[2], 0, RepeatMode::Off, false);
    let note = p.root.join("radios-idle");
    p.rt.idle_note = Some(note.clone());
    p.rt.wifi_idle_off = true;
    p.rt.bt_idle_off = true;
    p.rt.note_idle();
    // The next Reborn knows nothing but the note.
    p.rt.wifi_idle_off = false;
    p.rt.bt_idle_off = false;
    p.rt.recall_idle();
    assert_eq!((p.rt.wifi_idle_off, p.rt.bt_idle_off), (true, true));
    p.rt.bluetooth_owner_switch(false);
    p.rt.bt_idle_off = true;
    p.rt.recall_idle();
    assert_eq!((p.rt.wifi_idle_off, p.rt.bt_idle_off), (true, false));
    p.rt.idle_restore_after_restart();
    // The owner's own switch in the dark: nothing speaks for them later.
    p.rt.wifi_idle_off = true;
    p.rt.note_idle();
    // A switch that did not go through leaves the wake its job.
    assert!(p.rt.effect(Effect::WifiPower).is_err());
    assert!(p.rt.wifi_idle_off && note.exists());
    let (commands, _received) = std::sync::mpsc::sync_channel(1);
    let (_states, events) = std::sync::mpsc::sync_channel(1);
    p.rt.wifi = Some(wifi::Wifi { commands, events });
    p.rt.effect(Effect::WifiPower).unwrap();
    p.rt.recall_idle();
    assert_eq!((p.rt.wifi_idle_off, p.rt.bt_idle_off), (false, false));
    assert!(!note.exists());
}
