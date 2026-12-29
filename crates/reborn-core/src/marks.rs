//! The stars the listener gave songs (y2r-qnwh.10): kept by the player, never in a song's file.
//! A song without any shows the rating its tags have (y2r-qnwh.19), which is not kept here.
//!
//! A mark is found by its song's path. One without a song there is set aside, never thrown away,
//! and comes back with its song: at the same path (a card that was out), under the same name and
//! size elsewhere (moved), or beside its old place with another ending (encoded anew).
use crate::{copies, Track, SESSION_MAX_BYTES};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, io::Write};

pub const MOST_STARS: u8 = 5;
pub const TOP_STARS: u8 = 4;
/// The same sound under other tags: its length is worked out anew, not always to the millisecond.
const SAME_LENGTH_MS: u64 = 100;
/// Set aside at most, of those whose song has its stars at a new place.
const KEEP_USED: usize = 5_000;
/// Stars given one by one are joined with the other marks at a start from here on, at most here.
const JOIN_AT_START: usize = 500;
const MOST_LINES: usize = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    /// 0: the listener took them away, which is not the same as never rated.
    stars: u8,
    /// `Marks::seq` when it was given: of two marks for one song the later one counts.
    seq: u64,
    /// `short` of the source's id and of the title.
    source: u32,
    size: u64,
    title: u32,
    duration_ms: u64,
    /// When it was given, in Unix seconds; none while the clock was not set, or by an older Reborn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<i64>,
    /// Of 100, as the computer gave it, when that is not whole stars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exact: Option<u8>,
    /// The rating last taken from the computer the songs are synced from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mac: Option<u8>,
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
    /// More changed than stars given to the songs at `given`: everything is written.
    #[serde(skip)]
    whole: bool,
    #[serde(skip)]
    given: BTreeSet<String>,
    /// In the file beside the marks.
    #[serde(skip)]
    lines: usize,
}

/// A line of the file beside the marks.
#[derive(Serialize, Deserialize)]
struct Given<'a> {
    path: Cow<'a, str>,
    mark: Cow<'a, Mark>,
}
fn later(path: &Path) -> PathBuf {
    path.with_extension("later")
}

/// Stars as text: filled, then outlined.
pub fn stars_text(stars: u8) -> String {
    let filled = usize::from(stars.min(MOST_STARS));
    "★".repeat(filled) + &"☆".repeat(usize::from(MOST_STARS) - filled)
}

/// A rating of 100 in whole stars, a half one counts as whole; at least one if there is any.
fn whole_stars(rating: u8) -> u8 {
    match rating {
        0 => 0,
        _ => (rating.saturating_add(10) / 20).clamp(1, MOST_STARS),
    }
}
fn tag_stars(track: &Track) -> u8 {
    track.tag_rating.map_or(0, whole_stars)
}
fn key(track: &Track) -> Cow<'_, str> {
    track.path.to_string_lossy()
}
/// A text only compared, kept as its FNV-1a hash: these files are read whole and have a limit.
pub(crate) fn short(text: &str) -> u32 {
    let step = |hash: u32, byte: u8| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    text.bytes().fold(0x811c_9dc5, step)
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
    fn rating(&self) -> u8 {
        let exact = self.exact.filter(|e| whole_stars(*e) == self.stars);
        exact.unwrap_or(self.stars.min(MOST_STARS) * 20)
    }
    fn describe(&mut self, track: &Track) -> bool {
        let before = self.clone();
        self.source = short(&track.source_id);
        self.size = track.size;
        self.title = short(&track.title);
        self.duration_ms = track.duration_ms;
        *self != before
    }
    fn same_length(&self, track: &Track) -> bool {
        self.duration_ms.abs_diff(track.duration_ms) < SAME_LENGTH_MS
    }
    /// Whether the file now at this mark's path is still its song. New tags change the title and
    /// the size, a new encoding the size: another song also has another length.
    fn fits(&self, track: &Track) -> bool {
        self.size == track.size || self.title == short(&track.title) || self.same_length(track)
    }
}

