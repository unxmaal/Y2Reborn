//! Own smart playlists through the menus, with the wheel and Select alone.
use super::*;
use reborn_core::Action;

fn setup() -> (Ui, AppModel) {
    let mut m = AppModel::default();
    m.sources = vec![];
    m.library.tracks = (0..60)
        .map(|n: usize| Track {
            id: n as i64 + 1,
            path: format!("/m/{n}.flac").into(),
            filename: format!("{n}.flac"),
            title: format!("Song {n:02}"),
            artist: ["Ana", "The Bens", "Cleo"][n % 3].into(),
            genre: ["Jazz", "Rock"][n % 2].into(),
            year: 1990 + (n % 4) as u16,
            duration_ms: 200_000,
            codec: "flac".into(),
            online: true,
            ..Default::default()
        })
        .collect();
    let ui = Ui::default();
    m.screen = Screen::Playlists;
    m.navigation.filter = "smart".into();
    let tracks = m.library.tracks.clone();
    ui.normalize(&mut m, &tracks);
    (ui, m)
}
fn labels(ui: &Ui, m: &AppModel) -> Vec<String> {
    let rows = ui.playlist_rows(m, &m.library.tracks);
    rows.into_iter().map(|r| r.label).collect()
}
/// Turn to the row called `label` and press Select.
fn choose(ui: &mut Ui, m: &mut AppModel, label: &str) -> Effect {
    let rows = labels(ui, m);
    let place = rows.iter().position(|l| l == label);
    let place = place.unwrap_or_else(|| panic!("{label} is not in {rows:?}"));
    while m.navigation.focus < place {
        ui.model_action(m, Action::WheelClockwise(1));
    }
    while m.navigation.focus > place {
        ui.model_action(m, Action::WheelCounterClockwise(1));
    }
    ui.model_action(m, Action::Select)
}
fn make(ui: &mut Ui, m: &mut AppModel, steps: &[&str]) -> Effect {
    let mut last = Effect::None;
    for step in steps {
        last = choose(ui, m, step);
    }
    last
}

#[test]
fn a_list_is_made_in_four_presses_and_shows_its_songs() {
    let (mut ui, mut m) = setup();
    let saved = make(
        &mut ui,
        &mut m,
        &["New Smart Playlist", "Genre", "Is", "Jazz"],
    );
    assert_eq!(saved, Effect::SaveSoon);
    let rows = ui.playlist_rows(&m, &m.library.tracks);
    assert_eq!(rows[0].secondary, "30 songs");
    assert_eq!(rows[1].label, "Genre is Jazz");
    assert_eq!(ui.list_title(&m), "Genre is Jazz", "named by its rule");
    choose(&mut ui, &mut m, "Show Songs");
    assert_eq!(
        (m.screen, ui.list_title(&m).as_str()),
        (Screen::Tracks, "Genre is Jazz")
    );
    assert_eq!(
        ui.row_count(&m, &m.library.tracks),
        32,
        "with Play All and Shuffle All"
    );
    // Back leads over the list's page to Smart Playlists, not through the choices.
    ui.model_action(&mut m, Action::Back);
    assert_eq!(labels(&ui, &m)[0], "Show Songs");
    ui.model_action(&mut m, Action::Back);
    assert_eq!(m.navigation.filter, "smart");
    let own = labels(&ui, &m);
    assert_eq!(own[5..], ["Genre is Jazz", "New Smart Playlist"]);
}

#[test]
fn rules_are_added_changed_and_removed_and_a_choice_opens_on_what_holds() {
    let (mut ui, mut m) = setup();
    make(
        &mut ui,
        &mut m,
        &["New Smart Playlist", "Genre", "Is", "Jazz"],
    );
    make(&mut ui, &mut m, &["Add Rule", "Year", "Is after", "1991"]);
    let count = |ui: &Ui, m: &AppModel| ui.playlist_rows(m, &m.library.tracks)[0].secondary.clone();
    assert_eq!(count(&ui, &m), "15 songs");
    choose(&mut ui, &mut m, "Songs Match");
    assert_eq!(count(&ui, &m), "45 songs", "any rule is enough");
    // Three presses of Select change nothing: each page opens on what holds.
    let before = m.smart.get("y2-1").cloned();
    choose(&mut ui, &mut m, "Year is after 1991");
    for _ in 0..3 {
        ui.model_action(&mut m, Action::Select);
    }
    assert_eq!(m.smart.get("y2-1"), before.as_ref());
    assert_eq!(labels(&ui, &m)[0], "Show Songs");
    make(&mut ui, &mut m, &["Genre is Jazz", "Remove This Rule"]);
    assert_eq!(labels(&ui, &m)[1..3], ["Year is after 1991", "Add Rule"]);
    // The last rule cannot go; the list itself can.
    choose(&mut ui, &mut m, "Year is after 1991");
    assert!(!labels(&ui, &m).contains(&"Remove This Rule".to_owned()));
}

