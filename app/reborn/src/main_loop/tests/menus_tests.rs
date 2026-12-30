//! A menu, a choice or a move keeps to its thing when the list under it is read again.
use super::*;
use reborn_core::playlist::{Playlist, PlaylistEdit};
use reborn_core::{Action, Modal, PlaylistRequest, RadioRequest, Screen};

fn lists(names: &[&str]) -> playlists::Reply {
    let one = |name: &&str| Playlist {
        path: format!("/data/music/Playlists/{name}.m3u8").into(),
        name: (*name).into(),
        entries: vec![Default::default()],
        ..Default::default()
    };
    playlists::Reply::Listed(names.iter().map(one).collect())
}
fn name_of(path: &Path) -> &str {
    path.file_stem().unwrap().to_str().unwrap()
}
fn act(p: &mut Player, action: Action) -> Effect {
    p.rt.ui.model_action(&mut p.rt.model, action)
}
/// Holds the row whose label begins so.
fn hold(p: &mut Player, label: &str) {
    let rows = p.rt.ui.rows(&p.rt.model, &p.rt.model.library.tracks);
    let at = rows.iter().position(|r| r.label.starts_with(label));
    p.rt.model.navigation.focus = at.unwrap_or_else(|| panic!("no {label}"));
    act(p, Action::ContextMenu);
    assert!(p.rt.model.navigation.modal.is_some());
}
fn choose(p: &mut Player, key: &str) -> Effect {
    let tracks = p.rt.model.library.tracks.clone();
    let there = p.rt.ui.focus_menu_row(&mut p.rt.model, &tracks, key);
    assert!(there, "no {key}");
    act(p, Action::Select)
}
fn on_playlists(name: &str) -> Player {
    let mut p = quiet_player(name);
    p.rt.model.screen = Screen::Playlists;
    p.rt.playlist_reply(lists(&["Beta", "Delta"]));
    p
}
/// The library read again, with a new song before the others.
fn one_more_song(p: &mut Player) {
    let mut songs = p.rt.model.library.tracks.clone();
    songs.insert(0, song(&p.root.join("music"), 9, 2));
    let (answer, asked) = std::sync::mpsc::sync_channel(1);
    answer.send(Ok(songs)).unwrap();
    p.rt.query = Some(asked);
    p.main.query_results(&mut p.rt);
    assert_eq!(p.rt.model.library.tracks.len(), 4);
}
fn three_songs(name: &str) -> Player {
    Player::new(name, &[2, 2, 2], 0, RepeatMode::Off, false)
}

