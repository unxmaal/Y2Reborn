//! What the Podcasts pages show of the subscriptions. Never an address, nor an id from a feed.
use crate::shelves::PODCASTS;
use crate::views_books::show_key;
use crate::{canvas::Icon, Item, Ui};
use reborn_core::{AppModel, Effect, PodcastRequest, Screen, Track};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PodcastsView {
    /// Counts up with every change; the rows are built again then.
    pub revision: u64,
    pub shows: Vec<Show>,
    /// What is going on now, in one line.
    pub busy: Option<String>,
    /// Lists of feeds that lie in a Podcasts folder.
    pub lists: Vec<PathBuf>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Show {
    pub key: String,
    pub name: String,
    pub episodes: Vec<Episode>,
    /// New ones are downloaded by themselves.
    pub auto: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Episode {
    pub number: u32,
    pub title: String,
    pub published: Option<i64>,
    pub seconds: Option<u32>,
    pub bytes: Option<u64>,
    /// The player downloaded it.
    pub path: Option<PathBuf>,
    /// "Waiting", "12 of 23 MB".
    pub state: Option<String>,
}

/// A question of these pages: `ASK`, what, ":" and about what. Like the lists a filter of
/// Audiobooks and no screen of its own.
const ASK: &str = "podcasts:ask:";
const REMOVE: &str = "remove";
const DELETE: &str = "delete";
const LIST: &str = "list";

fn question(filter: &str) -> Option<(&str, &str)> {
    filter.strip_prefix(ASK)?.split_once(':')
}
/// Whether an Audiobooks page with this filter is one of Podcasts.
pub fn is_podcasts(filter: &str) -> bool {
    filter == PODCASTS || show_key(filter).is_some() || question(filter).is_some()
}
pub(crate) fn title(filter: &str) -> Option<&'static str> {
    if filter == PODCASTS {
        return Some("Podcasts");
    }
    question(filter).map(|(what, _)| match what {
        REMOVE => "Remove Podcast?",
        DELETE => "Delete Download?",
        _ => "Delete the List?",
    })
}
fn question_rows(what: &str) -> Vec<Item> {
    let (no, yes, about) = match what {
        REMOVE => ("Keep", "Remove", "Its files stay on the player"),
        DELETE => ("Keep", "Delete", "It can be downloaded again"),
        _ => (
            "Keep the File",
            "Delete the File",
            "It holds your podcast addresses",
        ),
    };
    vec![
        Item::new(no, "podcast_no"),
        Item::new(yes, "podcast_yes").with_secondary(about),
    ]
}

/// The sign of a row of these pages that is no episode in the library.
pub(crate) fn sign(key: &str) -> Option<Icon> {
    Some(match key.split(':').next()? {
        "podcast_get" => Icon::Download,
        "podcast_update" => Icon::Refresh,
        "podcast_add" | "podcast_list" => Icon::Plus,
        "podcast_no" => Icon::Back,
        "podcast_stop" | "podcast_yes" | "podcast_remove" => Icon::Close,
        "podcast_old" | "podcast_auto" => Icon::Sliders,
        _ => return None,
    })
}

fn day(at: i64) -> String {
    let t = reborn_core::clock::civil(at);
    format!(
        "{} {} {}",
        t.day,
        &crate::date_time::month_name(t.month)[..3],
        t.year
    )
}
fn row(key: &str, e: &Episode) -> Item {
    let about = match (&e.state, &e.path) {
        (Some(state), _) => state.clone(),
        (None, Some(_)) => "Downloaded, being added".into(),
        (None, None) => {
            let minutes = |s: u32| format!("{} min", s.div_ceil(60));
            let size = |b: u64| format!("{} MB", b.div_ceil(1_000_000));
            let parts = [
                Some("Download".into()),
                e.published.map(day),
                e.bytes.map(size),
                e.seconds.map(minutes),
            ];
            parts
                .into_iter()
                .flatten()
                .collect::<Vec<String>>()
                .join(" · ")
        }
    };
    Item::new(e.title.clone(), format!("podcast_get:{}:{key}", e.number)).with_secondary(about)
}

impl PodcastsView {
    fn show(&self, key: &str) -> Option<&Show> {
        self.shows.iter().find(|s| s.key == key)
    }
    /// Whether the player downloaded this file, and so may delete it.
    pub(crate) fn owns(&self, path: &Path) -> bool {
        let mut episodes = self.shows.iter().flat_map(|s| &s.episodes);
        episodes.any(|e| e.path.as_deref() == Some(path))
    }
    /// How many of a show's episodes are only in its feed, `here` being those in the library.
    pub(crate) fn elsewhere(&self, key: &str, here: &HashSet<&Path>) -> usize {
        let show = self.show(key);
        let episodes = show.into_iter().flat_map(|s| &s.episodes);
        episodes.filter(|e| !in_library(e, here)).count()
    }

    /// The rows below the shows.
    pub(crate) fn actions(&self, m: &AppModel) -> Vec<Item> {
        let mut rows = Vec::new();
        if let Some(busy) = &self.busy {
            rows.push(Item::new("Stop", "podcast_stop").with_secondary(busy));
        } else if !self.shows.is_empty() {
            rows.push(Item::new("Look for New Episodes", "podcast_update"));
        }
        rows.push(Item::new("Add Podcast", "podcast_add").with_secondary("Type its address"));
        for (n, list) in self.lists.iter().enumerate() {
            let name = list.file_name().unwrap_or_default().to_string_lossy();
            rows.push(
                Item::new(format!("Add All in {name}"), format!("podcast_list:{n}"))
                    .with_secondary("List of podcasts"),
            );
        }
        if !self.shows.is_empty() {
            let after = if m.settings.podcasts_delete_played {
                "Deleted after a day"
            } else {
                "Kept"
            };
            rows.push(Item::new("Heard Downloads", "podcast_old").with_secondary(after));
        }
        rows
    }

    /// The page of the show `key`: `here` are its episodes in the library with their paths and
    /// times, and those only in its feed stand between them by date.
    pub(crate) fn episodes(&self, key: &str, here: Vec<(Item, &Path, i64)>) -> Vec<Item> {
        let Some(show) = self.show(key) else {
            return here.into_iter().map(|(item, ..)| item).collect();
        };
        let dates: HashMap<&Path, i64> = show
            .episodes
            .iter()
            .filter_map(|e| Some((e.path.as_deref()?, e.published?)))
            .collect();
        let known: HashSet<&Path> = here.iter().map(|(_, path, _)| *path).collect();
        let mut rows: Vec<(i64, Item)> = here
            .into_iter()
            .map(|(item, path, at)| (dates.get(path).copied().unwrap_or(at), item))
            .collect();
        let others = show.episodes.iter().filter(|e| !in_library(e, &known));
        rows.extend(others.map(|e| (e.published.unwrap_or(0), row(key, e))));
        // What was begun first, then the newest.
        rows.sort_by_key(|(at, item)| (item.progress.is_none(), std::cmp::Reverse(*at)));
        let mut rows: Vec<Item> = rows.into_iter().map(|(_, item)| item).collect();
        let auto = if show.auto {
            "Newest 3, on Wi-Fi"
        } else {
            "Off"
        };
        rows.push(Item::new("Automatic Downloads", "podcast_auto").with_secondary(auto));
        rows.push(Item::new("Remove Podcast", "podcast_remove"));
        rows
    }
}
fn in_library(e: &Episode, here: &HashSet<&Path>) -> bool {
    e.path.as_deref().is_some_and(|path| here.contains(path))
}

/// The rows of a question, when `filter` is one.
pub(crate) fn question_page(filter: &str) -> Option<Vec<Item>> {
    question(filter).map(|(what, _)| question_rows(what))
}

impl Ui {
    /// The list at `path` was read: offer to delete it.
    pub fn ask_about_podcast_list(m: &mut AppModel, path: &Path) {
        Self::ask(m, LIST, &path.to_string_lossy());
    }
    fn ask(m: &mut AppModel, what: &str, about: &str) {
        Self::go(m, Screen::Audiobooks, format!("{ASK}{what}:{about}"));
    }
    /// A row of these pages; nothing when `key` is none.
    pub(crate) fn podcast_row(
        &mut self,
        m: &mut AppModel,
        tracks: &[Track],
        key: &str,
    ) -> Option<Effect> {
        if m.screen == Screen::Book && key == "podcast_delete" {
            let book = self.book(tracks, &m.navigation.filter)?;
            let path = tracks.get(*book.parts.first()?)?.path.to_string_lossy();
            Self::ask(m, DELETE, &path);
            return Some(Effect::None);
        }
        if m.screen != Screen::Audiobooks {
            return None;
        }
        let filter = m.navigation.filter.clone();
        let request = match key.split_once(':').map_or((key, ""), |(k, rest)| (k, rest)) {
            ("podcast_stop", _) => PodcastRequest::Cancel,
            ("podcast_update", _) => PodcastRequest::Update,
            ("podcast_add", _) => {
                let purpose = crate::keyboard::Purpose::PodcastAddress;
                self.keyboard = Some(crate::keyboard::Keyboard::new(purpose, "https://"));
                return Some(Effect::None);
            }
            ("podcast_list", n) => {
                PodcastRequest::Read(self.podcasts.lists.get(n.parse::<usize>().ok()?)?.clone())
            }
            ("podcast_old", _) => {
                let on = !m.settings.podcasts_delete_played;
                return Some(Effect::SetPodcastsDeletePlayed(on));
            }
            ("podcast_get", rest) => {
                let (number, show) = rest.split_once(':')?;
                PodcastRequest::Get(show.into(), number.parse().ok()?)
            }
            ("podcast_auto", _) => {
                let show = self.podcasts.show(show_key(&filter)?)?;
                PodcastRequest::ByItself(show.key.clone(), !show.auto)
            }
            ("podcast_remove", _) => {
                Self::ask(m, REMOVE, show_key(&filter)?);
                return Some(Effect::None);
            }
            ("podcast_no", _) => {
                Self::back(m);
                return Some(Effect::None);
            }
            ("podcast_yes", _) => {
                let (what, about) = question(&filter)?;
                Self::back(m);
                match what {
                    REMOVE => {
                        // Its page may have nothing left to show.
                        Self::back(m);
                        PodcastRequest::Remove(about.into())
                    }
                    DELETE => {
                        Self::back(m);
                        PodcastRequest::Delete(about.into())
                    }
                    _ => PodcastRequest::DeleteList(about.into()),
                }
            }
            _ => return None,
        };
        Some(Effect::Podcast(request))
    }
}

#[cfg(test)]
#[path = "podcasts_tests.rs"]
mod tests;
