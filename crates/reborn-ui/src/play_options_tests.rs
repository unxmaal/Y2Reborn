use super::*;

fn keys(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.key.as_str()).collect()
}

#[test]
fn one_menu_for_every_group_with_its_own_keys() {
    assert_eq!(
        keys(&menu(Family::Group, true)),
        [
            "group_play",
            "group_shuffle",
            "group_shuffle_albums",
            "group_next",
            "group_queue",
            "group_playlist"
        ]
    );
    // One album: nothing to mix as albums.
    assert!(!keys(&menu(Family::Page, false)).contains(&"collection_shuffle_albums"));
    // A playlist is not added to a playlist; its menu goes on with its own rows.
    assert_eq!(
        keys(&menu(Family::Playlist, true)),
        [
            "pl_play",
            "pl_shuffle",
            "pl_shuffle_albums",
            "pl_next",
            "pl_queue"
        ]
    );
}

#[test]
fn every_menu_key_reads_back_as_its_choice() {
    for family in [Family::Group, Family::Page, Family::Playlist] {
        for (item, (choice, label, _)) in menu(family, true).iter().zip(CHOICES) {
            assert_eq!(choice_of(family, &item.key), Some(choice), "{}", item.key);
            assert_eq!(item.label, label);
        }
    }
    assert_eq!(choice_of(Family::Playlist, "pl_sort"), None);
    assert_eq!(choice_of(Family::Group, "collection_play"), None);
    assert_eq!(choice_of(Family::Page, "collection_playful"), None);
}

fn choice_of(family: Family, key: &str) -> Option<Choice> {
    choice(family, key)
}

