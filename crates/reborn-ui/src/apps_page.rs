//! The drawer's pages (`app_drawer`): Manage and each app's page, and the way to the store's
//! (`app_store_page`), drawn by `views_apps` in every skin. Pages of `Screen::SettingsSystem` with a filter, so a saved session reads in
//! older versions.
use crate::app_store_page::{self as store, GET, STORE};
use crate::pages::{row, Page};
use crate::{components, Item, RowKind, Ui};
use reborn_core::apps::{asks_for_more, may, App, AppRequest, Apps, Permission};
use reborn_core::{AppModel, Effect, Screen};

/// Manage (until Beta 10 the list of all apps); an installed app's page adds ":id:<id>", one on a storage ":from:<folder>",
/// the question before removing ":remove:<id>", the one before full access ":full:<folder>".
pub(crate) const APPS: &str = "apps";
/// The drawer (`app_drawer`).
pub(crate) const DRAWER: &str = "apps:drawer";
pub(crate) const INSTALLED: &str = "apps:id:";
pub(crate) const OFFERED: &str = "apps:from:";
const REMOVE: &str = "apps:remove:";
const FULL: &str = "apps:full:";
const UPDATE_ALL: &str = "app_update_all";
/// Which home starts with the player, and the folders in Apps that can't be used.
const START: &str = "apps:start";
const REJECTED: &str = "apps:rejected";

/// A filter of `Screen::SettingsSystem` that is one of these pages.
pub(crate) fn is_page(filter: &str) -> bool {
    filter == APPS || filter.starts_with("apps:")
}

pub(crate) fn on(m: &AppModel) -> bool {
    m.screen == Screen::SettingsSystem && is_page(&m.navigation.filter)
}

pub(crate) fn title(m: &AppModel, filter: &str) -> String {
    if let Some(title) = store::title(filter) {
        return title.into();
    }
    match filter {
        START => return "Start Screen".into(),
        REJECTED => return "Couldn't Be Used".into(),
        DRAWER => return "Apps".into(),
        _ => {}
    }
    of(m, filter).map_or_else(|| "Manage Apps".into(), |app| app.name.clone())
}

pub(crate) fn apps(m: &AppModel) -> Option<&Apps> {
    m.platform.snapshot.apps.as_ref()
}

pub(crate) fn of<'a>(m: &'a AppModel, filter: &str) -> Option<&'a App> {
    let apps = apps(m)?;
    let from = [OFFERED, FULL].iter().find_map(|p| filter.strip_prefix(p));
    if let Some(from) = from {
        return apps.offered(from);
    }
    let id = filter
        .strip_prefix(INSTALLED)
        .or_else(|| filter.strip_prefix(REMOVE))?;
    apps.installed(id)
}

/// What goes with an app, and what stays.
fn removed_with(app: &App) -> &'static str {
    let adds = |p| app.permissions.contains(&p);
    match (adds(Permission::Music), adds(Permission::Video)) {
        (true, true) => "This also deletes the app's data. Music and videos it added stay.",
        (true, false) => "This also deletes the app's data. Music it added stays in App Music.",
        (false, true) => "This also deletes the app's data. Videos it added stay in App Videos.",
        (false, false) => "This also deletes all data the app saved on this player.",
    }
}

pub(crate) fn page(ui: &Ui, m: &AppModel) -> Page {
    let filter = m.navigation.filter.as_str();
    if filter == DRAWER {
        return crate::app_drawer::page(ui, m);
    }
    let mut page = if store::is_page(filter) {
        store::page(ui, m)
    } else if filter == START {
        start_screen(m)
    } else if filter == REJECTED {
        rejected(m)
    } else {
        match of(m, filter) {
            Some(app) if filter.starts_with(REMOVE) => Page::hero(
                format!("Remove {}?", app.name),
                removed_with(app),
            )
            .with_rows(vec![row("Remove", &format!("app_remove:{}", app.id), "")]),
            Some(app) if filter.starts_with(FULL) => full_access(app),
            Some(app) => about(ui, app),
            // Also for an app that is gone.
            None => manage(ui, m),
        }
    };
    if m.platform.apps_busy {
        page.rows.iter_mut().for_each(|r| r.enabled = false);
        page.status = Some("One moment…".into());
    }
    page
}

