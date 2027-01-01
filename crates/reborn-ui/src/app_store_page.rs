//! Get Apps (docs/APP-STORE.md): the list with its search and categories, and an app's page with its
//! pictures, drawn by `views_app_store`. Pages of `Screen::SettingsSystem` with a filter, as the
//! drawer's others (`apps_page`).
use crate::apps_page::{apps, chevron, description, update_row};
use crate::keyboard::{Keyboard, Purpose};
use crate::pages::{row, Page};
use crate::{components, date_time, Item, Ui};
use reborn_core::apps::{may, Apps, Category, Permission, StoreApp};
use reborn_core::skin_store::StoreList;
use reborn_core::{AppModel, Modal, Screen};

/// The list; one category of it adds ":<key>", the apps with an update ":updates".
pub(crate) const STORE: &str = "apps:store";
const UPDATES: &str = "updates";
/// + what is searched for.
pub(crate) const FIND: &str = "apps:find:";
/// + id: an app's page, all about it, and its pictures on the whole screen, one row each.
pub(crate) const GET: &str = "apps:get:";
pub(crate) const MORE: &str = "apps:more:";
pub(crate) const PICTURES: &str = "apps:pictures:";
/// The rows over the list: the search's field and the category.
pub(crate) const SEARCH: &str = "app_search";
pub(crate) const KIND: &str = "app_kind";
/// A row of the categories' menu: + the category's key, or nothing for all.
const SHOW: &str = "app_show:";
/// Leaves a search that found nothing.
const SHOW_ALL: &str = "app_show_all";
/// The pictures an app's page shows in one line.
pub(crate) const STRIP: usize = 4;
/// Icons fetched beyond the ones on the screen.
const AHEAD: usize = 8;

pub(crate) fn is_page(filter: &str) -> bool {
    filter == STORE || kind_of(filter).is_some() || id_of(filter).is_some() || found_by(filter)
}

fn found_by(filter: &str) -> bool {
    filter.starts_with(FIND)
}

/// The list or one category of it is open: the key of the category, "" for all.
pub(crate) fn kind_of(filter: &str) -> Option<&str> {
    let kind = filter.strip_prefix(STORE)?;
    if kind.is_empty() {
        return Some(kind);
    }
    kind.strip_prefix(':')
}

/// The app a page is about.
pub(crate) fn id_of(filter: &str) -> Option<&str> {
    let pages = [GET, MORE, PICTURES];
    pages.iter().find_map(|page| filter.strip_prefix(page))
}

pub(crate) fn title(filter: &str) -> Option<&'static str> {
    if found_by(filter) {
        Some("Search Apps")
    } else if filter.starts_with(MORE) {
        Some("About This App")
    } else {
        is_page(filter).then_some("Get Apps")
    }
}

/// A search is open, with its keys or without.
pub(crate) fn searching(m: &AppModel) -> bool {
    m.screen == Screen::SettingsSystem && found_by(&m.navigation.filter)
}

pub(crate) fn page(ui: &Ui, m: &AppModel) -> Page {
    let filter = m.navigation.filter.as_str();
    if let Some(id) = id_of(filter) {
        return about(ui, m, id);
    }
    if ui.app_store.apps.is_empty() {
        return nothing(ui);
    }
    if let Some(text) = filter.strip_prefix(FIND) {
        return found(ui, m, text);
    }
    list(ui, m, kind_of(filter).unwrap_or_default())
}

/// Why there is no list.
fn nothing(ui: &Ui) -> Page {
    match &ui.app_store.list {
        _ if !ui.online() => Page::hero(
            "Connect to Wi-Fi",
            "Connect to Wi-Fi to download apps, or copy an app's folder into Apps from a \
             computer.",
        )
        .with_rows(vec![chevron("Wi-Fi", "wifi", "")]),
        StoreList::Failed(why) => Page::hero("Apps unavailable", why.as_str())
            .with_rows(vec![row("Try Again", "app_store", "")]),
        StoreList::Ready => Page::hero("No Apps Yet", "The store has no apps yet."),
        StoreList::None | StoreList::Loading => Page::hero("Loading apps…", "This takes a moment."),
    }
}

fn connect(why: &str) -> Item {
    chevron("Connect to Wi-Fi", "wifi", why)
}

/// A category's name by its key.
pub(crate) fn kind_label(kind: &str) -> &'static str {
    match kind {
        UPDATES => "Updates",
        _ => Category::named(kind).map_or("All", Category::label),
    }
}