#[test]
fn header_rows_per_page() {
    let labels = |s| {
        header_rows(s)
            .into_iter()
            .map(|i| i.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(Screen::Tracks), ["Play All", "Shuffle All"], "#163");
    assert_eq!(labels(Screen::Album), ["Play All", "Shuffle All"]);
    assert_eq!(labels(Screen::Artist), ["Play All", "Shuffle All"], "#245");
    assert_eq!(labels(Screen::Folders), ["Shuffle All"]);
    assert!(labels(Screen::Settings).is_empty());
    assert_eq!(header_choice(PLAY_ALL), Some(Choice::Play));
    assert_eq!(header_choice(SHUFFLE_ALL), Some(Choice::Shuffle));
    assert_eq!(header_choice("track:1"), None);
}

#[test]
fn music_lists_have_titles_and_play_what_they_show() {
    assert_eq!(list_title(RECENTLY_ADDED), Some("Recently Added"));
    assert_eq!(list_title(MOST_PLAYED), Some("Most Played"));
    assert_eq!(list_title("genre:Jazz"), None);
    let song = |name: &str, mtime| Track {
        path: format!("/m/{name}.flac").into(),
        title: name.into(),
        duration_ms: 200_000,
        mtime,
        online: true,
        ..Default::default()
    };
    let tracks = vec![song("old", 1), song("new", 2)];
    let mut m = AppModel::default();
    assert_eq!(list_songs(&m, &tracks, RECENTLY_ADDED), Some(vec![1, 0]));
    assert_eq!(list_songs(&m, &tracks, RECENTLY_PLAYED), Some(vec![]));
    m.play_stats.record(&tracks[0]);
    assert_eq!(list_songs(&m, &tracks, MOST_PLAYED), Some(vec![0]));
    assert_eq!(list_songs(&m, &tracks, ""), None);
}

#[test]
fn shuffle_all_on_songs_plays_every_song_shuffled() {
    let mut ui = Ui::default();
    let tracks: Vec<Track> = ["b", "a", "c"]
        .iter()
        .map(|n| Track {
            path: format!("/m/{n}.flac").into(),
            title: (*n).into(),
            online: true,
            ..Default::default()
        })
        .collect();
    let mut m = AppModel {
        screen: Screen::Tracks,
        ..Default::default()
    };
    let rows = ui.catalog_rows(&m, &tracks);
    assert_eq!(keys(&rows[..2]), [PLAY_ALL, SHUFFLE_ALL]);
    match ui.select_row(&mut m, &tracks, SHUFFLE_ALL) {
        Effect::PlayCollection {
            members, shuffle, ..
        } => {
            assert_eq!(members, [1, 0, 2], "Songs' A to Z order");
            assert_eq!(shuffle, ShuffleMode::Songs);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(m.screen, Screen::NowPlaying);
}

#[test]
fn play_all_on_an_artist_plays_the_albums_in_the_pages_order() {
    // The library's own order: by artist tag, then album title, so a guest's
    // song follows the others and the newer album comes first.
    let song = |artist: &str, album: &str, year, track| Track {
        path: format!("/m/{album}/{track}.flac").into(),
        filename: format!("{track}.flac"),
        title: format!("{album} {track}"),
        artist: artist.into(),
        album_artist: "Ann".into(),
        album: album.into(),
        year,
        track,
        online: true,
        ..Default::default()
    };
    let tracks = vec![
        song("Ann", "Bright", 2005, 1),
        song("Ann", "Bright", 2005, 2),
        song("Ann", "Old Days", 1990, 1),
        song("Ann", "Old Days", 1990, 3),
        song("Ann feat. Bo", "Old Days", 1990, 2),
    ];
    let mut ui = Ui::default();
    let mut m = AppModel {
        screen: Screen::Artist,
        ..Default::default()
    };
    m.navigation.filter = "artist:Ann".into();
    let rows = ui.catalog_rows(&m, &tracks);
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Play All", "Shuffle All", "Old Days", "Bright"],
        "oldest first"
    );
    match ui.select_row(&mut m, &tracks, PLAY_ALL) {
        Effect::PlayCollection { members, .. } => assert_eq!(members, [2, 4, 3, 0, 1]),
        other => panic!("{other:?}"),
    }
    // Shuffle All (#245): the same songs, shuffled song by song.
    m.screen = Screen::Artist;
    match ui.select_row(&mut m, &tracks, SHUFFLE_ALL) {
        Effect::PlayCollection {
            members, shuffle, ..
        } => {
            assert_eq!(members, [2, 4, 3, 0, 1]);
            assert_eq!(shuffle, reborn_core::ShuffleMode::Songs);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn only_play_and_shuffle_ask_for_the_whole_list() {
    let tracks = crate::tests::app(Screen::Tracks).library.tracks;
    for (key, asked) in [(PLAY_ALL, true), (SHUFFLE_ALL, true), ("track:3", false)] {
        let mut m = crate::tests::app(Screen::Tracks);
        match Ui::default().select_row(&mut m, &tracks, key) {
            Effect::PlayCollection { whole, .. } => assert_eq!(whole, asked, "{key}"),
            other => assert_eq!((other, asked), (Effect::Play(3), false)),
        }
    }
}

#[test]
fn the_smart_playlists_open_from_playlists_and_follow_plays_and_stars() {
    let song = |name: &str, n: u64| Track {
        path: format!("/m/{name}.flac").into(),
        title: name.into(),
        size: n,
        duration_ms: 200_000 + n * 1_000,
        added: n as i64,
        online: true,
        ..Default::default()
    };
    let mut ui = Ui::default();
    let mut m = AppModel {
        screen: Screen::Playlists,
        ..Default::default()
    };
    m.sources.push(reborn_core::Source {
        id: "internal".into(),
        kind: reborn_core::MediaSource::Internal,
        root: "/m".into(),
        online: true,
        mount: String::new(),
        mount_id: None,
    });
    m.library.tracks = vec![song("a", 1), song("b", 2), song("c", 3)];
    let tracks = m.library.tracks.clone();
    let labels = |ui: &Ui, m: &AppModel| -> Vec<String> {
        let rows = ui.rows(m, &tracks).into_iter();
        rows.map(|r| r.label).collect()
    };
    m.navigation.focus = 1;
    ui.model_action(&mut m, Action::Select);
    assert_eq!(
        labels(&ui, &m),
        [
            "My Top Rated",
            "Recently Added",
            "Recently Played",
            "Top 25 Most Played",
            "Never Played",
            "New Smart Playlist",
        ]
    );
    // A row that is no playlist has no menu.
    ui.model_action(&mut m, Action::ContextMenu);
    assert_eq!(m.navigation.modal, None);
    // Never Played, then a play: the song leaves the list on the screen.
    m.navigation.focus = 4;
    ui.model_action(&mut m, Action::Select);
    assert_eq!(ui.list_title(&m), "Never Played");
    assert_eq!(labels(&ui, &m)[2..], ["c", "b", "a"]);
    m.play_stats.record(&tracks[1]);
    assert_eq!(labels(&ui, &m)[2..], ["c", "a"]);
    ui.model_action(&mut m, Action::Back);
    assert_eq!((m.screen, m.navigation.focus), (Screen::Playlists, 4));
    m.navigation.focus = 0;
    ui.model_action(&mut m, Action::Select);
    assert!(labels(&ui, &m).is_empty());
    assert!(crate::views_library::empty_catalog_copy(&m).contains("No Top Songs Yet"));
    for (n, stars) in [(0, 4), (1, 3), (2, 5)] {
        m.marks.rate(&tracks[n], stars);
    }
    assert_eq!(
        labels(&ui, &m)[2..],
        ["c", "a"],
        "the best first, not three"
    );
    // Up Next takes the list in its order.
    let Effect::PlayCollection { members, .. } = ui.select_row(&mut m, &tracks, PLAY_ALL) else {
        panic!("Play All plays the list");
    };
    assert_eq!(members, [2, 0]);
}

#[test]
fn top_25_holds_twenty_five() {
    let mut m = AppModel::default();
    let tracks: Vec<Track> = (0..40)
        .map(|n| Track {
            path: format!("/m/{n}").into(),
            duration_ms: 200_000,
            online: true,
            ..Default::default()
        })
        .collect();
    for (n, track) in tracks.iter().enumerate() {
        for _ in 0..=n {
            m.play_stats.record(track);
        }
    }
    let top = list_songs(&m, &tracks, TOP_25).unwrap();
    assert_eq!(top, (15..40).rev().collect::<Vec<_>>());
}

#[test]
fn opened_again_the_smart_playlists_stand_at_the_row_they_were_left_at() {
    let tracks = [];
    let mut ui = Ui::default();
    let mut m = AppModel::default();
    let turn = |ui: &mut Ui, m: &mut AppModel, clicks: usize| {
        for _ in 0..clicks {
            ui.model_action(m, Action::NavigateDown);
        }
        let row = &ui.rows(m, &tracks)[m.navigation.focus];
        row.label.clone()
    };
    Ui::go(&mut m, Screen::Playlists, "");
    assert_eq!(turn(&mut ui, &mut m, 1), "Smart Playlists");
    ui.model_action(&mut m, Action::Select);
    assert_eq!(turn(&mut ui, &mut m, 3), "Top 25 Most Played");
    ui.model_action(&mut m, Action::Select);
    ui.model_action(&mut m, Action::Home);
    assert_eq!(m.screen, Screen::Home);

    Ui::go(&mut m, Screen::Playlists, "");
    assert_eq!(turn(&mut ui, &mut m, 0), "Smart Playlists");
    ui.model_action(&mut m, Action::Select);
    assert_eq!(turn(&mut ui, &mut m, 0), "Top 25 Most Played");
    assert_eq!(turn(&mut ui, &mut m, 1), "Never Played");
    // The own lists and this row stand below the ready ones.
    assert_eq!(turn(&mut ui, &mut m, 3), "New Smart Playlist");
}
