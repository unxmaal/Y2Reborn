//! The podcasts the owner subscribed to (`state/podcasts.json`): each feed's address, which may
//! hold a secret, its newest episodes, and which files the player itself downloaded.
use crate::{
    feed::{self, Feed},
    sort::fold,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A larger file is neither written nor read.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// 2020: an earlier time comes from a clock that was not set.
const CLOCK_SET: i64 = 1_577_836_800;
const MAX_FOLDER: usize = 60;
const MAX_ETAG: usize = 200;
/// What is downloaded by itself: so many of a show's newest episodes, all together at most this.
pub const AUTO_EPISODES: usize = 3;
pub const AUTO_BYTES: u64 = 1_000_000_000;
/// The smallest room worth a try when a feed does not say how large an episode is.
pub const LEAST_ROOM: u64 = 1_000_000;
/// A feed is asked by itself at most this often, and an episode is tried this many times.
const AUTO_ASKED: i64 = 3 * HOUR;
const AUTO_TRIES: usize = 5;
const MAX_HAD: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subscriptions {
    pub feeds: Vec<Subscription>,
    /// Unix seconds of the last look for new episodes.
    pub asked: i64,
    /// The owner was told that played downloads are deleted.
    pub told: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subscription {
    pub name: String,
    /// Its folder below Podcasts, which is the show's name in the lists.
    pub folder: String,
    pub url: String,
    /// The feed came from the home network, so its episodes may too.
    pub home: bool,
    pub etag: String,
    pub episodes: Vec<Known>,
    /// The owner wants new episodes downloaded by themselves.
    pub auto: bool,
    /// Unix seconds when this feed was last asked.
    pub looked: i64,
    /// Numbers of episodes that were here, or that the owner stopped: not by themselves again.
    pub had: Vec<u32>,
    /// The number of an episode for each time it did not come by itself.
    pub failed: Vec<u32>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub id: String,
    pub title: String,
    pub url: String,
    pub published: Option<i64>,
    pub seconds: Option<u32>,
    pub bytes: Option<u64>,
    pub file: Option<Download>,
}
/// A file the player wrote. With another size it is somebody else's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Download {
    pub path: PathBuf,
    pub bytes: u64,
    /// Unix seconds when it was whole.
    pub at: i64,
    /// It came by itself.
    pub auto: bool,
    /// The card it is on: all are mounted at one place. None inside, and where an older player or a
    /// card without an identity left it unsaid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
}

// An address must not get into a log by way of `{:?}`.
impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut shown = f.debug_struct("Subscription");
        shown.field("folder", &self.folder);
        shown.field("episodes", &self.episodes.len()).finish()
    }
}
impl std::fmt::Debug for Known {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut shown = f.debug_struct("Known");
        shown.field("title", &self.title);
        shown.field("file", &self.file).finish()
    }
}

/// `name` as a file or folder name on any card, at most `most` letters; empty when nothing is left.
fn file_name(name: &str, most: usize) -> String {
    let clean = |c: char| {
        if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
            ' '
        } else {
            c
        }
    };
    let name: String = name.chars().map(clean).collect();
    let words: Vec<&str> = name.split_whitespace().collect();
    let short: String = words.join(" ").chars().take(most).collect();
    short.trim_matches(['.', ' ']).to_owned()
}

/// A number made from an episode's id, which itself may hold a secret.
pub fn episode_number(episode: &Known) -> u32 {
    let mix = |hash: u32, b: u8| (hash ^ u32::from(b)).wrapping_mul(0x0100_0193);
    episode.id.bytes().fold(0x811c_9dc5, mix)
}

/// The name of an episode's file without its ending: date, title and a number made from its id, so
/// two episodes do not share one.
pub fn episode_file(episode: &Known) -> String {
    let day = episode.published.map(|at| {
        let day = crate::clock::civil(at);
        format!("{:04}-{:02}-{:02} ", day.year, day.month, day.day)
    });
    let number = episode_number(episode);
    let title = file_name(&episode.title, 60);
    format!("{}{title} {number:08x}", day.unwrap_or_default())
}

