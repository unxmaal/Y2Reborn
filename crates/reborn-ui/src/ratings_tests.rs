use super::*;
use crate::tests::{app, radios};

fn choose(ui: &mut Ui, m: &mut AppModel, key: &str) -> Vec<String> {
    let tracks = m.library.tracks.clone();
    assert!(ui.focus_menu_row(m, &tracks, key), "no {key}");
    assert_eq!(ui.model_action(m, Action::Select), Effect::None);
    let rows = ui.modal_rows_public(m, &tracks);
    rows.into_iter().map(|r| r.label).collect()
}

#[test]
fn a_song_is_rated_with_the_wheel_from_now_playing() {
    let (mut ui, mut m) = (radios(), app(Screen::NowPlaying));
    let song = m.current().unwrap().clone();
    ui.model_action(&mut m, Action::ContextMenu);
    let picker = choose(&mut ui, &mut m, ROW);
    assert_eq!(picker, ["No Rating", "★", "★★", "★★★", "★★★★", "★★★★★"]);
    // A turn more than there are stars stays at five.
    for _ in 0..7 {
        ui.model_action(&mut m, Action::WheelClockwise(1));
    }
    assert_eq!(m.marks.stars(&song), 0, "not before Select");
    assert_eq!(ui.model_action(&mut m, Action::Select), Effect::SaveSoon);
    assert_eq!(m.marks.stars(&song), 5);
    assert_eq!(
        (m.screen, m.navigation.modal.clone()),
        (Screen::NowPlaying, None)
    );

    // It opens on the stars given: Back and a quick Select change nothing.
    for leave in [Action::Back, Action::Select] {
        ui.model_action(&mut m, Action::ContextMenu);
        let row = ui
            .modal_rows_public(&m, &[])
            .into_iter()
            .find(|r| r.key == ROW);
        assert_eq!(row.unwrap().secondary, "★★★★★");
        choose(&mut ui, &mut m, ROW);
        assert_eq!(m.navigation.modal_focus, 5);
        ui.model_action(&mut m, leave);
        assert_eq!(m.marks.stars(&song), 5);
    }
}

#[test]
fn a_song_is_rated_from_its_list_and_the_list_shows_it() {
    let (mut ui, mut m) = (radios(), app(Screen::Tracks));
    m.navigation.focus = 3;
    ui.model_action(&mut m, Action::ContextMenu);
    let key = m.navigation.context_key.clone().unwrap();
    let index: usize = key.strip_prefix("track:").unwrap().parse().unwrap();
    choose(&mut ui, &mut m, ROW);
    for _ in 0..3 {
        ui.model_action(&mut m, Action::WheelClockwise(1));
    }
    ui.model_action(&mut m, Action::Select);
    let rated = m.library.tracks[index].clone();
    let all: Vec<u8> = m.library.tracks.iter().map(|t| m.marks.stars(t)).collect();
    assert_eq!(all.iter().filter(|n| **n > 0).count(), 1, "only that song");
    assert_eq!(
        (label(&m, &rated), m.screen),
        ("★★★☆☆".into(), Screen::Tracks)
    );
    m.marks.rate(&rated, 0);
    assert_eq!(label(&m, &rated), "", "no stars, no room taken");
}

#[test]
fn the_picker_opens_on_the_stars_of_the_tags_and_can_take_them_away() {
    let (mut ui, mut m) = (radios(), app(Screen::NowPlaying));
    let at = m.queue_position;
    m.queue[at].tag_rating = Some(80);
    let song = m.queue[at].clone();
    assert_eq!(label(&m, &song), "★★★★☆");
    ui.model_action(&mut m, Action::ContextMenu);
    choose(&mut ui, &mut m, ROW);
    assert_eq!(m.navigation.modal_focus, 4);
    for _ in 0..4 {
        ui.model_action(&mut m, Action::WheelCounterClockwise(1));
    }
    assert_eq!(ui.model_action(&mut m, Action::Select), Effect::SaveSoon);
    assert_eq!(label(&m, &song), "");
}

#[test]
fn a_station_has_no_rating() {
    let (mut ui, mut m) = (radios(), app(Screen::NowPlaying));
    m.queue[m.queue_position].source_id = reborn_core::RADIO_SOURCE.into();
    ui.model_action(&mut m, Action::ContextMenu);
    let rows = ui.modal_rows_public(&m, &[]);
    assert!(!rows.is_empty() && rows.iter().all(|r| r.key != ROW));
}

#[test]
fn stars_are_given_with_the_time_only_once_the_clock_is_set() {
    for set in [false, true] {
        let (mut ui, mut m) = (radios(), app(Screen::NowPlaying));
        m.smart.clock_is_set(set);
        ui.model_action(&mut m, Action::ContextMenu);
        choose(&mut ui, &mut m, ROW);
        ui.model_action(&mut m, Action::WheelClockwise(1));
        ui.model_action(&mut m, Action::Select);
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
        let marks = serde_json::to_value(&m.marks).unwrap();
        let mark = marks["songs"].as_object().unwrap().values().next().unwrap();
        let near = mark
            .get("at")
            .and_then(|at| at.as_i64())
            .map(|at| (now - at).abs() < 60);
        assert_eq!(near, set.then_some(true), "{mark}");
    }
}

#[test]
fn a_rated_song_an_app_keeps_has_its_cloud_before_the_stars() {
    let (ui, mut m) = (radios(), app(Screen::Tracks));
    let sprite = crate::canvas::Icon::Cloud.fit(16.).0;
    let clouds = |m: &AppModel| -> Vec<f32> {
        let quads = ui.draw(m, &m.library.tracks, false);
        let found = quads.iter().filter(|q| q.src == sprite);
        found.map(|q| q.x + q.w).collect()
    };
    assert!(clouds(&m).is_empty());
    for stars in [0, 5] {
        m.library.tracks[1].path = "/sd/App Music/media-sync/1.flac".into();
        let song = m.library.tracks[1].clone();
        m.marks.rate(&song, stars);
        let end = crate::theme::WIDTH - 40. - words_width(&m, &song);
        let found = clouds(&m);
        assert_eq!(found.len(), 1);
        assert!(found[0] <= end, "{stars} stars: {found:?} and {end}");
    }
}
