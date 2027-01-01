//! Which library song each playlist entry names, without touching the disk.
//!
//! A path relative to the playlist's folder (what Reborn writes) or a path on
//! the player is looked up directly. A path from a computer
//! (`C:\Users\…\Music\Artist\Album\Song.flac`, `/Users/…`, `file:///…`) is
//! matched by its ending: the song whose path shares the most trailing folders
//! with it (case-insensitive, as exFAT and Windows are). Y2Player asked the
//! file system for every entry; here each entry is one or two hash lookups.

use reborn_core::{playlist::Playlist, Track};
use std::collections::{hash_map::Entry, HashMap};
use std::path::{Component, Path, PathBuf};

/// A playlist's file stamp and, per entry, its library track.
type Resolved = ((u64, i64), Vec<Option<usize>>);

#[derive(Default)]
pub struct Index {
    stamp: Option<crate::LibraryStamp>,
    /// How many songs are read, of the library gone through twice (`read`).
    done: usize,
    by_path: HashMap<String, u32>,
    /// Lower-case file name → tracks with that name, in `tail_key` order once asked for.
    by_name: HashMap<String, (bool, Vec<u32>)>,
    /// Resolved playlists: (path, file stamp) → entry → track.
    resolved: HashMap<PathBuf, Resolved>,
    /// The playlist `find_some` is at, and what it found so far.
    finding: Option<(PathBuf, Resolved)>,
}

/// `a/b/../c` → `a/c`, without asking the file system.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // Bytes, not `&text[..]`: a `%` before `’` is no character boundary.
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A name to compare: lower case, accents composed (a Mac writes them apart).
fn key_of(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    name.to_lowercase().nfc().collect()
}

/// A path's folders from its end up: paths with the same ending stand together.
fn tail_key(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').rev().collect();
    parts.join("\0")
}

/// Whether an entry's `#EXTINF` text (artist and title, or the title alone) can mean `t`.
fn named_by(info: &str, t: &Track) -> bool {
    let text = key_of(info.split_once(',').map_or("", |(_, text)| text));
    let holds = |part: &str| text.contains(key_of(part).trim());
    text.trim().is_empty()
        || holds(crate::track_title(t)) && (!text.contains(" - ") || holds(&t.artist))
}
/// `01.mp3` or `Track 01.mp3`: a name many albums share.
fn common_name(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let word: String = stem.chars().filter(|c| c.is_alphabetic()).collect();
    ["", "track", "audiotrack", "titel", "piste", "pista"].contains(&word.as_str())
}

impl Index {
    fn ensure(&mut self, tracks: &[Track]) {
        self.read(tracks, usize::MAX);
    }
    /// Reads up to `more` songs; whether all are read.
    pub(crate) fn read(&mut self, tracks: &[Track], more: usize) -> bool {
        let stamp = crate::library_stamp(tracks);
        if self.stamp != Some(stamp) {
            *self = Self {
                stamp: Some(stamp),
                // Growing would move every entry at once.
                by_path: HashMap::with_capacity(tracks.len()),
                by_name: HashMap::with_capacity(tracks.len()),
                ..Default::default()
            };
        }
        let from = self.done;
        self.done = from.saturating_add(more).min(tracks.len() * 2);
        // Songs on the player first: when the library holds a path twice
        // (a card recorded under an earlier source id as well), the copy that
        // can play is the one an entry finds, and the stale copy is no second
        // candidate for a name.
        for at in from..self.done {
            let (i, online) = (at % tracks.len(), at < tracks.len());
            let t = &tracks[i];
            if t.is_radio() || t.online != online {
                continue;
            }
            let Entry::Vacant(slot) = self.by_path.entry(key_of(&t.path.to_string_lossy())) else {
                continue;
            };
            slot.insert(i as u32);
            if let Some(name) = t.path.file_name() {
                self.by_name
                    .entry(key_of(&name.to_string_lossy()))
                    .or_default()
                    .1
                    .push(i as u32);
            }
        }
        self.done == tracks.len() * 2
    }
    /// Finds up to `more` further entries of `playlist`; whether all are found.
    pub(crate) fn find_some(&mut self, tracks: &[Track], playlist: &Playlist, more: usize) -> bool {
        self.ensure(tracks);
        let known = self.resolved.get(&playlist.path);
        if known.is_some_and(|(stamp, list)| {
            *stamp == playlist.stamp && list.len() == playlist.entries.len()
        }) {
            return true;
        }
        let (path, (stamp, mut list)) = self.finding.take().unwrap_or_default();
        if path != playlist.path || stamp != playlist.stamp || list.len() > playlist.entries.len() {
            list.clear();
        }
        let dir = playlist.path.parent().unwrap_or(Path::new("/"));
        for e in playlist.entries.iter().skip(list.len()).take(more) {
            list.push(self.lookup(tracks, dir, &e.location, e.info.as_deref()));
        }
        let all = list.len() == playlist.entries.len();
        if all {
            self.resolved
                .insert(playlist.path.clone(), (playlist.stamp, list));
        } else {
            self.finding = Some((playlist.path.clone(), (playlist.stamp, list)));
        }
        all
    }