fn remember(had: &mut Vec<u32>, number: u32) {
    had.retain(|n| *n != number);
    had.push(number);
    let over = had.len().saturating_sub(MAX_HAD);
    had.drain(..over);
}

impl Subscriptions {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_BYTES {
            return None;
        }
        let mut read: Self = serde_json::from_slice(bytes).ok()?;
        read.feeds.truncate(feed::MAX_FEEDS);
        Some(read)
    }
    /// The file's bytes. Were it too large, every feed forgets its older half until it fits;
    /// downloads are never forgotten.
    pub fn write(&mut self) -> Result<Vec<u8>, String> {
        let mut most = feed::MAX_EPISODES;
        loop {
            let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
            if bytes.len() <= MAX_BYTES {
                return Ok(bytes);
            }
            if most == 0 {
                return Err("too large".into());
            }
            most /= 2;
            self.feeds.iter_mut().for_each(|f| f.keep(most));
        }
    }

    pub fn get(&self, key: &str) -> Option<&Subscription> {
        self.feeds.iter().find(|f| f.key() == key)
    }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Subscription> {
        self.feeds.iter_mut().find(|f| f.key() == key)
    }
    /// Subscribe to `url`, called `name`; its key, or in the owner's words why not.
    pub fn subscribe(&mut self, name: &str, url: &str) -> Result<String, &'static str> {
        if !feed::web_address(url) {
            return Err("This isn't a web address.");
        }
        if self.feeds.iter().any(|f| f.url == url) {
            return Err("You already have this podcast.");
        }
        if self.feeds.len() >= feed::MAX_FEEDS {
            return Err("There are 100 podcasts already. Remove one first.");
        }
        let wanted = Some(file_name(name, MAX_FOLDER)).filter(|n| !fold(n).is_empty());
        let wanted = wanted.unwrap_or_else(|| "Podcast".into());
        let mut folder = wanted.clone();
        let mut number = 1;
        while self.get(&fold(&folder)).is_some() {
            number += 1;
            folder = format!("{wanted} {number}");
        }
        let key = fold(&folder);
        self.feeds.push(Subscription {
            name: name.to_owned(),
            folder,
            url: url.to_owned(),
            ..Default::default()
        });
        Ok(key)
    }
    /// Forget a feed. Its files stay and are the owner's from now on.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.feeds.len();
        self.feeds.retain(|f| f.key() != key);
        self.feeds.len() < before
    }

    /// Whether to look for new episodes when Podcasts is opened; also after the clock went back.
    pub fn due(&self, now: i64) -> bool {
        !self.feeds.is_empty() && !(self.asked..self.asked.saturating_add(HOUR)).contains(&now)
    }

    /// All files the player downloaded and has not deleted.
    pub fn downloads(&self) -> impl Iterator<Item = &Download> {
        let episodes = self.feeds.iter().flat_map(|f| &f.episodes);
        episodes.filter_map(|e| e.file.as_ref())
    }
    /// The downloads finished more than a day ago. `finished` says when, and nothing for one that
    /// is starred, heard half or not at all; a time before the download is from a wrong clock.
    pub fn played(&self, now: i64, finished: impl Fn(&Path) -> Option<i64>) -> Vec<Download> {
        let old = |d: &&Download| {
            finished(&d.path).is_some_and(|at| at >= d.at.max(CLOCK_SET) && now - at > DAY)
        };
        self.downloads().filter(old).cloned().collect()
    }
    /// The file at `path` is deleted, or is not the player's any more.
    pub fn let_go(&mut self, path: &Path) {
        for feed in &mut self.feeds {
            let (episodes, had) = (&mut feed.episodes, &mut feed.had);
            for e in episodes {
                if e.file.as_ref().is_some_and(|d| d.path == path) {
                    e.file = None;
                    remember(had, episode_number(e));
                }
            }
        }
    }

    pub fn any_auto(&self) -> bool {
        self.feeds.iter().any(|f| f.auto)
    }
    /// The shows whose feeds may be asked by themselves now, the one asked longest ago first.
    pub fn auto_feeds(&self, now: i64) -> Vec<String> {
        let rests = |at: i64| (at..at.saturating_add(AUTO_ASKED)).contains(&now);
        let due = self.feeds.iter().filter(|f| f.auto && !rests(f.looked));
        let mut due: Vec<_> = due.collect();
        due.sort_by_key(|f| f.looked);
        due.into_iter().map(Subscription::key).collect()
    }
    /// How much more may come by itself.
    pub fn auto_room(&self) -> u64 {
        let own = self.downloads().filter(|d| d.auto).map(|d| d.bytes);
        AUTO_BYTES.saturating_sub(own.sum())
    }
    /// The episode to download by itself with `room` bytes left: the newest one missing.
    pub fn auto_episode(&self, room: u64) -> Option<(String, u32)> {
        let fits = |e: &&Known| e.bytes.unwrap_or(0).max(LEAST_ROOM) <= room;
        let shows = self.feeds.iter().filter(|f| f.auto);
        shows
            .filter_map(|f| Some((f, f.auto_missing().find(fits)?)))
            .max_by_key(|(_, e)| e.published)
            .map(|(f, e)| (f.key(), episode_number(e)))
    }
}