impl Marks {
    /// The marks at `path` or, if that is damaged, in its newest copy; else none. Then the stars
    /// given since, line by line: a line cut short by a power loss is passed over.
    pub fn load(path: &Path) -> Self {
        let mut marks = copies::load(path, Self::read).unwrap_or_default();
        let written = marks.seq;
        if copies::left_alone(path) {
            // The marks could not be read: what is given now is later than what they hold.
            marks.seq += 1 << 32;
        }
        let later = fs::read_to_string(later(path)).unwrap_or_default();
        for line in later.lines().filter(|l| !l.is_empty()) {
            marks.lines += 1;
            let Ok(Given { path, mark }) = serde_json::from_str::<Given>(line) else {
                continue;
            };
            if mark.seq > written {
                marks.seq = marks.seq.max(mark.seq);
                marks.songs.insert(path.into_owned(), mark.into_owned());
            }
        }
        if marks.lines >= JOIN_AT_START {
            marks.whole = true;
            marks.unsaved = true;
        }
        marks
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
    /// Write what changed since the last time; a failure is tried again. Stars given are added to
    /// a file beside `path`: all marks of a large library are megabytes.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        if !self.unsaved {
            return Ok(());
        }
        let many = self.lines + self.given.len() > MOST_LINES;
        let alone = copies::left_alone(path);
        if !alone && (self.whole || many || !path.is_file()) {
            let bytes = serde_json::to_vec(self).map_err(std::io::Error::other)?;
            if bytes.len() > SESSION_MAX_BYTES {
                return Err(std::io::Error::other("more than a start reads"));
            }
            let holds = |m: Self| !m.songs.is_empty() || !m.aside.is_empty();
            copies::save(path, &bytes, |b| Self::read(b).map(holds))?;
            // Left behind, its lines are older than the marks just written.
            let _ = fs::remove_file(later(path));
            self.lines = 0;
        } else {
            self.add_given(&later(path))?;
            self.lines += self.given.len();
        }
        self.given.clear();
        self.whole &= alone;
        self.unsaved = false;
        Ok(())
    }
    fn add_given(&self, path: &Path) -> std::io::Result<()> {
        let mut text = String::new();
        for at in &self.given {
            if let Some(mark) = self.songs.get(at) {
                let (path, mark) = (Cow::Borrowed(&**at), Cow::Borrowed(mark));
                // First the line's end: the one before may be cut short.
                text.push('\n');
                text += &serde_json::to_string(&Given { path, mark })?;
            }
        }
        let new = !path.exists();
        let mut file = fs::File::options().create(true).append(true).open(path)?;
        file.write_all(text.as_bytes())?;
        file.sync_data()?;
        match path.parent().filter(|_| new) {
            Some(folder) => fs::File::open(folder)?.sync_all(),
            None => Ok(()),
        }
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
    /// The listener's own stars, also none; without a word of theirs those in the file's tags.
    pub fn stars(&self, track: &Track) -> u8 {
        self.own(track).unwrap_or_else(|| tag_stars(track))
    }
    fn own(&self, track: &Track) -> Option<u8> {
        if self.songs.is_empty() {
            return None;
        }
        self.songs.get(&*key(track)).map(|m| m.stars)
    }
    /// The songs in `tracks` (indices) with four or five stars, the best first.
    pub fn top_rated(&self, tracks: &[Track]) -> Vec<usize> {
        let stars = tracks.iter().map(|t| self.stars(t)).enumerate();
        let mut found: Vec<_> = stars
            .filter(|&(i, stars)| stars >= TOP_STARS && tracks[i].is_music())
            .collect();
        found.sort_by_key(|&(_, stars)| std::cmp::Reverse(stars));
        found.into_iter().map(|(i, _)| i).collect()
    }
    /// Give `track` its stars; 0 takes them away, also those of its tags.
    pub fn rate(&mut self, track: &Track, stars: u8) {
        self.rate_at(track, stars, None);
    }
    /// `now` is the time from a clock that is set.
    pub fn rate_at(&mut self, track: &Track, stars: u8, now: Option<i64>) {
        let stars = stars.min(MOST_STARS);
        // Stars as the tags have them become the listener's own: later tags do not change them.
        if self.own(track).unwrap_or(0) == stars && (stars > 0 || self.stars(track) == 0) {
            return;
        }
        self.seq += 1;
        let mark = self.songs.entry(key(track).into_owned()).or_default();
        mark.stars = stars;
        mark.exact = None;
        mark.seq = self.seq;
        mark.at = now;
        mark.describe(track);
        self.given.insert(key(track).into_owned());
        self.changed();
    }

    /// The listener's own rating of 100, 0 if taken away, and the one last taken from the computer.
    /// None: they said nothing, whatever the tags have.
    pub fn rating(&self, track: &Track) -> Option<(u8, Option<u8>)> {
        let mark = self.songs.get(&*key(track))?;
        Some((mark.rating(), mark.mac))
    }
    /// The computer's rating, unless the own one is no longer `was`. Whether anything changed.
    pub fn take(&mut self, track: &Track, was: Option<u8>, rating: u8, mac: u8) -> bool {
        let (own, agreed) = self.rating(track).unzip();
        let same = own == Some(rating);
        if own != was || rating.max(mac) > 100 || (same && agreed.flatten() == Some(mac)) {
            return false;
        }
        self.seq += 1;
        let mark = self.songs.entry(key(track).into_owned()).or_default();
        mark.stars = whole_stars(rating);
        mark.exact = (!rating.is_multiple_of(20)).then_some(rating);
        mark.mac = Some(mac);
        mark.seq = self.seq;
        // The computer does not say when.
        mark.at = mark.at.filter(|_| same);
        mark.describe(track);
        self.given.insert(key(track).into_owned());
        self.unsaved = true;
        if !same {
            self.changed();
        }
        true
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
            self.whole = true;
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
            let (title, source) = (short(&track.title), short(&track.source_id));
            let latest = |at: Option<&Vec<usize>>, same: &dyn Fn(&Mark) -> bool| {
                let fitting = at?.iter().filter(|&&i| same(&self.aside[i].mark));
                fitting.max_by_key(|&&i| self.aside[i].mark.seq).copied()
            };
            // The file itself, wherever it is now, before another encoding of the song.
            let mark = latest(files.get(&(&*track.filename, track.size)), &|m| {
                m.title == title || m.same_length(track)
            })
            .or_else(|| {
                latest(places.get(stem(&path)), &|m| {
                    m.same_length(track) || (m.title == title && m.source == source)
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