#[test]
fn limit_and_order_go_together() {
    let (mut ui, mut m) = setup();
    for n in 0..60 {
        let song = m.library.tracks[n].clone();
        m.marks.rate(&song, (n % 6) as u8);
    }
    make(
        &mut ui,
        &mut m,
        &["New Smart Playlist", "Rating", "Is more than", "★★★☆☆"],
    );
    make(&mut ui, &mut m, &["Limit", "10 Songs"]);
    let songs = |m: &AppModel| songs(m, &m.library.tracks, "own:y2-1").unwrap();
    assert_eq!(songs(&m).len(), 10);
    assert!(songs(&m).iter().all(|n| n % 6 == 5), "the best rated stay");
    make(&mut ui, &mut m, &["Order", "Lowest Rated First"]);
    assert!(songs(&m).iter().all(|n| n % 6 == 4));
    make(&mut ui, &mut m, &["Limit", "No Limit"]);
    assert_eq!(songs(&m).len(), 20);
    assert_eq!(songs(&m)[0] % 6, 4, "the order stays without the limit");
    make(&mut ui, &mut m, &["Order", "As in Songs"]);
    assert!(songs(&m).is_sorted());
    // A new rating changes the list at once.
    let song = m.library.tracks[0].clone();
    m.marks.rate(&song, 5);
    assert_eq!(songs(&m).len(), 21);
}

#[test]
fn words_are_typed_and_the_menu_renames_and_deletes() {
    let (mut ui, mut m) = setup();
    make(
        &mut ui,
        &mut m,
        &["New Smart Playlist", "Artist", "Contains"],
    );
    let tracks = m.library.tracks.clone();
    assert!(ui.keyboard.is_some());
    ui.keyboard = None;
    ui.smart_typed(
        &mut m,
        &tracks,
        &keyboard::Purpose::SmartValue,
        "BEN".into(),
    );
    assert_eq!(ui.playlist_rows(&m, &tracks)[0].secondary, "20 songs");
    ui.model_action(&mut m, Action::Back);
    let key = "list:own:y2-1";
    let menu = Ui::smart_menu(&m, key).unwrap();
    assert!(menu.iter().any(|r| r.label == "Edit Rules"));
    ui.smart_menu_action(&mut m, &tracks, key, "smart_name");
    ui.keyboard = None;
    ui.smart_typed(
        &mut m,
        &tracks,
        &keyboard::Purpose::SmartName,
        "Friends".into(),
    );
    assert!(labels(&ui, &m).contains(&"Friends".to_owned()));
    ui.smart_menu_action(&mut m, &tracks, key, "smart_ask");
    assert_eq!(choose(&mut ui, &mut m, "Keep It"), Effect::None);
    assert!(m.smart.get("y2-1").is_some());
    ui.smart_menu_action(&mut m, &tracks, key, "smart_ask");
    assert_eq!(choose(&mut ui, &mut m, "Delete"), Effect::SaveSoon);
    assert_eq!(m.navigation.filter, "smart");
    assert!(m.smart.get("y2-1").is_none());
}

/// Without a set clock a list that asks for days says so, and never shows wrong songs.
#[test]
fn a_list_that_asks_for_days_says_when_the_clock_is_not_set() {
    let (mut ui, mut m) = setup();
    let played = m.library.tracks[7].clone();
    m.play_stats.record(&played);
    make(
        &mut ui,
        &mut m,
        &[
            "New Smart Playlist",
            "Last Played",
            "In the last",
            "30 Days",
        ],
    );
    let rows = ui.playlist_rows(&m, &m.library.tracks);
    assert!(
        rows[0].secondary.starts_with("0 songs · 1 left out"),
        "{}",
        rows[0].secondary
    );
    assert_eq!(empty(&m, "own:y2-1").unwrap().0, "The Clock Isn't Set");
    m.smart.clock_is_set(true);
    let now = m.smart.now().unwrap();
    m.play_stats.stamp(&played.path, false, now - 86_400);
    let rows = ui.playlist_rows(&m, &m.library.tracks);
    assert_eq!(rows[0].secondary, "1 song");
}

#[test]
fn every_page_and_rule_has_words_and_filters_read_back() {
    for (n, (field, _)) in FIELDS.iter().enumerate() {
        for op in 0..ops(*field).len() {
            let at = At {
                page: Page::Value,
                rule: 2,
                field: n,
                op,
                id: "from:a:computer".into(),
            };
            assert_eq!(At::read(&at.filter()), Some(at.clone()));
            let key = match field {
                Field::Text(_) => "sv:a:b".to_owned(),
                Field::Number(_) => "sn:3000000".into(),
                Field::Time(_) => span_key(3, Unit::Weeks),
            };
            let rule = made(&at, &key).unwrap();
            assert_eq!(parts(&rule), Some((n, op, key)));
            assert!(rule_text(&rule).len() > 5);
        }
    }
    for bad in [
        "smart",
        "smart:",
        "smart:value:0:99:0:a",
        "smart:moon:0:0:0:a",
        "smart:op:0:0:9:a",
    ] {
        assert_eq!(At::read(bad), None, "{bad}");
    }
}