#[test]
fn the_playlist_asked_about_is_the_one_that_goes() {
    for (row, clears) in [("pl_delete", false), ("pl_clear", true)] {
        let mut p = on_playlists("menu-delete");
        hold(&mut p, "Beta");
        p.rt.playlist_reply(lists(&["Alpha", "Beta", "Delta"]));
        choose(&mut p, row);
        p.rt.model.navigation.modal_focus = 1;
        let Effect::Playlist(request) = act(&mut p, Action::Select) else {
            panic!("nothing asked for")
        };
        match *request {
            PlaylistRequest::Delete(path) if !clears => assert_eq!(name_of(&path), "Beta"),
            PlaylistRequest::Edit {
                path,
                edit: PlaylistEdit::Clear,
                ..
            } if clears => assert_eq!(name_of(&path), "Beta"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_menu_goes_with_its_playlist() {
    let mut p = on_playlists("menu-gone");
    hold(&mut p, "Beta");
    p.rt.playlist_reply(lists(&["Alpha", "Delta"]));
    assert_eq!(p.rt.model.navigation.modal, None);
}

#[test]
fn songs_go_into_the_playlist_that_was_in_focus() {
    let mut p = on_playlists("menu-picker");
    p.rt.ui.open_picker(&mut p.rt.model, vec![0]);
    let tracks = p.rt.model.library.tracks.clone();
    let key = "pick:/data/music/Playlists/Beta.m3u8";
    assert!(p.rt.ui.focus_menu_row(&mut p.rt.model, &tracks, key));
    p.rt.playlist_reply(lists(&["Alpha", "Beta", "Delta"]));
    let Effect::Playlist(request) = act(&mut p, Action::Select) else {
        panic!("nothing asked for")
    };
    let PlaylistRequest::Edit { path, .. } = *request else {
        panic!("{request:?}")
    };
    assert_eq!(name_of(&path), "Beta");
}

#[test]
fn a_playlist_being_moved_is_put_down_when_the_list_changes() {
    let mut p = on_playlists("menu-move");
    hold(&mut p, "Beta");
    choose(&mut p, "pl_move");
    act(&mut p, Action::WheelClockwise(1));
    p.rt.playlist_reply(lists(&["Alpha", "Beta", "Delta"]));
    let effect = act(&mut p, Action::Select);
    assert!(!matches!(effect, Effect::SetPlaylistOrder(_)), "{effect:?}");
}

#[test]
fn a_songs_menu_keeps_its_song_when_the_library_is_read_again() {
    let mut p = three_songs("menu-song");
    let wanted = p.rt.model.library.tracks[1].path.clone();
    p.rt.model.screen = Screen::Search;
    p.rt.model.navigation.modal = Some(Modal::ContextMenu);
    p.rt.model.navigation.context_key = Some("track:1".into());
    one_more_song(&mut p);
    let Effect::AddToQueue(at) = choose(&mut p, "add_queue") else {
        panic!("nothing asked for")
    };
    assert_eq!(p.rt.model.library.tracks[at].path, wanted);
}

#[test]
fn songs_for_the_picker_stay_the_same_when_the_library_is_read_again() {
    let mut p = three_songs("menu-pending");
    p.rt.playlist_reply(lists(&["Beta"]));
    p.rt.model.screen = Screen::Search;
    p.rt.ui.open_picker(&mut p.rt.model, vec![1]);
    one_more_song(&mut p);
    let effect = choose(&mut p, "pick:/data/music/Playlists/Beta.m3u8");
    let Effect::Playlist(request) = effect else {
        panic!("nothing asked for")
    };
    let PlaylistRequest::Edit {
        edit: PlaylistEdit::Append(entries),
        ..
    } = *request
    else {
        panic!("{request:?}")
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(name_of(Path::new(&entries[0].location)), "2");
}

#[test]
fn chosen_songs_stay_the_same_when_the_library_is_read_again() {
    let mut p = three_songs("menu-chosen");
    let wanted = p.rt.model.library.tracks[1].path.clone();
    p.rt.model.screen = Screen::Tracks;
    p.rt.ui.selection = Some(reborn_ui::Selection {
        screen: Screen::Tracks,
        filter: String::new(),
        keys: vec!["track:1".into()],
    });
    one_more_song(&mut p);
    p.rt.model.navigation.modal = Some(Modal::ContextMenu);
    p.rt.model.navigation.context_key = Some("selection".into());
    let Effect::AddToQueueCollection(songs) = choose(&mut p, "sel_queue") else {
        panic!("nothing asked for")
    };
    let paths = songs.iter().map(|i| &p.rt.model.library.tracks[*i].path);
    assert_eq!(paths.collect::<Vec<_>>(), [&wanted]);
}

#[test]
fn a_stations_menu_keeps_its_station_when_a_search_ends() {
    let mut p = quiet_player("menu-station");
    p.rt.model.screen = Screen::RadioStations;
    p.rt.ui.radio.last_request = Some(RadioRequest::Fm);
    p.rt.fm_search_done(Ok(vec![87_600, 98_100]));
    hold(&mut p, "FM 98.1");
    p.rt.fm_search_done(Ok(vec![87_600, 90_000, 98_100]));
    let effect = choose(&mut p, "radio_favorite");
    let Effect::Radio(RadioRequest::ToggleFavorite(at)) = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(p.rt.ui.radio.stations[at].url, "fm:98100");
}