pub(crate) fn chevron(label: &str, key: &str, note: impl Into<String>) -> Item {
    row(label, key, note).with_kind(RowKind::Chevron)
}

/// Update All, or the download on its way; not enabled when nothing waits.
pub(crate) fn update_row(ui: &Ui, apps: &Apps) -> Item {
    let store = &ui.app_store;
    if let Some(work) = &store.work {
        let left = store.waiting + 1;
        let note = match store.waiting {
            0 => store
                .app(&work.id)
                .map_or_else(String::new, |app| app.name.clone()),
            _ => components::count(left, "app left", "apps left"),
        };
        return row("Cancel", "app_cancel", note);
    }
    let ready = store.updates(apps);
    let ready = ready.filter(|(own, offer)| !asks_for_more(own, offer));
    let mut update = row("Update All", UPDATE_ALL, "Up to date");
    match ready.count() {
        0 => update.enabled = false,
        n => update.secondary = components::count(n, "update", "updates"),
    }
    update
}

/// What belongs to no single app: all updates, the start screen, folders that can't be used.
fn manage(ui: &Ui, m: &AppModel) -> Page {
    let empty = Apps::default();
    let apps = apps(m).unwrap_or(&empty);
    let store = &ui.app_store;
    let more = store.updates(apps);
    let more = more.filter(|(own, offer)| asks_for_more(own, offer));
    let more: Vec<_> = more.map(|(own, _)| own).collect();
    let update = update_row(ui, apps);
    let mut rows = vec![update];
    rows.extend(more.into_iter().map(|own| {
        let key = format!("{GET}{}", own.id);
        chevron(
            &format!("Update {}", own.name),
            &key,
            "Requests more access",
        )
    }));
    let home = apps.apps.iter().any(|app| app.home && app.from.is_none());
    if home || apps.other_home.is_some() {
        rows.push(chevron("Start Screen", START, home_name(apps)));
    }
    if !apps.rejected.is_empty() {
        let n = apps.rejected.len();
        let folders = components::count(n, "folder", "folders");
        rows.push(chevron("Couldn't Be Used", REJECTED, folders));
    }
    let mut page = Page::rows(rows);
    let words = apps.failed.as_ref().map(|failed| failed.words());
    page.status = Some(words.unwrap_or_else(|| {
        "In the app drawer, hold Select on an app to move, update or remove it.".into()
    }));
    page
}

/// The program that starts with the player.
fn home_name(apps: &Apps) -> String {
    let Some(id) = &apps.other_home else {
        return "Reborn".into();
    };
    apps.installed(id)
        .map_or_else(|| id.clone(), |a| a.name.clone())
}

fn start_screen(m: &AppModel) -> Page {
    let empty = Apps::default();
    let apps = apps(m).unwrap_or(&empty);
    let mut reborn = row("Reborn", "app_home:reborn", "");
    if apps.other_home.is_none() {
        reborn = row("Reborn", "back", "Opens at startup");
    }
    let mut rows = vec![reborn];
    let homes = apps.apps.iter().filter(|a| a.home && a.from.is_none());
    rows.extend(homes.map(|app| {
        let chosen = apps.other_home.as_ref() == Some(&app.id);
        let note = if chosen { "Opens at startup" } else { "" };
        chevron(&app.name, &format!("{INSTALLED}{}", app.id), note)
    }));
    let mut page = Page::rows(rows);
    page.status = Some("Choose what opens when you turn on the player.".into());
    page
}

/// The folders in Apps that can't be used; the one in focus says why below the list.
fn rejected(m: &AppModel) -> Page {
    let folders = apps(m).map(|a| &*a.rejected).unwrap_or_default();
    let rows = folders.iter().map(|(folder, _)| row(folder, "back", ""));
    let mut page = Page::rows(rows.collect());
    let why = folders.get(m.navigation.focus).map(|(_, why)| why.clone());
    page.status = why;
    page
}