impl Subscription {
    /// The key of its show in the lists.
    pub fn key(&self) -> String {
        fold(&self.folder)
    }
    /// Take in what the feed says now; how many episodes it did not have before.
    pub fn merge(&mut self, feed: Feed, etag: &str) -> usize {
        let before = std::mem::take(&mut self.episodes);
        let mut before: std::collections::BTreeMap<String, Known> =
            before.into_iter().map(|e| (e.id.clone(), e)).collect();
        let mut seen = std::collections::HashSet::new();
        let mut new = 0;
        for e in feed.episodes {
            // The same id twice is the same episode.
            if !seen.insert(e.id.clone()) {
                continue;
            }
            let old = before.remove(&e.id);
            new += usize::from(old.is_none());
            self.episodes.push(Known {
                id: e.id,
                title: e.title,
                url: e.url,
                published: e.published,
                seconds: e.seconds,
                bytes: e.bytes,
                file: old.and_then(|o| o.file),
            });
        }
        // No longer in the feed, but still on the card.
        let left = before.into_values().filter(|e| e.file.is_some());
        self.episodes.extend(left);
        self.episodes
            .sort_by_key(|e| std::cmp::Reverse(e.published));
        // Too long or odd: then the feed is read whole every time.
        let good = etag.len() <= MAX_ETAG && !etag.contains(char::is_control);
        self.etag = if good { etag.into() } else { String::new() };
        if self.name.is_empty() {
            self.name = feed.title;
        }
        self.keep(feed::MAX_EPISODES);
        new
    }
    fn auto_missing(&self) -> impl Iterator<Item = &Known> {
        let here = self.episodes.iter().filter_map(|e| e.file.as_ref());
        let full = here.filter(|d| d.auto).count() >= AUTO_EPISODES;
        let newest = self.episodes.iter().take(AUTO_EPISODES);
        newest.filter(move |e| {
            let number = episode_number(e);
            let tries = self.failed.iter().filter(|n| **n == number).count();
            !full && e.file.is_none() && !self.had.contains(&number) && tries < AUTO_TRIES
        })
    }
    /// The owner stopped this episode: it does not come by itself any more.
    pub fn decline(&mut self, number: u32) {
        remember(&mut self.had, number);
    }
    pub fn did_not_come(&mut self, number: u32) {
        self.failed.push(number);
        let over = self.failed.len().saturating_sub(MAX_HAD);
        self.failed.drain(..over);
    }
    /// The newest `most` episodes and every downloaded one.
    fn keep(&mut self, most: usize) {
        let before = self.episodes.len();
        let mut at = 0;
        self.episodes.retain(|e| {
            at += 1;
            at <= most || e.file.is_some()
        });
        if self.episodes.len() < before {
            // Else the server would say "unchanged", and they would never come back.
            self.etag.clear();
        }
    }
}

#[cfg(test)]
#[path = "subscriptions_tests.rs"]
mod tests;
