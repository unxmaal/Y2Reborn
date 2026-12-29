use super::*;
use crate::{Levels, Spectrum};
use reborn_core::{Modal, PlaybackState, Track};

fn playing() -> AppModel {
    let mut m = AppModel {
        screen: Screen::NowPlaying,
        playback: PlaybackState::Playing,
        ..Default::default()
    };
    m.queue = vec![Track {
        title: "Orbit".into(),
        duration_ms: 60_000,
        ..Default::default()
    }];
    m
}

fn loud(ui: &mut Ui) {
    let heard = Spectrum {
        bands: [0.9; BANDS],
        ..Default::default()
    };
    ui.set_heard(Some(Levels::default()));
    ui.set_spectrum(Some(heard));
}

fn opened() -> (Ui, AppModel) {
    let (mut ui, mut m) = (Ui::default(), playing());
    ui.action(&mut m, &[], Action::ContextMenu);
    assert_eq!(m.navigation.modal, Some(Modal::ContextMenu));
    let rows = ui.playing_rows(&m, &[]);
    m.navigation.modal_focus = rows.iter().position(|r| r.key == "visualizer").unwrap();
    ui.action(&mut m, &[], Action::Select);
    assert_eq!(m.screen, Screen::Visualizer);
    assert_eq!(m.navigation.modal, None);
    (ui, m)
}

#[test]
fn it_opens_from_the_menu_select_changes_it_and_back_leaves_it() {
    let (mut ui, mut m) = opened();
    let orbits = ui.draw(&m, &[], false).len();
    assert_eq!(ui.action(&mut m, &[], Action::Select), Effect::None);
    assert_ne!(ui.draw(&m, &[], false).len(), orbits, "the hexagons");
    ui.action(&mut m, &[], Action::Select);
    assert_eq!(ui.draw(&m, &[], false).len(), orbits, "and round again");
    ui.action(&mut m, &[], Action::Back);
    assert_eq!(m.screen, Screen::NowPlaying);
    ui.draw(&m, &[], false);
    assert!(!ui.shows_spectrum(), "no longer measured");
}

#[test]
fn each_song_brings_the_next_pattern_until_one_is_chosen() {
    let (mut ui, mut m) = opened();
    let song = |m: &mut AppModel, path: &str| m.queue[0].path = path.into();
    let orbits = ui.draw(&m, &[], false).len();
    assert_eq!(ui.draw(&m, &[], false).len(), orbits, "the same song");
    song(&mut m, "/b");
    let hexagons = ui.draw(&m, &[], false).len();
    assert_ne!(hexagons, orbits, "another song");
    m.queue.clear();
    assert_eq!(ui.draw(&m, &[], false).len(), hexagons, "none for a moment");
    m.queue = playing().queue;
    song(&mut m, "/b");
    assert_eq!(
        ui.draw(&m, &[], false).len(),
        hexagons,
        "the same one again"
    );
    // Select goes on from what is shown, and that stays.
    ui.action(&mut m, &[], Action::Select);
    for path in ["/b", "/c", "/d"] {
        song(&mut m, path);
        assert_eq!(ui.draw(&m, &[], false).len(), orbits, "{path}: chosen");
    }
    ui.action(&mut m, &[], Action::Back);
    let (_, fresh) = opened();
    m.navigation = fresh.navigation;
    m.screen = Screen::NowPlaying;
    ui.visualizer_menu(&mut m, "visualizer");
    assert_eq!(ui.draw(&m, &[], false).len(), orbits, "opened again");
    song(&mut m, "/e");
    assert_eq!(
        ui.draw(&m, &[], false).len(),
        hexagons,
        "and by itself again"
    );
}

#[test]
fn the_wheel_and_the_playback_buttons_work_as_on_now_playing() {
    let (mut ui, mut m) = opened();
    for action in [
        Action::WheelClockwise(1),
        Action::WheelCounterClockwise(1),
        Action::PlayPause,
        Action::NextTrack,
    ] {
        let mut there = playing();
        let want = Ui::default().action(&mut there, &[], action);
        assert_eq!(ui.action(&mut m, &[], action), want, "{action:?}");
        assert_eq!(m.screen, Screen::Visualizer);
    }
}

#[test]
fn it_moves_with_the_music_and_rests_without() {
    let (mut ui, mut m) = opened();
    for filter in ["", HEXAGONS] {
        m.navigation.filter = filter.into();
        *ui.visual.get_mut() = Visual::default();
        ui.set_heard(None);
        ui.set_spectrum(None);
        let still = ui.draw(&m, &[], false);
        assert!(ui.shows_spectrum() && !ui.animating(), "{filter}: at rest");
        assert_eq!(ui.draw(&m, &[], false), still, "{filter}: a still picture");
        loud(&mut ui);
        crate::titles::later(std::time::Duration::from_millis(60));
        assert_ne!(ui.draw(&m, &[], false), still, "{filter}");
        assert!(ui.animating());
    }
}

#[test]
fn it_is_cheap_enough_and_stays_whole_at_any_loudness() {
    let (mut ui, mut m) = opened();
    for filter in ["", HEXAGONS] {
        m.navigation.filter = filter.into();
        loud(&mut ui);
        let quads = ui.draw(&m, &[], true);
        assert!(quads.len() < 450, "{filter}: {} pieces", quads.len());
        assert!(quads
            .iter()
            .all(|q| q.w.is_finite() && q.h >= 0. && q.w >= 0.));
    }
}

#[test]
fn a_colour_turns_all_the_way_round_and_grey_stays() {
    let orange = 0xFF96_5AFF;
    let round = (0..4).fold(orange, |c, _| turned(c, PI / 8.));
    assert_ne!(round, orange);
    assert_eq!(turned(orange, TAU), orange);
    assert_eq!(turned(0x8080_80FF, 1.), 0x8080_80FF);
}
