//! What the listener played, for Music's Recently Played and Most Played (Y2Reborn #158), and
//! what arrived last, for Recently Added (#109).
//!
//! A play counts by the scrobbling rule (`scrobble::Tracker`: heard for half the song or four
//! minutes; seeks, pauses and skips add nothing), with or without Last.fm and whatever the
//! song's tags say. Each song keeps its play count and when it was last played, as a sequence
//! number rather than a time (the clock may not be set). The record is keyed by the song's
//! path, so a rescan or a rebuilt library keeps it. Pure logic: the player loads and saves it.
use crate::{copies, marks::short, scrobble::MIN_TRACK_MS, Track};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How many songs each of the three lists shows.
pub const LIST_LEN: usize = 100;
/// Songs remembered at most; the least played go first, never the last `LIST_LEN` played.
const KEEP: usize = 5_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Stat {
    plays: u32,
    /// `PlayStats::seq` when it last counted.
    last: u64,
    /// The file's size, by which a moved song is found again; 0: not known yet.
    #[serde(default)]
    size: u64,
    /// Unix seconds of the last play; 0: the clock was not set (`stamp`).
    #[serde(default, skip_serializing_if = "is_zero")]
    at: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    skips: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    skipped_at: i64,
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// The lost records and the library's songs with one file name and size.
type Pair<'a> = (Vec<&'a str>, Vec<&'a str>);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayStats {
    seq: u64,
    /// By the song's path.
    songs: HashMap<String, Stat>,
    /// Songs played whose record made room for others (`KEEP`), by `short`: not "never played".
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    faded: HashSet<u32>,
    /// Changes with every counted play (the lists are built again).
    #[serde(skip)]
    generation: u64,
    /// Songs with a record that left the library while the player ran.
    #[serde(skip)]
    lost: HashSet<String>,
}

/// Whether a play of `track` can count: a song long enough, not a station, book or film.
pub fn counts(track: &Track) -> bool {
    track.is_music() && !track.is_radio() && track.duration_ms >= MIN_TRACK_MS
}

