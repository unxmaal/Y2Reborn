//! Apps: other programs of the player (Y2Linux docs/design/programs.md), which the platform
//! installs, opens and removes. One program is in front: Reborn ends when an app opens and starts
//! again after it.

use crate::skin_store::{StoreList, StoreWork};
use std::{collections::BTreeMap, path::PathBuf};

/// The folders of a storage in which each app has one of its own, for songs and for videos.
pub const FOLDERS: [&str; 2] = ["App Music", "App Videos"];

/// What an app may use beyond the screen, the buttons and its own files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Sound,
    Network,
    Files,
    Vibration,
    Music,
    Video,
    /// A copy of the songs and what was played.
    Listening,
    FullAccess,
}

impl Permission {
    /// As a manifest and the store name it.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "sound" => Self::Sound,
            "network" => Self::Network,
            "files" => Self::Files,
            "vibration" => Self::Vibration,
            "music" => Self::Music,
            "video" => Self::Video,
            "listening" => Self::Listening,
            "full_access" => Self::FullAccess,
            _ => return None,
        })
    }
    fn words(self) -> &'static str {
        match self {
            Self::Sound => "play sound",
            Self::Network => "use the internet",
            Self::Files => "read your files",
            Self::Vibration => "vibrate",
            Self::Music => "add music in its own folder",
            Self::Video => "add videos in its own folder",
            Self::Listening => "see your songs and what you played",
            Self::FullAccess => "change everything on the player",
        }
    }
}

/// "Can play sound and use the internet."
pub fn may(permissions: &[Permission]) -> String {
    if permissions.contains(&Permission::FullAccess) {
        return "Full access. This app can change anything on the player.".into();
    }
    match permissions {
        [] => "Access limited to the screen and buttons.".into(),
        [one] => format!("Can {}.", one.words()),
        [some @ .., last] => {
            let some: Vec<_> = some.iter().map(|p| p.words()).collect();
            format!("Can {} and {}.", some.join(", "), last.words())
        }
    }
}

/// One program that is not Reborn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// It can be started instead of Reborn.
    pub home: bool,
    /// Installed by the owner (one of the system can't be removed).
    pub removable: bool,
    /// On a storage, ready to install from this folder.
    pub from: Option<String>,
    /// The storage it is on ("SD Card").
    pub storage: &'static str,
    /// The version installed now, for one on a storage.
    pub installed: Option<String>,
    pub permissions: Vec<Permission>,
    /// Its picture's file, when it has one.
    pub icon: Option<String>,
    /// The store's revision; 0 for one that came another way.
    pub revision: u32,
}

/// Where an app stands in Get Apps (`CATEGORIES` in tools/apps/app_source.py).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Games,
    Music,
    Reading,
    Tools,
}

impl Category {
    pub const ALL: [Self; 4] = [Self::Games, Self::Music, Self::Reading, Self::Tools];
    /// As the store names it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Games => "games",
            Self::Music => "music",
            Self::Reading => "reading",
            Self::Tools => "tools",
        }
    }
    pub fn named(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Games => "Games",
            Self::Music => "Music & Sync",
            Self::Reading => "News & Books",
            Self::Tools => "Tools",
        }
    }
}

/// An app the store offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreApp {
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub version: String,
    pub revision: u32,
    /// The package's bytes.
    pub size: u64,
    pub permissions: Vec<Permission>,
    /// It is made for a newer player than this one.
    pub too_new: bool,
    /// None: the store said none, or one this Reborn doesn't know.
    pub category: Option<Category>,
    pub license: String,
    /// The day of its last version, "2026-12-29".
    pub updated: String,
    /// It came to the store not long ago.
    pub new: bool,
    /// The store's paths of its icon and its pictures (`AppStore::files`).
    pub icon: Option<String>,
    pub pictures: Vec<String>,
}