/// "What it does. · by Ann · Version 2".
pub(crate) fn description(about: &str, author: &str, version: &str) -> String {
    let author = (!author.is_empty()).then(|| format!("by {author}"));
    let about = (!about.is_empty()).then(|| about.to_owned());
    let parts = [about, author, Some(format!("Version {version}"))];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// What an app is, and what can be done with it.
fn about(ui: &Ui, app: &App) -> Page {
    let mut rows = Vec::new();
    let withdrawn = ui.app_store.withdrawn(app);
    if let Some(from) = &app.from {
        let verb = if app.installed.is_some() {
            "Update"
        } else {
            "Install"
        };
        rows.push(if app.permissions.contains(&Permission::FullAccess) {
            chevron(verb, &format!("{FULL}{from}"), "")
        } else {
            row(verb, &format!("app_install:{from}"), "")
        });
    } else {
        let mut open = if app.home {
            row("Start with the Player", &format!("app_home:{}", app.id), "")
        } else {
            row("Open", &format!("app_open:{}", app.id), "")
        };
        open.enabled = withdrawn.is_none();
        rows.push(open);
        if ui.app_store.update(app).is_some() {
            rows.push(chevron("Update", &format!("{GET}{}", app.id), ""));
        }
        if app.removable {
            rows.push(chevron("Remove", &format!("{REMOVE}{}", app.id), ""));
        }
    }
    let body = description(&app.description, "", &app.version);
    let mut page = Page::hero(&app.name, body).with_rows(rows);
    page.status = Some(match (&app.from, withdrawn) {
        (_, Some(why)) => format!("Removed from the store: {why}"),
        (Some(_), _) => format!("{} It is not from the store.", may(&app.permissions)),
        (None, _) if app.home => {
            "Opens instead of Reborn. Hold Back during startup to return to Reborn.".into()
        }
        (None, _) => format!("{} Hold Back to leave it.", may(&app.permissions)),
    });
    page
}

fn full_access(app: &App) -> Page {
    let from = app.from.as_deref().unwrap_or_default();
    Page::hero(
        format!("Give {} full access?", app.name),
        "This unreviewed app can read, change or delete any file and stop the player from \
             working. Install only if you trust the developer.",
    )
    .with_rows(vec![row(
        "Install Anyway",
        &format!("app_install:{from}"),
        "",
    )])
}

impl Ui {
    /// A row of these pages was chosen; `None`: the key is another page's.
    pub(crate) fn select_app(&mut self, m: &mut AppModel, key: &str) -> Option<Effect> {
        if Self::select_drawer(m, key) {
            return Some(Effect::None);
        }
        if self.select_in_store(m, key) {
            return Some(Effect::None);
        }
        if is_page(key) {
            if key == STORE {
                self.open_store_page(m);
            }
            Self::go(m, Screen::SettingsSystem, key);
            if key == STORE {
                m.navigation.focus = self.store_lead();
            }
            // An app of the store may have an update, or was taken back.
            let from_store = apps(m).is_some_and(|a| a.apps.iter().any(|app| app.revision > 0));
            let ask = key == STORE || (matches!(key, APPS | DRAWER) && from_store);
            return Some(if ask {
                Effect::Apps(AppRequest::Store)
            } else {
                Effect::None
            });
        }
        match key {
            "app_store" => return Some(Effect::Apps(AppRequest::Store)),
            UPDATE_ALL => {
                let updates = apps(m).map(|apps| self.app_store.updates(apps));
                let ready = updates.into_iter().flatten();
                let ready = ready.filter(|(own, offer)| !asks_for_more(own, offer));
                let ids = ready.map(|(own, _)| own.id.clone()).collect();
                return Some(Effect::Apps(AppRequest::Update(ids)));
            }
            "app_cancel" => return Some(Effect::Apps(AppRequest::Cancel)),
            _ => {}
        }
        let (action, target) = key.strip_prefix("app_")?.split_once(':')?;
        let target = target.to_owned();
        let request = match action {
            "open" => AppRequest::Open(target),
            "install" => AppRequest::Install(target),
            "remove" => AppRequest::Remove(target),
            "home" => AppRequest::Home(target),
            "get" => AppRequest::Get(target),
            _ => return None,
        };
        // Its page is about to change or go: back to the drawer, or to the start screens.
        if !matches!(request, AppRequest::Open(_) | AppRequest::Get(_)) {
            let there = |m: &AppModel| matches!(m.navigation.filter.as_str(), DRAWER | START);
            while !there(m) && !m.navigation.history.is_empty() {
                Self::back(m);
            }
        }
        Some(Effect::Apps(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reborn_core::Action;

    fn model() -> AppModel {
        let app = |id: &str, home, from: Option<&str>| App {
            id: id.into(),
            name: id.to_uppercase(),
            version: "1".into(),
            home,
            removable: from.is_none(),
            from: from.map(str::to_owned),
            storage: "SD Card",
            ..App::default()
        };
        let mut m = AppModel::default();
        m.platform.snapshot.apps = Some(Apps {
            apps: vec![
                app("hello", false, None),
                app("shell", true, None),
                app("maps", false, Some("/media/sd/Apps/maps")),
            ],
            ..Apps::default()
        });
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

    #[test]
    fn apps_open_install_and_go_from_the_drawer() {
        let (mut ui, mut m) = (Ui::default(), model());
        ui.open_drawer(&mut m, None);
        Ui::go(&mut m, Screen::SettingsSystem, "apps:id:hello");
        assert_eq!(
            select(&mut ui, &mut m, "app_open:hello"),
            Effect::Apps(AppRequest::Open("hello".into()))
        );
        select(&mut ui, &mut m, "apps:remove:hello");
        assert_eq!(
            select(&mut ui, &mut m, "app_remove:hello"),
            Effect::Apps(AppRequest::Remove("hello".into()))
        );
        assert_eq!(m.navigation.filter, DRAWER, "back in the drawer");
        select(&mut ui, &mut m, "apps:from:/media/sd/Apps/maps");
        assert_eq!(
            select(&mut ui, &mut m, "app_install:/media/sd/Apps/maps"),
            Effect::Apps(AppRequest::Install("/media/sd/Apps/maps".into()))
        );
        select(&mut ui, &mut m, APPS);
        assert_eq!(crate::screens::screen_title(&m), "Manage Apps");
        select(&mut ui, &mut m, START);
        select(&mut ui, &mut m, "apps:id:shell");
        assert_eq!(
            select(&mut ui, &mut m, "app_home:shell"),
            Effect::Apps(AppRequest::Home("shell".into()))
        );
        assert_eq!(m.navigation.filter, START, "back at the start screens");
    }

    #[test]
    fn nothing_can_be_pressed_while_the_platform_works() {
        let mut m = model();
        m.screen = Screen::SettingsSystem;
        m.navigation.filter = APPS.into();
        m.platform.apps_busy = true;
        assert!(page(&Ui::default(), &m).rows.iter().all(|r| !r.enabled));
    }

    #[test]
    fn full_access_is_asked_about() {
        let (mut ui, mut m) = (Ui::default(), model());
        let apps = m.platform.snapshot.apps.as_mut().unwrap();
        apps.apps[2].permissions = vec![Permission::FullAccess];
        m.screen = Screen::SettingsSystem;
        m.navigation.filter = "apps:from:/media/sd/Apps/maps".into();
        assert_eq!(
            select(&mut ui, &mut m, "apps:full:/media/sd/Apps/maps"),
            Effect::None
        );
        assert_eq!(
            select(&mut ui, &mut m, "app_install:/media/sd/Apps/maps"),
            Effect::Apps(AppRequest::Install("/media/sd/Apps/maps".into()))
        );
    }
}
