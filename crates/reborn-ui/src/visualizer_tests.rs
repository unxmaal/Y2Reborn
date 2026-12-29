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
        wave: std::array::from_fn(|i| (i as f32 * 2.4).sin()),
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

fn shown(ui: &Ui, m: &AppModel) -> &'static str {
    PATTERNS[ui.pattern(m)].0
}

#[test]
fn it_opens_from_the_menu_select_goes_through_all_and_back_leaves_it() {
    let (mut ui, mut m) = opened();
    let mut seen = vec![];
    for (name, _) in PATTERNS {
        assert_eq!(shown(&ui, &m), name);
        loud(&mut ui);
        seen.push(ui.draw(&m, &[], false));
        assert_eq!(ui.action(&mut m, &[], Action::Select), Effect::None);
    }
    assert_eq!(shown(&ui, &m), "blocks", "and round again");
    for (i, one) in seen.iter().enumerate() {
        assert!(!seen[i + 1..].contains(one), "{} is its own", PATTERNS[i].0);
    }
    ui.action(&mut m, &[], Action::Back);
    assert_eq!(m.screen, Screen::NowPlaying);
    ui.draw(&m, &[], false);
    assert!(!ui.shows_spectrum(), "no longer measured");
}

#[test]
fn each_song_brings_the_next_pattern_until_one_is_chosen() {
    let (mut ui, mut m) = opened();
    let song = |m: &mut AppModel, path: &str| m.queue[0].path = path.into();
    assert_eq!(
        [shown(&ui, &m), shown(&ui, &m)],
        ["blocks"; 2],
        "the same song"
    );
    song(&mut m, "/b");
    assert_eq!(shown(&ui, &m), "orbits", "another song");
    m.queue.clear();
    assert_eq!(shown(&ui, &m), "orbits", "none for a moment");
    m.queue = playing().queue;
    song(&mut m, "/b");
    assert_eq!(shown(&ui, &m), "orbits", "the same one again");
    // Select goes on from what is shown, and that stays.
    ui.action(&mut m, &[], Action::Select);
    for path in ["/b", "/c", "/d"] {
        song(&mut m, path);
        assert_eq!(shown(&ui, &m), "scope", "{path}: chosen");
    }
    ui.action(&mut m, &[], Action::Back);
    let (_, fresh) = opened();
    m.navigation = fresh.navigation;
    m.screen = Screen::NowPlaying;
    ui.visualizer_menu(&mut m, "visualizer");
    assert_eq!(shown(&ui, &m), "blocks", "opened again");
    for (name, _) in PATTERNS.iter().skip(1).chain(&PATTERNS[..1]) {
        song(&mut m, &format!("/{name}"));
        assert_eq!(shown(&ui, &m), *name, "by itself again, through all");
    }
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
    for (filter, _) in PATTERNS {
        m.navigation.filter = filter.into();
        *ui.visual.get_mut() = Visual::default();
        ui.fire = Default::default();
        ui.set_heard(None);
        ui.set_spectrum(None);
        let still = ui.draw(&m, &[], false);
        assert!(ui.shows_spectrum() && !ui.animating(), "{filter}: at rest");
        assert_eq!(ui.draw(&m, &[], false), still, "{filter}: a still picture");
        loud(&mut ui);
        crate::titles::later(std::time::Duration::from_millis(60));
        assert_ne!(ui.draw(&m, &[], false), still, "{filter}");
        assert!(ui.animating());
        // Paused: it comes to rest by itself.
        ui.set_heard(None);
        ui.set_spectrum(None);
        let moving = (0..100).take_while(|_| {
            crate::titles::later(std::time::Duration::from_millis(60));
            ui.draw(&m, &[], false);
            ui.animating()
        });
        assert!(moving.count() < 60, "{filter}: at rest within four seconds");
        let rests = ui.draw(&m, &[], false);
        crate::titles::later(std::time::Duration::from_secs(1));
        assert_eq!(ui.draw(&m, &[], false), rests, "{filter}: paused");
    }
}

#[test]
fn the_blocks_stand_as_high_as_the_music_and_wear_the_skins_colours() {
    let (mut ui, mut m) = opened();
    m.navigation.filter = "blocks".into();
    let lit = |ui: &Ui, m: &AppModel, colour: u32| {
        let quads = ui.draw(m, &[], false);
        quads.iter().filter(|q| q.color == colour).count()
    };
    assert_eq!(lit(&ui, &m, color::TEXT), 0, "silent: no cap");
    let mut heard = Spectrum::default();
    (heard.bands[0], heard.bands[5]) = (1., 0.5);
    ui.set_spectrum(Some(heard));
    ui.draw(&m, &[], false);
    ui.set_spectrum(Some(Spectrum::default()));
    crate::titles::later(std::time::Duration::from_millis(200));
    assert_eq!(lit(&ui, &m, color::TEXT), 2, "the caps stay above the bars");
}

#[test]
fn it_is_cheap_enough_and_stays_whole_at_any_loudness() {
    let (mut ui, mut m) = opened();
    for (filter, _) in PATTERNS {
        m.navigation.filter = filter.into();
        loud(&mut ui);
        let quads = ui.draw(&m, &[], true);
        assert!(quads.len() < 450, "{filter}: {} pieces", quads.len());
        let whole = |q: &Quad| q.warp.as_ref().is_none_or(|w| patterns::convex(&w.corners));
        assert!(quads.iter().all(whole), "{filter}: a crossed piece");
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

/// Prints what each one costs: pieces, and pixels as a share of the screen.
#[test]
fn the_new_ones_cost_no_more_than_the_orbits() {
    let (mut ui, mut m) = opened();
    let mut cost = |name: &str| {
        m.navigation.filter = name.into();
        let mut most = (0, 0.);
        for _ in 0..6 {
            loud(&mut ui);
            crate::titles::later(std::time::Duration::from_millis(170));
            let quads = ui.draw(&m, &[], true);
            let pixels: f32 = quads.iter().map(area).sum();
            most = (quads.len().max(most.0), pixels.max(most.1));
        }
        println!(
            "{name}: {} pieces, {:.1} screens",
            most.0,
            most.1 / WIDTH / HEIGHT
        );
        most
    };
    let orbits = cost("orbits");
    for (name, _) in PATTERNS {
        let (_, pixels) = cost(name);
        assert!(pixels <= orbits.1 * 1.05, "{name}");
    }
}

/// How much of a piece is on the screen, counted at every eighth pixel.
fn area(q: &Quad) -> f32 {
    let (x, y, w, h) = (q.x, q.y, q.w, q.h);
    let corners = match &q.warp {
        Some(warp) => warp.corners,
        None => [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
    };
    let inside = |at: [f32; 2]| {
        let side = |i: usize| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            (b[0] - a[0]) * (at[1] - a[1]) - (b[1] - a[1]) * (at[0] - a[0])
        };
        (0..4).all(|i| side(i) >= 0.) || (0..4).all(|i| side(i) <= 0.)
    };
    let steps = |end: f32| (0..(end / 8.) as usize).map(|i| 8. * i as f32 + 4.);
    let hits = steps(HEIGHT).flat_map(|y| steps(WIDTH).map(move |x| [x, y]));
    64. * hits.filter(|at| inside(*at)).count() as f32
}