/// An app in a list.
fn entry(ui: &Ui, m: &AppModel, app: &StoreApp) -> Item {
    let store = &ui.app_store;
    let working = store.work.as_ref().filter(|w| w.id == app.id);
    let own = apps(m).and_then(|a| a.installed(&app.id));
    let note = match own {
        _ if working.is_some() => working.map_or_else(String::new, percent),
        Some(own) if store.update(own).is_some() => UPDATE.to_owned(),
        Some(_) => "On this player".to_owned(),
        None if app.too_new => "Needs newer Y2Linux".to_owned(),
        None if app.new => NEW.to_owned(),
        None => String::new(),
    };
    chevron(&app.name, &format!("{GET}{}", app.id), note)
}

/// The notes a list shows as a mark.
pub(crate) const UPDATE: &str = "Update";
pub(crate) const NEW: &str = "New";

fn percent(work: &reborn_core::skin_store::StoreWork) -> String {
    format!("{} %", crate::skin_store::part(work))
}

fn list(ui: &Ui, m: &AppModel, kind: &str) -> Page {
    let store = &ui.app_store;
    let empty = Apps::default();
    let own = apps(m).unwrap_or(&empty);
    let mut rows = vec![row("Search apps", SEARCH, "")];
    if ui.store_lead() > 1 {
        rows.push(row(kind_label(kind), KIND, ""));
    }
    if !ui.online() {
        rows.push(connect("New apps need it"));
    }
    let updates = update_row(ui, own);
    let all = kind.is_empty() || kind == UPDATES;
    if all && updates.enabled && (store.waiting > 0 || store.updates(own).next().is_some()) {
        rows.push(updates);
    }
    let category = Category::named(kind);
    let shown = store.arranged().into_iter().filter(|app| match kind {
        UPDATES => store.updates(own).any(|(_, offer)| offer.id == app.id),
        _ => category.is_none() || app.category == category,
    });
    let shown: Vec<Item> = shown.map(|app| entry(ui, m, app)).collect();
    let mut words = components::count(shown.len(), "app", "apps");
    match store.updates(own).count() {
        _ if kind == UPDATES && shown.is_empty() => words = "Everything is up to date".into(),
        0 => {}
        _ if !kind.is_empty() => {}
        n => words = format!("{words} · {}", components::count(n, "update", "updates")),
    }
    rows.extend(shown);
    let mut page = Page::rows(rows);
    page.status = Some(match &store.list {
        StoreList::Failed(why) => why.clone(),
        _ => words,
    });
    page
}

/// What a search found, under its field.
fn found(ui: &Ui, m: &AppModel, text: &str) -> Page {
    let mut rows = vec![row(text, SEARCH, "")];
    let apps = ui.app_store.search(text);
    if apps.is_empty() {
        rows.push(row("Show All Apps", SHOW_ALL, ""));
    }
    rows.extend(apps.into_iter().map(|app| entry(ui, m, app)));
    Page::rows(rows)
}

/// An app's own pages: what it may use stands there before there is anything to press.
fn about(ui: &Ui, m: &AppModel, id: &str) -> Page {
    let Some(app) = ui.app_store.app(id) else {
        return Page::hero(
            "App no longer available",
            "This app has been removed from the store.",
        );
    };
    let filter = m.navigation.filter.as_str();
    if filter.starts_with(PICTURES) {
        let pictures = app.pictures.iter().map(|_| row(&app.name, "back", ""));
        return Page::rows(pictures.collect());
    }
    if filter.starts_with(MORE) {
        return more(m, app);
    }
    let body = description(&app.description, &app.author, &app.version);
    let mut rows = vec![get(ui, m, app)];
    let there = |path: &String| ui.app_store.files.contains_key(path);
    if !app.pictures.is_empty() && (ui.online() || app.pictures.iter().any(there)) {
        rows.push(chevron("See Its Screens", &format!("{PICTURES}{id}"), ""));
    }
    rows.push(chevron("More About This App", &format!("{MORE}{id}"), ""));
    let mut page = Page::hero(&app.name, body).with_rows(rows);
    page.status = Some(access(m, app));
    page
}

/// What the app may use; in an update only what is new.
fn access(m: &AppModel, app: &StoreApp) -> String {
    if app.too_new {
        return "Update Y2Linux in Settings › System › Software Update.".into();
    }
    let own = apps(m).and_then(|a| a.installed(&app.id));
    let new: Vec<Permission> = own.map_or_else(Vec::new, |own| {
        let more = app.permissions.iter();
        more.filter(|p| !own.permissions.contains(p))
            .copied()
            .collect()
    });
    if new.is_empty() {
        may(&app.permissions)
    } else {
        format!("New in this version: {}", may(&new))
    }
}

