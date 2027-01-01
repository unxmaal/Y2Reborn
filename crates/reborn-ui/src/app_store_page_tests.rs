//! Get Apps: its list, search, categories and an app's pages.
use super::*;
use reborn_core::apps::{App, AppRequest};
use reborn_core::{Action, Effect};

fn model() -> AppModel {
    let mut m = AppModel::default();
    m.platform.snapshot.apps = Some(Apps::default());
    m
}

fn select(ui: &mut Ui, m: &mut AppModel, key: &str) -> Effect {
    let rows = ui.rows(m, &[]);
    m.navigation.focus = rows
        .iter()
        .position(|r| r.key == key)
        .unwrap_or_else(|| panic!("{key} not in {rows:?}"));
    ui.model_action(m, Action::Select)
}

fn with_store(ui: &mut Ui, m: &mut AppModel) {
    ui.wifi.status = crate::WifiStatus::Connected("Home".into());
    ui.app_store.list = StoreList::Ready;
    ui.app_store.apps = vec![StoreApp {
        id: "chess".into(),
        name: "Chess".into(),
        author: "Ann".into(),
        version: "2".into(),
        revision: 2,
        size: 300_000,
        permissions: vec![Permission::Sound, Permission::Network],
        ..StoreApp::default()
    }];
    m.screen = Screen::Home;
}

fn own(m: &mut AppModel, revision: u32, permissions: Vec<Permission>) {
    m.platform.snapshot.apps.as_mut().unwrap().apps.push(App {
        id: "chess".into(),
        name: "Chess".into(),
        revision,
        permissions,
        removable: true,
        ..App::default()
    });
}

fn at(ui: &Ui, m: &mut AppModel, filter: &str) -> Page {
    m.screen = Screen::SettingsSystem;
    m.navigation.filter = filter.into();
    crate::apps_page::page(ui, m)
}

#[test]
fn the_store_shows_what_an_app_may_use_before_it_is_installed() {
    let (mut ui, mut m) = (Ui::default(), model());
    with_store(&mut ui, &mut m);
    ui.open_drawer(&mut m, None);
    assert_eq!(
        select(&mut ui, &mut m, STORE),
        Effect::Apps(AppRequest::Store)
    );
    select(&mut ui, &mut m, "apps:get:chess");
    let shown = page(&ui, &m);
    assert_eq!(
        shown.status.as_deref(),
        Some("Can play sound and use the internet.")
    );
    assert_eq!(
        select(&mut ui, &mut m, "app_get:chess"),
        Effect::Apps(AppRequest::Get("chess".into()))
    );
    assert_eq!(
        m.navigation.filter, "apps:get:chess",
        "it shows the progress"
    );
}

#[test]
fn an_update_says_what_is_new_and_an_app_taken_back_does_not_open() {
    let (mut ui, mut m) = (Ui::default(), model());
    with_store(&mut ui, &mut m);
    own(&mut m, 1, vec![Permission::Sound]);
    let shown = at(&ui, &mut m, "apps:get:chess");
    assert_eq!(shown.rows[0].label, "Update");
    assert_eq!(
        shown.status.as_deref(),
        Some("New in this version: Can use the internet.")
    );
    ui.app_store.withdrawn = vec![("chess".into(), 1, "It crashed players".into())];
    let shown = at(&ui, &mut m, "apps:id:chess");
    assert!(!shown.rows[0].enabled && shown.rows[1].label == "Update");
    assert!(shown.status.unwrap().contains("It crashed players"));
    ui.app_store.apps[0].too_new = true;
    assert!(!at(&ui, &mut m, "apps:get:chess").rows[0].enabled);
}

/// A store of games and one app for music, chess on the player with an update.
fn full_store() -> (Ui, AppModel) {
    let (mut ui, mut m) = (Ui::default(), model());
    with_store(&mut ui, &mut m);
    own(&mut m, 1, vec![Permission::Sound, Permission::Network]);
    let app = |id: &str, category| StoreApp {
        id: id.into(),
        name: id.to_uppercase(),
        revision: 1,
        category: Some(category),
        icon: Some(format!("{id}/icon.webp")),
        pictures: vec![format!("{id}/a.webp"), format!("{id}/b.webp")],
        ..StoreApp::default()
    };
    ui.app_store.apps[0].category = Some(Category::Games);
    ui.app_store.apps.extend([
        app("pinwork", Category::Games),
        app("snake", Category::Games),
        app("sync", Category::Music),
    ]);
    ui.open_drawer(&mut m, None);
    select(&mut ui, &mut m, STORE);
    (ui, m)
}

fn labels(ui: &Ui, m: &AppModel) -> Vec<String> {
    ui.rows(m, &[]).into_iter().map(|row| row.label).collect()
}

#[test]
fn it_opens_under_the_search_with_updates_first() {
    let (mut ui, mut m) = full_store();
    let all = [
        "Search apps",
        "All",
        "Update All",
        "Chess",
        "PINWORK",
        "SNAKE",
        "SYNC",
    ];
    assert_eq!(labels(&ui, &m), all);
    assert_eq!(m.navigation.focus, 2);
    assert_eq!(page(&ui, &m).status.as_deref(), Some("4 apps · 1 update"));
    ui.model_action(&mut m, Action::WheelCounterClockwise(1));
    ui.model_action(&mut m, Action::Select);
    assert_eq!(m.navigation.modal, Some(Modal::ContextMenu));
    let rows: Vec<_> = ui.kind_menu(&m).into_iter().collect();
    let rows: Vec<_> = rows.iter().map(|r| (&*r.label, &*r.secondary)).collect();
    let menu = [
        ("All", "4"),
        ("Games", "3"),
        ("Music & Sync", "1"),
        ("Updates", "1"),
    ];
    assert_eq!(rows, menu);
    ui.model_action(&mut m, Action::WheelClockwise(1));
    ui.model_action(&mut m, Action::WheelClockwise(1));
    ui.model_action(&mut m, Action::Select);
    assert_eq!(labels(&ui, &m), ["Search apps", "Music & Sync", "SYNC"]);
    assert_eq!(
        (m.navigation.focus, m.navigation.modal.is_none()),
        (2, true)
    );
    ui.model_action(&mut m, Action::Back);
    assert_eq!(m.navigation.filter, crate::apps_page::DRAWER, "one step");
}