impl StoreApp {
    /// How well it fits a search: 0 its name begins with it, then a word of the name, then all else.
    fn found(&self, words: &[String]) -> Option<u8> {
        let name = self.name.to_lowercase();
        let category = self.category.map_or("", Category::label);
        let all = [&name, &self.author, category, &self.description];
        let all = all.join("\n").to_lowercase();
        if !words.iter().all(|word| all.contains(word.as_str())) {
            return None;
        }
        let first = words.first()?.as_str();
        Some(if name.starts_with(first) {
            0
        } else if name.contains(first) {
            1
        } else {
            2
        })
    }
}

/// The app store as the screen knows it (docs/APP-STORE.md).
#[derive(Clone, Debug, Default)]
pub struct AppStore {
    pub list: StoreList,
    pub apps: Vec<StoreApp>,
    /// Apps taken back: (id, up to this revision, why).
    pub withdrawn: Vec<(String, u32, String)>,
    pub work: Option<StoreWork>,
    /// Update All: how many still wait behind the one on its way.
    pub waiting: usize,
    /// The order Get Apps shows them in (`arrange`).
    pub order: Vec<String>,
    /// The icons and pictures that are on the player already, by the store's path.
    pub files: BTreeMap<String, PathBuf>,
    /// The picture ready to draw on the whole screen: an app and which of its pictures.
    pub picture: Option<(String, usize)>,
}

/// Whether `offer` asks for something the installed app may not do: the owner has to see that
/// first, so Update All leaves it out.
pub fn asks_for_more(own: &App, offer: &StoreApp) -> bool {
    let granted = |p| own.permissions.contains(p);
    !offer.permissions.iter().all(granted)
}

impl AppStore {
    pub fn app(&self, id: &str) -> Option<&StoreApp> {
        self.apps.iter().find(|a| a.id == id)
    }
    /// Put Get Apps in order: updates, new apps, the rest, and what is here already at the end.
    /// It stays while the page is open, so that nothing moves under the wheel.
    pub fn arrange(&mut self, own: &Apps) {
        let mut apps: Vec<&StoreApp> = self.apps.iter().collect();
        apps.sort_by_key(|app| match own.installed(&app.id) {
            Some(own) if self.update(own).is_some() => 0,
            Some(_) => 3,
            None if app.new => 1,
            None => 2,
        });
        self.order = apps.into_iter().map(|app| app.id.clone()).collect();
    }
    /// The store's apps in their order; one that came since then at the end.
    pub fn arranged(&self) -> Vec<&StoreApp> {
        let mut apps: Vec<&StoreApp> = self.apps.iter().collect();
        let place = |app: &StoreApp| self.order.iter().position(|id| *id == app.id);
        apps.sort_by_cached_key(|app| place(app).unwrap_or(usize::MAX));
        apps
    }
    /// The apps every word of `text` is found in, those named so first.
    pub fn search(&self, text: &str) -> Vec<&StoreApp> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let found = self.apps.iter();
        let mut found: Vec<_> = found
            .filter_map(|app| Some((app.found(&words)?, app)))
            .collect();
        found.sort_by_key(|(how, _)| *how);
        found.into_iter().map(|(_, app)| app).collect()
    }
    /// The categories that have apps, and how many.
    pub fn categories(&self) -> Vec<(Category, usize)> {
        let count = |c| self.apps.iter().filter(|a| a.category == Some(c)).count();
        let all = Category::ALL.into_iter().map(|c| (c, count(c)));
        all.filter(|(_, n)| *n > 0).collect()
    }
    /// Why the store took this app back, when it came from there.
    pub fn withdrawn(&self, app: &App) -> Option<&str> {
        self.withdrawn
            .iter()
            .find(|(id, last, _)| app.revision > 0 && *id == app.id && app.revision <= *last)
            .map(|(_, _, why)| &**why)
    }
    /// The store has a newer revision of this app of its own.
    pub fn update(&self, app: &App) -> Option<&StoreApp> {
        let newer = |offer: &&StoreApp| app.revision > 0 && offer.revision > app.revision;
        self.app(&app.id).filter(newer)
    }
    /// The installed apps with a newer revision this player can run, and that revision.
    pub fn updates<'a>(&'a self, apps: &'a Apps) -> impl Iterator<Item = (&'a App, &'a StoreApp)> {
        let own = apps.apps.iter().filter(|app| app.from.is_none());
        own.filter_map(|app| Some((app, self.update(app).filter(|offer| !offer.too_new)?)))
    }
}