/// Install, Update, Open, or how far its download is.
fn get(ui: &Ui, m: &AppModel, app: &StoreApp) -> Item {
    let id = &app.id;
    let own = apps(m).and_then(|a| a.installed(id));
    let get = |label| {
        let size = crate::skin_store::size(app.size);
        let mut item = row(label, &format!("app_get:{id}"), size);
        item.enabled = !app.too_new && ui.app_store.work.is_none();
        item
    };
    if let Some(work) = ui.app_store.work.as_ref().filter(|w| w.id == *id) {
        return row("Cancel", "app_cancel", percent(work));
    }
    match own {
        Some(own) if own.revision >= app.revision => row("Open", &format!("app_open:{id}"), ""),
        _ if !app.too_new && !ui.online() => connect("To download it"),
        Some(own) if own.revision == 0 => get("Replace with This One"),
        Some(_) => get("Update"),
        None => get("Install"),
    }
}

fn more(m: &AppModel, app: &StoreApp) -> Page {
    let mut page = Page::hero(&app.name, &app.description);
    let updated = date_time::day_text(m, &app.updated);
    let facts = [
        ("Made by", app.author.clone()),
        (
            "Category",
            app.category.map_or("", Category::label).to_owned(),
        ),
        ("Version", app.version.clone()),
        ("Updated", updated),
        ("Size", crate::skin_store::size(app.size)),
        ("Licence", app.license.clone()),
    ];
    let known = facts.into_iter().filter(|(_, value)| !value.is_empty());
    page.facts = known
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    page.status = Some(access(m, app));
    page
}

/// A part of the store's pages to fetch: an app, and its icon or one of its pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreFile {
    pub app: String,
    /// None: its icon.
    pub picture: Option<usize>,
}

impl Ui {
    /// A page of the store is open.
    pub fn on_app_store_page(&self, m: &AppModel) -> bool {
        m.screen == Screen::SettingsSystem && is_page(&m.navigation.filter)
    }

    fn on_app_list(m: &AppModel) -> bool {
        m.screen == Screen::SettingsSystem && kind_of(&m.navigation.filter).is_some()
    }

    /// The rows over the list: the field, and the category once there is a choice.
    pub(crate) fn store_lead(&self) -> usize {
        let choice = self.app_store.categories().len() > 1;
        1 + usize::from(choice)
    }

    /// Get Apps is about to open: everything to its place.
    pub(crate) fn open_store_page(&mut self, m: &AppModel) {
        let empty = Apps::default();
        self.app_store.arrange(apps(m).unwrap_or(&empty));
    }

    /// Take the store's new list. The page that is open keeps the row in focus; still at its
    /// first app, it is put in order anew.
    pub fn show_app_list(&mut self, m: &mut AppModel, list: Vec<StoreApp>) {
        let first = self.store_lead();
        let top = self.app_store.apps.is_empty() || m.navigation.focus == first;
        let arrange = self.app_store.order.is_empty() || !self.on_app_store_page(m);
        let arrange = arrange || (Self::on_app_list(m) && top);
        let row = self.app_row(m).filter(|_| !top);
        self.app_store.apps = list;
        if arrange {
            self.open_store_page(m);
        }
        if Self::on_app_list(m) && top {
            m.navigation.focus = self.store_lead();
        }
        self.keep_app_row(m, row);
    }

    /// The key of the row in focus on an open list.
    pub fn app_row(&self, m: &AppModel) -> Option<String> {
        if !(Self::on_app_list(m) || searching(m)) || self.keyboard.is_some() {
            return None;
        }
        let rows = page(self, m).rows;
        rows.get(m.navigation.focus).map(|row| row.key.clone())
    }

    /// Put the focus back on `row` after rows over it came or went.
    pub fn keep_app_row(&self, m: &mut AppModel, row: Option<String>) {
        let Some(key) = row else { return };
        let rows = page(self, m).rows;
        if let Some(at) = rows.iter().position(|row| row.key == key) {
            m.navigation.focus = at;
        }
    }

    /// The search, the categories and what leaves them; whether `key` was one of these.
    pub(crate) fn select_in_store(&mut self, m: &mut AppModel, key: &str) -> bool {
        match key {
            SEARCH => self.open_app_search(m),
            SHOW_ALL => Self::leave_search(m),
            KIND => {
                Self::open_modal(m, Modal::ContextMenu);
                let kind = kind_of(&m.navigation.filter).unwrap_or_default();
                let kind = format!("{SHOW}{kind}");
                let rows = self.kind_menu(m);
                let at = rows.iter().position(|row| row.key == kind);
                m.navigation.modal_focus = at.unwrap_or(0);
            }
            _ => return false,
        }
        true
    }

    /// The categories' menu is open.
    pub(crate) fn on_kind_menu(&self, m: &AppModel) -> bool {
        Self::on_app_list(m) && m.navigation.modal == Some(Modal::ContextMenu)
    }