    /// The library track an entry names, if it is in the library.
    pub fn resolve(&mut self, tracks: &[Track], dir: &Path, location: &str) -> Option<usize> {
        self.ensure(tracks);
        self.lookup(tracks, dir, location, None)
    }

    fn lookup(
        &mut self,
        tracks: &[Track],
        dir: &Path,
        location: &str,
        info: Option<&str>,
    ) -> Option<usize> {
        let mut text = location.trim().to_owned();
        if text.len() > 7
            && text
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
        {
            text = percent_decode(&text[7..]);
            text = text.strip_prefix("localhost").unwrap_or(&text).to_owned();
        } else if text.contains("://") {
            return None; // a web address, not a song on the player
        }
        let text = text.replace('\\', "/");
        let windows = text.len() > 2 && text.as_bytes()[1] == b':'
            || text.len() > 3 && text.starts_with('/') && text.as_bytes()[2] == b':';
        if !windows {
            let candidate = if text.starts_with('/') {
                PathBuf::from(&text)
            } else {
                lexical(&dir.join(&text))
            };
            let key = key_of(&candidate.to_string_lossy());
            if let Some(&i) = self.by_path.get(&key) {
                return Some(i as usize);
            }
        }
        // By the path's ending: the most trailing folders in common wins; a
        // name alone only when it is unique.
        let parts: Vec<String> = text
            .split('/')
            .filter(|p| !p.is_empty() && !p.ends_with(':'))
            .map(key_of)
            .collect();
        let name = parts.last()?;
        let (sorted, candidates) = self.by_name.get_mut(name)?;
        // A name many albums share may have thousands of songs: search them by their ending.
        let key = |i: &u32| tail_key(&key_of(&tracks[*i as usize].path.to_string_lossy()));
        if !std::mem::replace(sorted, true) {
            candidates.sort_by_cached_key(key);
        }
        let wanted = tail_key(&parts.join("/"));
        let near = candidates.partition_point(|i| key(i) < wanted);
        let most = candidates[near.saturating_sub(1)..candidates.len().min(near + 1)]
            .iter()
            .map(|i| {
                let ending = key(i);
                let same = ending.split('\0').zip(wanted.split('\0'));
                same.take_while(|(a, b)| a == b).count()
            })
            .max()?;
        let ending: Vec<&str> = wanted.split('\0').take(most).collect();
        let head = |i: &u32| key(i).split('\0').take(most).collect::<Vec<_>>().join("\0");
        let ending = ending.join("\0");
        let from = candidates[..near].partition_point(|i| head(i) < ending);
        let to = near + candidates[near..].partition_point(|i| head(i) == ending);
        let mut best: Vec<usize> = candidates[from..to].iter().map(|&i| i as usize).collect();
        // Songs on the player first, then the library's order.
        best.sort_unstable_by_key(|&i| (!tracks[i].online, i));
        let at = *best.first()?;
        let first = &tracks[at];
        // A `CD1` folder in common says as little as none.
        let folders = parts.iter().rev().take(most).skip(1);
        if folders
            .into_iter()
            .any(|f| !reborn_core::books::subdivision(f))
        {
            let same = |&i: &usize| {
                let t = &tracks[i];
                (&t.title, &t.artist, t.duration_ms)
                    == (&first.title, &first.artist, first.duration_ms)
            };
            if best.iter().all(same) {
                return Some(at);
            }
            let fits = |&i: &usize| info.is_some_and(|info| named_by(info, &tracks[i]));
            return best.into_iter().find(fits);
        }
        let fits = match info {
            Some(info) => named_by(info, first),
            None => parts.len() == 1 || !common_name(name),
        };
        (candidates.len() == 1 && fits).then_some(at)
    }

