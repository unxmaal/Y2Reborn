//! The stars the listener gave songs (y2r-qnwh.10): kept by the player, never in a song's file.
//!
//! A mark is found by its song's path. One without a song there is set aside, never thrown away,
//! and comes back with its song: at the same path (a card that was out), under the same name and
//! size elsewhere (moved), or beside its old place with another ending (encoded anew).
use crate::{copies, Track};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const MOST_STARS: u8 = 5;
/// The same sound under other tags: its length is worked out anew, not always to the millisecond.
const SAME_LENGTH_MS: u64 = 100;
/// Set aside at most, of those whose song has its stars at a new place.
const KEEP_USED: usize = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    /// 0: the listener took them away, which is not the same as never rated.
    stars: u8,
    /// `Marks::seq` when it was given: of two marks for one song the later one counts.
    seq: u64,
    source: String,
    size: u64,
    title: String,
    duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Aside {
    path: String,
    /// Its song was found at another place.
    #[serde(default)]
    used: bool,
    mark: Mark,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Marks {
    seq: u64,
    /// By the song's path.
    songs: HashMap<String, Mark>,
    #[serde(default)]
    aside: Vec<Aside>,
    /// Changes with every mark (lists are built again).
    #[serde(skip)]
    generation: u64,
    #[serde(skip)]
    unsaved: bool,
}

/// Stars as text: filled, then outlined.
pub fn stars_text(stars: u8) -> String {
    let filled = usize::from(stars.min(MOST_STARS));
    "★".repeat(filled) + &"☆".repeat(usize::from(MOST_STARS) - filled)
}

fn key(track: &Track) -> Cow<'_, str> {
    track.path.to_string_lossy()
}
fn stem(path: &str) -> &str {
    let name = path.rfind('/').map_or(0, |at| at + 1);
    path[name..]
        .rfind('.')
        .map_or(path, |dot| &path[..name + dot])
}
fn name(path: &str) -> Option<&str> {
    Path::new(path).file_name()?.to_str()
}

impl Mark {
    fn describe(&mut self, track: &Track) -> bool {
        let before = self.clone();
        self.source.clone_from(&track.source_id);
        self.size = track.size;
        self.title.clone_from(&track.title);
        self.duration_ms = track.duration_ms;
        *self != before
    }
    fn same_length(&self, track: &Track) -> bool {
        self.duration_ms.abs_diff(track.duration_ms) < SAME_LENGTH_MS
    }
    /// Whether the file now at this mark's path is still its song. New tags change the title and
    /// the size, a new encoding the size: another song also has another length.
    fn fits(&self, track: &Track) -> bool {
        self.size == track.size || self.title == track.title || self.same_length(track)
    }
}

impl Marks {
    /// The marks at `path` or, if that is damaged, in its newest copy; else none.
    pub fn load(path: &Path) -> Self {
        copies::load(path, Self::read).unwrap_or_default()
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
    /// Write what changed since the last time; a failure is tried again.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        if self.unsaved {
            let bytes = serde_json::to_vec(self).map_err(std::io::Error::other)?;
            let holds = |m: Self| !m.songs.is_empty() || !m.aside.is_empty();
            copies::save(path, &bytes, |b| Self::read(b).map(holds))?;
            self.unsaved = false;
        }
        Ok(())
    }
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.unsaved = true;
    }
    pub fn stars(&self, track: &Track) -> u8 {
        if self.songs.is_empty() {
            return 0;
        }
        let mark = self.songs.get(&*key(track));
        mark.map_or(0, |m| m.stars)
    }
    /// Give `track` its stars; 0 takes them away.
    pub fn rate(&mut self, track: &Track, stars: u8) {
        let stars = stars.min(MOST_STARS);
        if self.stars(track) == stars {
            return;
        }
        self.seq += 1;
        let mark = self.songs.entry(key(track).into_owned()).or_default();
        mark.stars = stars;
        mark.seq = self.seq;
        mark.describe(track);
        self.changed();
    }

    /// The library was read again: `tracks` in place of `was`. A song on a card that is out is
    /// still among them, not online; gone is only one the library had and dropped.
    pub fn follow(&mut self, tracks: &[Track], was: &[Track]) {
        if self.songs.is_empty() && self.aside.is_empty() {
            return;
        }
        let mut changed = false;
        let mut missing: HashSet<String> = self.songs.keys().cloned().collect();
        let mut free: Vec<&Track> = vec![];
        for track in tracks {
            let path = key(track);
            // Without a length its tags are not read yet, or the file cannot be.
            let known = track.online && track.duration_ms > 0;
            let Some(mark) = self.songs.get_mut(&*path) else {
                if known {
                    free.push(track);
                }
                continue;
            };
            missing.remove(&*path);
            if !known {
                continue;
            }
            if mark.fits(track) {
                changed |= mark.describe(track);
            } else {
                self.set_aside(&path);
                free.push(track);
                changed = true;
            }
        }
        if !missing.is_empty() {
            for path in was.iter().map(key).filter(|p| missing.contains(&**p)) {
                self.set_aside(&path);
                changed = true;
            }
        }
        changed |= self.bring_back(&free);
        if changed {
            self.changed();
        }
    }
    fn set_aside(&mut self, path: &str) {
        if let Some(mark) = self.songs.remove(path) {
            let path = path.to_owned();
            let used = false;
            self.aside.push(Aside { path, used, mark });
        }
    }
    /// Give songs without a mark the one set aside for them.
    fn bring_back(&mut self, free: &[&Track]) -> bool {
        if self.aside.is_empty() {
            return false;
        }
        let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut files: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
        for (i, a) in self.aside.iter().enumerate() {
            places.entry(stem(&a.path)).or_default().push(i);
            if let Some(name) = name(&a.path).filter(|_| a.mark.size > 0) {
                files.entry((name, a.mark.size)).or_default().push(i);
            }
        }
        let mut found = vec![];
        for track in free {
            let path = key(track);
            let latest = |at: Option<&Vec<usize>>, same: &dyn Fn(&Mark) -> bool| {
                let fitting = at?.iter().filter(|&&i| same(&self.aside[i].mark));
                fitting.max_by_key(|&&i| self.aside[i].mark.seq).copied()
            };
            // The file itself, wherever it is now, before another encoding of the song.
            let mark = latest(files.get(&(&*track.filename, track.size)), &|m| {
                m.title == track.title || m.same_length(track)
            })
            .or_else(|| {
                latest(places.get(stem(&path)), &|m| {
                    m.same_length(track) || (m.title == track.title && m.source == track.source_id)
                })
            });
            if let Some(i) = mark {
                found.push((i, path, *track));
            }
        }
        let mut back = HashSet::new();
        for (i, path, track) in &found {
            let aside = &mut self.aside[*i];
            aside.used = true;
            if aside.path == *path {
                back.insert(*i);
            }
            let mut mark = aside.mark.clone();
            mark.describe(track);
            self.songs.insert(path.clone().into_owned(), mark);
        }
        let mut at = 0..;
        self.aside
            .retain(|_| !at.next().is_some_and(|i| back.contains(&i)));
        let used = self.aside.iter().filter(|a| a.used).count();
        let mut over = used.saturating_sub(KEEP_USED);
        self.aside.retain(|a| {
            let drop = a.used && over > 0;
            over -= usize::from(drop);
            !drop
        });
        !found.is_empty()
    }
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