    /// All, each category that has apps, and Updates while there are some.
    pub(crate) fn kind_menu(&self, m: &AppModel) -> Vec<Item> {
        let store = &self.app_store;
        let item = |kind: &str, n: usize| {
            let key = format!("{SHOW}{kind}");
            row(kind_label(kind), &key, n.to_string())
        };
        let mut rows = vec![item("", store.apps.len())];
        let kinds = store.categories().into_iter();
        rows.extend(kinds.map(|(kind, n)| item(kind.key(), n)));
        let updates = apps(m).map_or(0, |own| store.updates(own).count());
        if updates > 0 {
            rows.push(item(UPDATES, updates));
        }
        rows
    }

    /// A row of that menu was chosen: the same page with other apps, from its first one.
    pub(crate) fn kind_menu_action(&mut self, m: &mut AppModel, key: &str) {
        Self::close_modal(m);
        let Some(kind) = key.strip_prefix(SHOW) else {
            return;
        };
        m.navigation.filter = match kind {
            "" => STORE.to_owned(),
            _ => format!("{STORE}:{kind}"),
        };
        m.navigation.focus = self.store_lead();
        m.navigation.scroll = 0;
    }

    /// The search with its keys up: with its text on the page of results, else empty.
    pub(crate) fn open_app_search(&mut self, m: &mut AppModel) {
        let text = m.navigation.filter.strip_prefix(FIND).map(str::to_owned);
        if text.is_none() {
            Self::go(m, Screen::SettingsSystem, FIND);
        }
        let typed = text.clone().unwrap_or_default();
        let mut keyboard = Keyboard::new(Purpose::AppSearch, typed);
        keyboard.restore = text;
        self.keyboard = Some(keyboard);
        self.folding.borrow_mut().take();
        self.app_search_typed(m);
    }

    /// The text changed: the field counts what it finds.
    pub(crate) fn app_search_typed(&mut self, m: &mut AppModel) {
        let Some(k) = self.keyboard.as_mut() else {
            return;
        };
        k.found = self.app_store.search(&k.text).len();
        k.note = match k.found {
            0 => String::new(),
            n => components::count(n, "app", "apps"),
        };
        m.navigation.filter = format!("{FIND}{}", k.text);
        m.navigation.focus = 0;
        m.navigation.scroll = 0;
    }

    /// The first results over the keys: each with its category.
    pub(crate) fn app_search_preview(&self, text: &str, n: usize) -> Vec<Item> {
        let found = self.app_store.search(text).into_iter().take(n);
        let item = |app: &StoreApp| {
            let kind = app.category.map_or("", Category::label);
            row(&app.name, &format!("{GET}{}", app.id), kind)
        };
        found.map(item).collect()
    }

    /// The picture that fills the screen: an app, and which of its pictures.
    pub fn app_picture(&self, m: &AppModel) -> Option<(String, usize)> {
        if m.screen_off || m.screen != Screen::SettingsSystem {
            return None;
        }
        let id = m.navigation.filter.strip_prefix(PICTURES)?;
        let index = m.navigation.focus;
        let count = self.app_store.app(id)?.pictures.len();
        (index < count).then(|| (id.to_owned(), index))
    }

    /// What the open page shows and the player doesn't have yet, the nearest first.
    pub fn app_files_wanted(&self, m: &AppModel) -> Vec<StoreFile> {
        if m.screen_off || !self.on_app_store_page(m) {
            return vec![];
        }
        let filter = m.navigation.filter.as_str();
        let ids: Vec<String> = match id_of(filter) {
            Some(id) => vec![id.to_owned()],
            None => {
                let rows = page(self, m).rows;
                let from = m.navigation.focus.saturating_sub(AHEAD / 2);
                let near = rows.iter().skip(from).take(2 * AHEAD);
                let ids = near.filter_map(|row| row.key.strip_prefix(GET));
                ids.map(str::to_owned).collect()
            }
        };
        let pictures = if filter.starts_with(GET) { STRIP } else { 0 };
        let mut wanted = vec![];
        for app in ids.iter().filter_map(|id| self.app_store.app(id)) {
            let missing = |path: &String| !self.app_store.files.contains_key(path);
            let file = |picture| StoreFile {
                app: app.id.clone(),
                picture,
            };
            if app.icon.as_ref().is_some_and(missing) {
                wanted.push(file(None));
            }
            let shown = app.pictures.iter().enumerate().take(pictures);
            let shown = shown.filter(|(_, path)| missing(path));
            wanted.extend(shown.map(|(index, _)| file(Some(index))));
        }
        wanted
    }
}

#[cfg(test)]
#[path = "app_store_page_tests.rs"]
mod tests;