impl PlayStats {
    /// The record at `path` or, if that is damaged, in its newest copy; else empty.
    pub fn load(path: &Path) -> Self {
        copies::load(path, Self::read).unwrap_or_default()
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        copies::save(path, &bytes, |b| Self::read(b).map(|s| !s.songs.is_empty()))
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// Forgets every play (Clear Listening History).
    pub fn clear(&mut self) {
        self.songs.clear();
        self.generation = self.generation.wrapping_add(1);
    }
    /// One counted play of `track`.
    pub fn record(&mut self, track: &Track) {
        if !counts(track) {
            return;
        }
        self.seq += 1;
        self.generation = self.generation.wrapping_add(1);
        let stat = self
            .songs
            .entry(track.path.to_string_lossy().into_owned())
            .or_default();
        stat.plays = stat.plays.saturating_add(1);
        stat.last = self.seq;
        stat.at = 0;
        if track.size > 0 {
            stat.size = track.size;
        }
        if self.songs.len() > KEEP {
            let mut lasts: Vec<u64> = self.songs.values().map(|s| s.last).collect();
            lasts.sort_unstable();
            let recent = lasts[lasts.len() - LIST_LEN];
            let mut old: Vec<_> = self.songs.iter().filter(|(_, s)| s.last < recent).collect();
            old.sort_unstable_by_key(|(_, s)| (s.plays, s.last));
            let gone = old.into_iter().take(lasts.len() - KEEP);
            let gone: Vec<String> = gone.map(|(path, _)| path.clone()).collect();
            for path in gone {
                if self.songs.remove(&path).is_some_and(|s| s.plays > 0) {
                    self.faded.insert(short(&path));
                }
            }
        }
    }
    /// `track` was skipped near its start.
    pub fn skip(&mut self, track: &Track) {
        if !counts(track) {
            return;
        }
        let stat = self
            .songs
            .entry(track.path.to_string_lossy().into_owned())
            .or_default();
        stat.skips += 1;
        stat.skipped_at = 0;
        if track.size > 0 {
            stat.size = track.size;
        }
        self.generation = self.generation.wrapping_add(1);
    }
    /// The last play or skip of the song at `path` was at `unix`, known once the clock is set.
    pub fn stamp(&mut self, path: &Path, skip: bool, unix: i64) {
        let Some(stat) = path.to_str().and_then(|p| self.songs.get_mut(p)) else {
            return;
        };
        *(if skip {
            &mut stat.skipped_at
        } else {
            &mut stat.at
        }) = unix;
        self.generation = self.generation.wrapping_add(1);
    }
    /// The songs that can count and never did, the latest added first.
    pub fn never_played(&self, tracks: &[Track]) -> Vec<usize> {
        let mut found: Vec<usize> = (0..tracks.len())
            .filter(|&i| counts(&tracks[i]) && self.plays_known(&tracks[i]) == 0)
            .collect();
        found.sort_unstable_by_key(|&i| Reverse((tracks[i].added, tracks[i].mtime, i)));
        found
    }
    /// Moved songs keep their record. Gone is only a song the library had (`was`) and dropped (`tracks`).
    pub fn follow(&mut self, tracks: &[Track], was: &[Track]) -> bool {
        let mut changed = false;
        let mut gone: HashSet<&str> = self.songs.keys().map(String::as_str).collect();
        let mut sizes = vec![];
        for t in tracks {
            let Some(path) = t.path.to_str().filter(|p| gone.remove(p)) else {
                continue;
            };
            if t.size > 0 && self.songs[path].size != t.size {
                sizes.push((path, t.size));
            }
        }
        self.lost.retain(|path| gone.contains(path.as_str()));
        if !gone.is_empty() {
            let had = was.iter().filter_map(|t| t.path.to_str());
            self.lost
                .extend(had.filter(|p| gone.contains(p)).map(str::to_owned));
        }
        // Only a name and size that one lost record and one unplayed song have is the same song.
        let mut pairs: HashMap<(&str, u64), Pair> = HashMap::new();
        for path in self.lost.iter().map(String::as_str) {
            let name = Path::new(path).file_name().and_then(|n| n.to_str());
            if let Some(name) = name.filter(|_| self.songs[path].size > 0) {
                let key = (name, self.songs[path].size);
                pairs.entry(key).or_default().0.push(path);
            }
        }
        for t in tracks {
            if pairs.is_empty() {
                break;
            }
            if let Some((_, found)) = pairs.get_mut(&(t.filename.as_str(), t.size)) {
                found.extend(t.path.to_str());
            }
        }
        let moved: Vec<(String, String)> = pairs
            .into_values()
            .filter_map(|(lost, found)| match (&lost[..], &found[..]) {
                ([from], [to]) if !self.songs.contains_key(*to) => {
                    Some(((*from).to_owned(), (*to).to_owned()))
                }
                _ => None,
            })
            .collect();
        for (path, size) in sizes {
            if let Some(stat) = self.songs.get_mut(path) {
                stat.size = size;
                changed = true;
            }
        }
        for (from, to) in moved {
            if let Some(stat) = self.songs.remove(&from) {
                self.songs.insert(to, stat);
                self.generation = self.generation.wrapping_add(1);
                changed = true;
            }
        }
        changed
    }
    /// The plays; at least one for a song whose record made room for others.
    pub fn plays_known(&self, track: &Track) -> u32 {
        match self.stat(track) {
            Some(stat) if stat.plays > 0 => stat.plays,
            _ => self.has_faded(track).into(),
        }
    }
    fn has_faded(&self, track: &Track) -> bool {
        !self.faded.is_empty() && self.faded.contains(&short(&track.path.to_string_lossy()))
    }
    pub fn skips(&self, track: &Track) -> u64 {
        self.stat(track).map_or(0, |s| s.skips.max(0) as u64)
    }
    /// The place of a song's last play among all; 0 when unknown or never.
    pub fn last_seq(&self, track: &Track) -> u64 {
        self.stat(track).map_or(0, |s| s.last)
    }
    /// When a song was last played and last skipped, in Unix seconds, where the clock was set.
    pub fn played_at(&self, track: &Track) -> Option<i64> {
        self.stat(track).map(|s| s.at).filter(|&at| at > 0)
    }
    pub fn skipped_at(&self, track: &Track) -> Option<i64> {
        self.stat(track).map(|s| s.skipped_at).filter(|&at| at > 0)
    }
    /// (outside, inside): plays before `outside` were before the time `from`, plays after
    /// `inside` were since then. Known times up to `latest` count.
    pub(crate) fn bounds(&self, from: i64, latest: i64) -> (u64, u64) {
        let known = self.songs.values().filter(|s| s.at > 0 && s.at <= latest);
        known.fold((0, u64::MAX), |(outside, inside), s| {
            if s.at < from {
                (outside.max(s.last), inside)
            } else {
                (outside, inside.min(s.last))
            }
        })
    }
    /// How often `track` was played.
    pub fn plays(&self, track: &Track) -> u32 {
        self.stat(track).map_or(0, |s| s.plays)
    }
    fn stat(&self, track: &Track) -> Option<Stat> {
        self.songs.get(track.path.to_str()?).copied()
    }
    /// The songs in `tracks` (indices) played most recently, newest first.
    pub fn recently_played(&self, tracks: &[Track]) -> Vec<usize> {
        self.ranked(tracks, |s| (s.last, 0))
    }
    /// The songs played most often; the more recent first among equals.
    pub fn most_played(&self, tracks: &[Track]) -> Vec<usize> {
        self.ranked(tracks, |s| (u64::from(s.plays), s.last))
    }
    fn ranked(&self, tracks: &[Track], rank: impl Fn(Stat) -> (u64, u64)) -> Vec<usize> {
        if self.songs.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(usize, (u64, u64))> = tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| counts(t))
            .filter_map(|(i, t)| Some((i, self.stat(t).filter(|s| s.plays > 0)?)))
            .map(|(i, stat)| (i, rank(stat)))
            .collect();
        found.sort_by_key(|a| Reverse(a.1));
        found.into_iter().take(LIST_LEN).map(|(i, _)| i).collect()
    }
}

/// The songs that arrived last: by the scan that first met them, then the newest file first.
pub fn recently_added(tracks: &[Track]) -> Vec<usize> {
    let mut found: Vec<usize> = (0..tracks.len())
        .filter(|&i| tracks[i].is_music())
        .collect();
    let newest = |&i: &usize| Reverse((tracks[i].added, tracks[i].mtime, i));
    if found.len() > LIST_LEN {
        found.select_nth_unstable_by_key(LIST_LEN, newest);
        found.truncate(LIST_LEN);
    }
    found.sort_unstable_by_key(newest);
    found
}

#[cfg(test)]
#[path = "play_stats_tests.rs"]
mod tests;