#[test]
fn the_row_in_focus_stays_when_the_list_changes() {
    let (mut ui, mut m) = full_store();
    m.navigation.focus = 5;
    let row = ui.app_row(&m);
    m.platform.snapshot.apps.as_mut().unwrap().apps[0].revision = 2;
    ui.keep_app_row(&mut m, row);
    assert_eq!(
        labels(&ui, &m)[m.navigation.focus],
        "SNAKE",
        "Update All went"
    );
    let mut list = ui.app_store.apps.clone();
    list.insert(
        0,
        StoreApp {
            id: "a".into(),
            name: "A".into(),
            ..StoreApp::default()
        },
    );
    ui.show_app_list(&mut m, list);
    assert_eq!(labels(&ui, &m)[m.navigation.focus], "SNAKE");
    assert_eq!(labels(&ui, &m).last().unwrap(), "A", "nothing moved");
    // The list arrives while the page waits for it: its first app has the focus.
    let list = std::mem::take(&mut ui.app_store.apps);
    ui.app_store.order.clear();
    m.navigation.focus = 0;
    ui.show_app_list(&mut m, list);
    assert_eq!(m.navigation.focus, 2);
}

#[test]
fn a_search_shows_results_while_typing_and_leads_to_an_app_and_back() {
    let (mut ui, mut m) = full_store();
    select(&mut ui, &mut m, SEARCH);
    let type_text = |ui: &mut Ui, m: &mut AppModel, text: &str| {
        ui.keyboard.as_mut().unwrap().text = text.into();
        ui.search_typed(m, &[]);
    };
    type_text(&mut ui, &mut m, "s");
    let k = ui.keyboard.as_ref().unwrap();
    assert_eq!((k.found, &*k.note), (4, "4 apps"));
    assert_eq!(
        ui.app_search_preview("s", 3)[0].label,
        "SNAKE",
        "names first"
    );
    type_text(&mut ui, &mut m, "sync");
    assert!(!ui.draw(&m, &[], false).is_empty());
    ui.model_action(&mut m, Action::WheelClockwise(1));
    assert!(ui.keyboard.is_none());
    assert_eq!(labels(&ui, &m), ["sync", "SYNC"]);
    ui.model_action(&mut m, Action::Select);
    assert_eq!(m.navigation.filter, "apps:get:sync");
    ui.model_action(&mut m, Action::Back);
    assert_eq!(m.navigation.filter, "apps:find:sync");
    ui.model_action(&mut m, Action::Back);
    assert!(ui.keyboard.is_some(), "back to typing");
    type_text(&mut ui, &mut m, "zebra");
    ui.model_action(&mut m, Action::ContextMenu);
    assert_eq!(labels(&ui, &m), ["zebra", "Show All Apps"]);
    select(&mut ui, &mut m, SHOW_ALL);
    assert_eq!(m.navigation.filter, STORE);
    select(&mut ui, &mut m, SEARCH);
    ui.model_action(&mut m, Action::Home);
    assert!(
        ui.keyboard.is_none() && m.navigation.filter == STORE,
        "cancelled"
    );
}

#[test]
fn an_app_has_its_pictures_and_all_its_words() {
    let (mut ui, mut m) = full_store();
    let icon = |id: &str| StoreFile {
        app: id.into(),
        picture: None,
    };
    let wanted = [icon("pinwork"), icon("snake"), icon("sync")];
    assert_eq!(ui.app_files_wanted(&m), wanted);
    select(&mut ui, &mut m, "apps:get:snake");
    assert_eq!(
        labels(&ui, &m),
        ["Install", "See Its Screens", "More About This App"]
    );
    assert_eq!(ui.app_files_wanted(&m).len(), 3);
    ui.app_store
        .files
        .insert("snake/a.webp".into(), "/a".into());
    assert_eq!(ui.app_files_wanted(&m).len(), 2);
    select(&mut ui, &mut m, "apps:pictures:snake");
    ui.model_action(&mut m, Action::WheelClockwise(1));
    assert_eq!(ui.app_picture(&m), Some(("snake".into(), 1)));
    ui.model_action(&mut m, Action::Back);
    assert_eq!(ui.app_picture(&m), None);
    ui.app_store.apps[2].updated = "2026-12-29".into();
    select(&mut ui, &mut m, "apps:more:snake");
    let facts = page(&ui, &m).facts;
    assert!(facts.contains(&("Updated".into(), "29 December 2026".into())));
    assert!(ui.rows(&m, &[]).is_empty());
    // Without Wi-Fi the pictures that are here can still be seen.
    ui.wifi.status = crate::WifiStatus::default();
    assert_eq!(labels_of(&ui, &mut m, "snake")[1], "See Its Screens");
    assert_eq!(labels_of(&ui, &mut m, "sync")[1], "More About This App");
}

fn labels_of(ui: &Ui, m: &mut AppModel, id: &str) -> Vec<String> {
    m.navigation.filter = format!("{GET}{id}");
    labels(ui, m)
}