    /// Every entry of a playlist resolved, cached until the file or the
    /// library changes.
    pub fn resolve_all(&mut self, tracks: &[Track], playlist: &Playlist) -> &[Option<usize>] {
        self.find_some(tracks, playlist, usize::MAX);
        &self.resolved[&playlist.path].1
    }

    pub fn forget(&mut self, path: &Path) {
        self.resolved.remove(path);
    }
}

/// How a playlist file names a song: relative to the playlist's folder when
/// both are on the same storage (portable to a computer), else the full path.
pub fn location_for(track: &Path, playlist: &Path, roots: &[PathBuf]) -> String {
    let root_of = |p: &Path| roots.iter().find(|r| p.starts_with(r)).cloned();
    let dir = playlist.parent().unwrap_or(Path::new("/"));
    match (root_of(track), root_of(dir)) {
        (Some(a), Some(b)) if a == b => {
            let from: Vec<_> = dir.components().collect();
            let to: Vec<_> = track.components().collect();
            let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
            let mut parts: Vec<String> = vec!["..".into(); from.len() - common];
            parts.extend(
                to[common..]
                    .iter()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned()),
            );
            let path = parts.join("/");
            // Read back, a line that starts with # is a comment and one with a space is trimmed.
            if path.starts_with(['#', ' ']) {
                return format!("./{path}");
            }
            path
        }
        _ => track.to_string_lossy().into_owned(),
    }
}

