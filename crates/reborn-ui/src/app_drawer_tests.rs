use super::*;
use reborn_core::{
    apps::{AppRequest, Apps},
    Action, Effect,
};

fn model(count: usize) -> AppModel {
    let app = |n: usize| App {
        id: format!("app{n}"),
        name: format!("App {n}"),
        ..App::default()
    };
    let mut m = AppModel::default();
    let offered = App {
        from: Some("/media/sd/Apps/chess".into()),
        ..app(99)
    };
    m.platform.snapshot.apps = Some(Apps {
        apps: (0..count).map(app).chain([offered]).collect(),
        ..Apps::default()
    });
    m.screen = Screen::Home;
    m
}

fn labels(ui: &Ui, m: &AppModel) -> Vec<String> {
    let rows = page(ui, m).rows;
    rows.into_iter().map(|r| r.label).collect()
}

#[test]
fn holding_back_on_home_shows_the_drawer_and_elsewhere_goes_home() {
    let (mut ui, mut m) = (Ui::default(), model(2));
    ui.action(&mut m, &[], Action::Home);
    assert!(ui.on_drawer(&m));
    assert_eq!(
        labels(&ui, &m),
        ["Reborn", "App 0", "App 1", "Get Apps", "All Apps"],
        "what is only on a storage is not installed"
    );
    ui.action(&mut m, &[], Action::Home);
    assert_eq!(m.screen, Screen::Home);
    ui.action(&mut m, &[], Action::Home);
    ui.action(&mut m, &[], Action::Back);
    assert_eq!(m.screen, Screen::Home);
    m.screen = Screen::Settings;
    ui.action(&mut m, &[], Action::Home);
    assert_eq!(m.screen, Screen::Home);
}

#[test]
fn a_player_without_apps_says_nothing_of_them() {
    let (mut ui, mut m) = (Ui::default(), model(0));
    m.platform.snapshot.apps = None;
    ui.action(&mut m, &[], Action::Home);
    assert_eq!(m.screen, Screen::Home);
    assert!(ui
        .home_menu_places(&m)
        .iter()
        .all(|(key, _)| *key != "apps"));
}

#[test]
fn the_wheel_chooses_an_app_which_select_opens() {
    let (mut ui, mut m) = (Ui::default(), model(2));
    ui.open_drawer(&mut m, None);
    ui.action(&mut m, &[], Action::WheelClockwise(1));
    ui.action(&mut m, &[], Action::WheelClockwise(1));
    assert_eq!(m.navigation.focus, 2);
    let effect = ui.action(&mut m, &[], Action::Select);
    assert_eq!(effect, Effect::Apps(AppRequest::Open("app1".into())));
    ui.action(&mut m, &[], Action::ContextMenu);
    assert_eq!(
        m.navigation.filter, "apps:id:app1",
        "holding Select: its page"
    );
}

#[test]
fn an_app_that_was_left_has_the_focus() {
    let (ui, mut m) = (Ui::default(), model(9));
    ui.open_drawer(&mut m, Some("app7"));
    assert_eq!(m.navigation.focus, 8);
    ui.open_drawer(&mut m, Some("gone"));
    assert_eq!(m.navigation.focus, 0);
}

#[test]
fn the_focused_tile_is_always_on_the_screen() {
    for count in 1..30 {
        for focus in 0..count {
            let (x, y) = place(focus, first_column(focus, count) as f32);
            assert!(x >= 0. && x + TILE <= WIDTH, "{focus} of {count}: {x}");
            assert!(y >= 0. && y + TILE < HEIGHT);
        }
    }
}

#[test]
fn nothing_else_happens_while_an_app_opens() {
    let (mut ui, mut m) = (Ui::default(), model(1));
    ui.open_drawer(&mut m, Some("app0"));
    let before = ui.draw(&m, &[], false).len();
    ui.start_launch(&m, "app0");
    assert!(ui.draw(&m, &[], false).len() > before);
    ui.action(&mut m, &[], Action::Back);
    assert!(ui.on_drawer(&m));
    assert!(!ui.launched() && !ui.end_launch(false));
    assert!(ui.end_launch(true), "the platform refused");
    ui.action(&mut m, &[], Action::Back);
    assert_eq!(m.screen, Screen::Home);
}

#[test]
fn an_icon_is_asked_for_until_it_is_there() {
    let (mut ui, mut m) = (Ui::default(), model(1));
    if let Some(app) = m.platform.snapshot.apps.as_mut().unwrap().apps.first_mut() {
        app.icon = Some("/data/apps/app0/app/icon.png".into());
    }
    ui.open_drawer(&mut m, None);
    ui.draw(&m, &[], false);
    let wanted = ui.take_wanted_icons();
    assert_eq!(wanted.len(), 1);
    assert!(ui.is_icon(wanted[0].0));
    ui.set_resident_thumbs(wanted.iter().map(|(key, _)| *key));
    let frame = ui.draw(&m, &[], false);
    assert!(frame.iter().any(|q| q.tex == Tex::Thumb(wanted[0].0)));
    assert!(ui.take_wanted_icons().is_empty());
}

#[test]
fn a_letter_reads_on_its_tile_in_both_looks() {
    for tint in TINTS {
        for shown in [tint, light::light(tint)] {
            let contrast = 1.05 / (light::luminance(shown) + 0.05);
            assert!(contrast >= 3., "{shown:08X}: {contrast}");
        }
    }
}