/// How a program failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Failed {
    pub name: String,
    /// It started in place of Reborn, and Reborn took over again.
    pub replaced: bool,
    /// It ran, but never said that it was ready.
    pub silent: bool,
}

impl Failed {
    pub fn words(&self) -> String {
        let name = &self.name;
        match (self.replaced, self.silent) {
            (true, true) => format!("{name} didn't say it was ready, so Reborn took over."),
            (true, false) => format!("{name} kept stopping, so Reborn took over."),
            _ => format!("{name} stopped by itself the last time."),
        }
    }
}

/// What `y2-platform app list` tells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apps {
    pub apps: Vec<App>,
    /// Folders in Apps that can't be used: (folder, why).
    pub rejected: Vec<(String, String)>,
    /// The home that starts with the player, when it is not Reborn.
    pub other_home: Option<String>,
    /// The last program that ended by itself with an error.
    pub failed: Option<Failed>,
}

impl Apps {
    pub fn installed(&self, id: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.from.is_none() && a.id == id)
    }
    pub fn offered(&self, from: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.from.as_deref() == Some(from))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppRequest {
    Open(String),
    /// From its folder on a storage.
    Install(String),
    /// With everything it saved.
    Remove(String),
    /// Start this home with the player from now on.
    Home(String),
    /// Ask for the store's list when it is due.
    Store,
    /// Install or update from the store.
    Get(String),
    /// Update these from the store, one after the other.
    Update(Vec<String>),
    /// Stop that download, and what waits behind it.
    Cancel,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> AppStore {
        let app = |id: &str, category, new, revision| StoreApp {
            id: id.into(),
            name: id.to_uppercase(),
            author: "Ann".into(),
            description: format!("About {id} and music boxes"),
            category: Some(category),
            new,
            revision,
            ..StoreApp::default()
        };
        AppStore {
            apps: vec![
                app("chess", Category::Games, false, 1),
                app("music sync", Category::Music, true, 1),
                app("pinwork", Category::Games, false, 2),
                app("snake", Category::Games, true, 1),
            ],
            ..AppStore::default()
        }
    }

    fn ids(apps: &[&StoreApp]) -> Vec<String> {
        apps.iter().map(|app| app.id.clone()).collect()
    }

    #[test]
    fn updates_come_first_then_new_apps_and_what_is_here_last() {
        let mut store = store();
        let own = |id: &str| App {
            id: id.into(),
            revision: 1,
            ..App::default()
        };
        let mut apps = Apps {
            apps: vec![own("pinwork"), own("snake")],
            ..Apps::default()
        };
        store.arrange(&apps);
        let order = ["pinwork", "music sync", "chess", "snake"];
        assert_eq!(ids(&store.arranged()), order);
        apps.apps[0].revision = 2;
        assert_eq!(ids(&store.arranged()), order, "it stays until arranged");
        store.order.remove(0);
        assert_eq!(ids(&store.arranged())[3], "pinwork", "at the end");
    }

    #[test]
    fn what_an_app_may_do_is_said_in_words() {
        let named = ["files", "listening"].map(|name| Permission::named(name).unwrap());
        let words = "Can read your files and see your songs and what you played.";
        assert_eq!(may(&named), words);
        assert_eq!(Permission::named("new"), None);
    }

    #[test]
    fn a_search_finds_names_first_and_needs_every_word() {
        let store = store();
        assert_eq!(ids(&store.search("MUS"))[0], "music sync");
        assert_eq!(store.search("mus").len(), 4, "in the description");
        assert_eq!(ids(&store.search("games snake")), ["snake"]);
        assert!(store.search("snake zebra").is_empty());
        assert!(store.search("  ").is_empty());
        let count = [(Category::Games, 3), (Category::Music, 1)];
        assert_eq!(store.categories(), count);
    }
}