/// The `#EXTINF` line Reborn writes for a song: seconds, "Artist - Title".
pub fn info_for(track: &Track) -> String {
    let title = crate::track_title(track);
    let line = if track.artist.is_empty() {
        format!("#EXTINF:{},{title}", track.duration_ms / 1000)
    } else {
        format!(
            "#EXTINF:{},{} - {title}",
            track.duration_ms / 1000,
            track.artist
        )
    };
    // A line break in a tag would begin another entry.
    line.replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str) -> Track {
        Track {
            path: path.into(),
            online: true,
            ..Default::default()
        }
    }

    fn library() -> Vec<Track> {
        vec![
            track("/media/internal/music/Hozier/Hozier/Take Me to Church.mp3"),
            track("/media/internal/music/Hozier/Wasteland/Like Real People Do.mp3"),
            track("/media/sd/Music/Bauhaus/Mask/The Passion of Lovers.flac"),
            track("/media/sd/Music/Other/Intro.mp3"),
            track("/media/sd/Music/Else/Intro.mp3"),
        ]
    }

    #[test]
    fn every_path_style_finds_its_song() {
        let tracks = library();
        let mut index = Index::default();
        let dir = Path::new("/media/internal/music/Playlists");
        let r = |index: &mut Index, loc: &str| index.resolve(&tracks, dir, loc);
        // Relative (what Reborn writes), case differences included.
        assert_eq!(
            r(&mut index, "../Hozier/Hozier/Take Me to Church.mp3"),
            Some(0)
        );
        assert_eq!(
            r(&mut index, "../hozier/HOZIER/take me to church.MP3"),
            Some(0)
        );
        // Absolute on the player.
        assert_eq!(
            r(
                &mut index,
                "/media/sd/Music/Bauhaus/Mask/The Passion of Lovers.flac"
            ),
            Some(2)
        );
        // A Windows export (backslashes, drive letter) and macOS / file URL.
        assert_eq!(
            r(
                &mut index,
                r"C:\Users\PC-R\Music\Hozier\Wasteland\Like Real People Do.mp3"
            ),
            Some(1)
        );
        assert_eq!(
            r(
                &mut index,
                "/Users/me/Music/Bauhaus/Mask/The Passion of Lovers.flac"
            ),
            Some(2)
        );
        assert_eq!(
            r(
                &mut index,
                "file:///C:/Users/me/Music/Bauhaus/Mask/The%20Passion%20of%20Lovers.flac"
            ),
            Some(2)
        );
        // Two "Intro.mp3": the folder decides; a bare ambiguous name finds nothing.
        assert_eq!(r(&mut index, r"D:\Music\Else\Intro.mp3"), Some(4));
        assert_eq!(r(&mut index, "Intro.mp3"), None);
        // Not in the library, and web addresses.
        assert_eq!(r(&mut index, r"C:\Music\Missing\Song.mp3"), None);
        assert_eq!(r(&mut index, "http://radio.example/stream"), None);
    }

    #[test]
    fn a_path_in_the_library_twice_finds_the_copy_on_the_player() {
        // The same card under an earlier source id (offline) and its current
        // one: every path twice, the stale copy first.
        let mut tracks = Vec::new();
        for online in [false, true] {
            for mut t in library() {
                t.online = online;
                tracks.push(t);
            }
        }
        let mut index = Index::default();
        let dir = Path::new("/media/internal/music/Playlists");
        let mut r = |loc: &str| index.resolve(&tracks, dir, loc);
        assert_eq!(r("../Hozier/Hozier/Take Me to Church.mp3"), Some(5));
        assert_eq!(
            r(r"C:\Users\PC-R\Music\Hozier\Wasteland\Like Real People Do.mp3"),
            Some(6)
        );
        assert_eq!(r("The Passion of Lovers.flac"), Some(7));
        assert_eq!(r(r"D:\Music\Else\Intro.mp3"), Some(9));
        // Only the stale copy: still found, so the page can say it is not available.
        let stale = vec![Track {
            online: false,
            ..track("/media/sd/Music/Bauhaus/Mask/The Passion of Lovers.flac")
        }];
        let mut index = Index::default();
        assert_eq!(
            index.resolve(
                &stale,
                dir,
                "/media/sd/Music/Bauhaus/Mask/The Passion of Lovers.flac"
            ),
            Some(0)
        );
    }

    #[test]
    fn a_deleted_song_s_entry_does_not_become_another_artist_s_song() {
        // Queen's album was deleted; ABBA's has the same disc folder and file name.
        let tracks = vec![track("/media/internal/music/ABBA/Gold/CD1/Track 01.mp3")];
        let mut index = Index::default();
        let dir = Path::new("/media/internal/music/Playlists");
        let entry = "../Queen/Greatest Hits/CD1/Track 01.mp3";
        assert_eq!(index.resolve(&tracks, dir, entry), None);
    }

    #[test]
    fn an_entry_s_own_words_decide_between_songs_of_the_same_name() {
        let named = |path: &str, artist: &str, title: &str| Track {
            artist: artist.into(),
            title: title.into(),
            ..track(path)
        };
        let tracks = vec![
            named("/m/Abba/Greatest Hits/01.mp3", "ABBA", "SOS"),
            named(
                "/m/Queen/Greatest Hits/01.mp3",
                "Queen",
                "Bohemian Rhapsody",
            ),
            named("/m/Else/Intro.mp3", "Else", "Intro"),
        ];
        let mut index = {
            let mut index = Index::default();
            index.ensure(&tracks);
            index
        };
        let mut r = |loc: &str, info| index.lookup(&tracks, Path::new("/m/Playlists"), loc, info);
        let moved = r"C:\Old\Greatest Hits\01.mp3";
        assert_eq!(
            r(moved, Some("#EXTINF:1,Queen - Bohemian Rhapsody")),
            Some(1)
        );
        assert_eq!(r(moved, Some("#EXTINF:1,Blur - Beetlebum")), None);
        assert_eq!(r(moved, None), None, "two songs fit");
        // Only the file name fits: the words must too.
        assert_eq!(r("../Gone/Intro.mp3", Some("#EXTINF:1,Gone - Intro")), None);
        assert_eq!(
            r("../Moved/Intro.mp3", Some("#EXTINF:1,Else - Intro")),
            Some(2)
        );
        assert_eq!(r("../Moved/Intro.mp3", None), Some(2));
    }

    #[test]
    fn locations_are_relative_on_the_same_storage_and_full_across() {
        let roots = [
            PathBuf::from("/media/internal/music"),
            PathBuf::from("/media/sd"),
        ];
        let list = Path::new("/media/internal/music/Playlists/Mix.m3u8");
        assert_eq!(
            location_for(
                Path::new("/media/internal/music/Hozier/Hozier/A.mp3"),
                list,
                &roots
            ),
            "../Hozier/Hozier/A.mp3"
        );
        assert_eq!(
            location_for(Path::new("/media/sd/Music/B.flac"), list, &roots),
            "/media/sd/Music/B.flac"
        );
        // And what is written is found again.
        let tracks = vec![track("/media/internal/music/Hozier/Hozier/A.mp3")];
        let mut index = Index::default();
        let location = location_for(&tracks[0].path, list, &roots);
        assert_eq!(
            index.resolve(&tracks, list.parent().unwrap(), &location),
            Some(0)
        );
    }

    #[test]
    fn a_mac_playlist_with_decomposed_accents_finds_its_songs() {
        let tracks = vec![track("/media/sd/Music/Band/L'\u{e9}t\u{e9}.mp3")];
        let mut index = Index::default();
        let dir = Path::new("/media/sd/Playlists");
        for location in [
            "../Music/Band/L'\u{e9}t\u{e9}.mp3",
            "../Music/Band/L'e\u{301}te\u{301}.mp3",
        ] {
            let found = index.resolve(&tracks, dir, location);
            assert_eq!(found, Some(0), "{}", location.escape_unicode());
        }
    }

    #[test]
    fn non_ascii_entries_never_panic_and_still_resolve() {
        let tracks = vec![
            track("/media/sd/Music/Beyoncé - Halo.mp3"),
            track("/media/sd/Music/Café/Número 1º.flac"),
        ];
        let mut index = Index::default();
        let dir = Path::new("/media/sd/Music");
        let r = |index: &mut Index, loc: &str| index.resolve(&tracks, dir, loc);
        // `é` across byte 7, where `file://` would end.
        assert_eq!(r(&mut index, "Beyoncé - Halo.mp3"), Some(0));
        assert_eq!(
            r(
                &mut index,
                "file:///media/sd/Music/Caf%C3%A9/N%C3%BAmero%201%C2%BA.flac"
            ),
            Some(1)
        );
        // `%` before a multi-byte character or at the end stays as it is.
        for odd in [
            "%’x.mp3",
            "a%é.mp3",
            "file:///%’.mp3",
            "file:///%Aé.mp3",
            "x%",
            "%",
        ] {
            assert_eq!(r(&mut index, odd), None, "{odd}");
        }
        assert_eq!(percent_decode("%e2%80%99%zz%4"), "’%zz%4");
    }

    #[test]
    fn a_line_break_in_a_tag_stays_inside_its_playlist_line() {
        let track = Track {
            artist: "A\r\nB".into(),
            title: "One\nTwo".into(),
            ..Default::default()
        };
        assert_eq!(info_for(&track).lines().count(), 1);
        assert!(!info_for(&track).contains('\r'));
    }

    /// `n` songs of ripped albums, ten each, named alike, and a Windows computer's list of them.
    fn ripped(n: usize) -> (Vec<Track>, Playlist) {
        let name = |i: usize| {
            let (album, track) = (i / 10, i % 10 + 1);
            format!("Artist {}/Album {album}/Track {track:02}.mp3", album / 5)
        };
        let tracks = (0..n).map(|i| track(&format!("/media/sd/Music/{}", name(i))));
        let entry = |i| reborn_core::playlist::PlaylistEntry {
            location: format!("C:\\Me\\{}", name(i).replace('/', "\\")),
            info: None,
            extra: vec![],
        };
        let list = Playlist {
            path: "/media/sd/Playlists/All.m3u".into(),
            entries: (0..n).map(entry).collect(),
            ..Default::default()
        };
        (tracks.collect(), list)
    }

    #[test]
    fn a_windows_playlist_of_ripped_albums_opens_in_time_like_its_length() {
        let time = |n: usize| {
            let (tracks, list) = ripped(n);
            let once = || {
                let mut index = Index::default();
                index.ensure(&tracks);
                let work = || {
                    let found = index.resolve_all(&tracks, &list);
                    assert!(found.iter().enumerate().all(|(i, f)| *f == Some(i)));
                };
                crate::cpu_time::cpu_time(work).1
            };
            (0..3).map(|_| once()).fold(f64::MAX, f64::min)
        };
        let (small, large) = (time(400), time(1_600));
        assert!(
            large < small * 11.,
            "4 times the songs took {:.0} times as long",
            large / small
        );
    }

    #[test]
    fn an_entry_finds_the_song_with_the_longest_ending_in_common() {
        let mut tracks = vec![
            track("/media/sd/A/One/01.mp3"),
            track("/media/sd/B/One/01.mp3"),
            track("/media/sd/B/One/x/01.mp3"),
            track("/media/sd/C/Two/01.mp3"),
            track("/media/sd/One/01.mp3"),
        ];
        tracks[1].artist = "B".into();
        let mut index = Index::default();
        let mut find = |entry: &str| index.resolve(&tracks, Path::new("/none"), entry);
        assert_eq!(find("C:/m/B/One/01.mp3"), Some(1));
        assert_eq!(find("C:/m/A/One/01.mp3"), Some(0));
        assert_eq!(find("C:/m/two/01.MP3"), Some(3));
        assert_eq!(find("C:/m/Z/One/01.mp3"), None, "three albums named One");
        assert_eq!(find("C:/m/Z/Nine/01.mp3"), None);
    }
}
