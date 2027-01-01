//! One album, one album artist (#45, #46): songs of an album where some lack
//! the Album Artist tag, or spell it with other capitals or spaces, are
//! listed as one album; an album whose songs name different album artists, or
//! none while different artists sing, is one "Various Artists" album; two
//! albums of the same title without the tag stay apart when their artists
//! differ; a song without an album title files under its own artist (a
//! Reddit user's 720 albums, 2026-11-13). Applied to the songs when the
//! library loads; the library file keeps every song's own tags.
use crate::{books, Track};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// The album artist of a compilation (the name players and taggers use).
pub const VARIOUS_ARTISTS: &str = "Various Artists";
fn is_various(name: &str) -> bool {
    ["various artists", "various", "va", "v.a."].contains(&fold(name).as_str())
}

/// Within one folder of one storage (its `CD 1`, `CD 2` folders included), the songs of one album title share one
/// album artist (`album_artist`). A song whose album artist changed keeps its
/// own in `own_album_artist` (Last.fm sends that one).
pub fn unify_album_artists(tracks: &mut [Track]) {
    let mut albums: HashMap<(&str, Option<&Path>, &str), Vec<usize>> = HashMap::new();
    let mut untitled = vec![];
    for (i, t) in tracks.iter().enumerate() {
        if t.is_radio() {
            continue;
        }
        if t.album.trim().is_empty() {
            untitled.push(i);
            continue;
        }
        let folder = t.path.parent().map(crate::queue::album_folder);
        albums
            .entry((t.source_id.as_str(), folder, t.album.as_str()))
            .or_default()
            .push(i);
    }
    let mut compilations = vec![];
    let mut changes: Vec<(Vec<usize>, String)> = vec![];
    for songs in albums.into_values() {
        let name = album_artist(tracks, &songs);
        let flagged = songs.iter().any(|&i| tracks[i].compilation);
        if flagged || name.as_deref().is_some_and(is_various) {
            compilations.extend_from_slice(&songs);
        }
        changes.extend(name.map(|name| (songs, name)));
    }
    // Without an album title: no album to keep together, but not one mix of everyone's songs
    // either: each under its own artist.
    for i in untitled {
        if tracks[i].album_artist.trim().is_empty() {
            if let Some(artist) = first_artist(&tracks[i]) {
                changes.push((vec![i], artist));
            }
        }
    }
    for i in compilations {
        tracks[i].compilation = true;
    }
    for (songs, name) in changes {
        for i in songs {
            let t = &mut tracks[i];
            if t.album_artist != name {
                let own = std::mem::replace(&mut t.album_artist, name.clone());
                t.own_album_artist.get_or_insert(own);
            }
        }
    }
}

/// Which songs share their folder with another album's (`Track::shared_folder`). A picture in such a
/// folder can't be the cover of them all: one `folder.jpg` showed for every song (Y2Reborn #323).
/// Songs without an album title say nothing about how many albums there are; a whole book in one
/// file without one (`.m4b`) is a book of its own.
pub fn mark_shared_folders(tracks: &mut [Track]) {
    let mut folders: HashMap<(&str, Option<&Path>), Option<String>> = HashMap::new();
    for t in tracks.iter().filter(|t| !t.is_radio()) {
        let mut album = fold(&t.album);
        if album.is_empty() && books::is_m4b(&t.path) {
            album.clone_from(&t.filename);
        }
        if album.is_empty() {
            continue;
        }
        // The one album seen so far; None once there is a second.
        folders
            .entry((t.source_id.as_str(), t.path.parent()))
            .and_modify(|seen| {
                if seen.as_ref() != Some(&album) {
                    *seen = None;
                }
            })
            .or_insert(Some(album));
    }
    let shared: Vec<bool> = tracks
        .iter()
        .map(|t| folders.get(&(t.source_id.as_str(), t.path.parent())) == Some(&None))
        .collect();
    for (t, shared) in tracks.iter_mut().zip(shared) {
        t.shared_folder = shared;
    }
}

/// A song whose picture, or whose folder's, may stand for its whole album.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverSong {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
    /// It carries a picture itself.
    pub artwork: bool,
}

/// How many songs of an album are looked at for a picture, at most.
const COVER_SONGS: usize = 4;

/// Where an album whose songs do not all carry a picture finds one (Y2Reborn #414: some songs of an
/// album had it, others showed the note): the first song with a picture, then one song of each of
/// its other folders, whose `cover.jpg` counts for the whole album. The same for a book's parts.
/// Podcast episodes and films are things of their own and never borrow another's picture.
pub fn mark_covers(tracks: &mut [Track]) {
    #[derive(Hash, PartialEq, Eq)]
    enum Whole<'a> {
        Album(&'a str, &'a str, &'a str),
        Book(String),
    }
    let mut wholes: HashMap<Whole, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        if t.is_radio() || t.podcast || t.is_video() {
            continue;
        }
        let whole = if t.book {
            Whole::Book(books::book_key(t))
        } else if t.album.is_empty() {
            continue;
        } else {
            let artist = match t.album_artist.as_str() {
                "" => &t.artist,
                named => named,
            };
            Whole::Album(&t.source_id, &t.album, artist)
        };
        wholes.entry(whole).or_default().push(i);
    }
    let found: Vec<(Vec<usize>, Arc<[CoverSong]>)> = wholes
        .into_values()
        .filter_map(|songs| Some((cover_songs(tracks, &songs)?, songs)))
        .map(|(covers, songs)| (songs, covers))
        .collect();
    for (songs, covers) in found {
        for i in songs {
            tracks[i].album_covers = Some(covers.clone());
        }
    }
}

/// The songs to take an album's picture from; none when every song has its own, or there is
/// nothing but the one folder the song itself is in.
fn cover_songs(tracks: &[Track], songs: &[usize]) -> Option<Arc<[CoverSong]>> {
    if songs.iter().all(|&i| tracks[i].artwork) {
        return None;
    }
    let pictured = songs.iter().copied().find(|&i| tracks[i].artwork);
    let mut folders = HashSet::new();
    let first_of_folders = songs
        .iter()
        .copied()
        .filter(|&i| folders.insert(tracks[i].path.parent()))
        .collect::<Vec<_>>();
    if pictured.is_none() && first_of_folders.len() < 2 {
        return None;
    }
    let others = first_of_folders
        .into_iter()
        .filter(|i| Some(*i) != pictured);
    let covers = pictured.into_iter().chain(others).take(COVER_SONGS);
    Some(
        covers
            .map(|i| &tracks[i])
            .map(|t| CoverSong {
                path: t.path.clone(),
                size: t.size,
                mtime: t.mtime,
                artwork: t.artwork,
            })
            .collect(),
    )
}

/// The song's first artist, if it names one.
fn first_artist(t: &Track) -> Option<String> {
    t.artists()
        .first()
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
}

/// The one album artist of these songs: the one they name, in its most common
/// spelling (the first seen on a tie); Various Artists when they name more
/// than one; when they name none, the one artist who sings them all, else
/// Various Artists. None when nothing is known.
fn album_artist(tracks: &[Track], songs: &[usize]) -> Option<String> {
    let mut folded: Option<String> = None;
    let mut spellings: Vec<(&str, usize)> = Vec::new();
    for &i in songs {
        let name = tracks[i].album_artist.trim();
        if name.is_empty() {
            continue;
        }
        let key = fold(name);
        match &folded {
            Some(seen) if *seen != key => return Some(VARIOUS_ARTISTS.into()),
            Some(_) => {}
            None => folded = Some(key),
        }
        match spellings.iter_mut().find(|(s, _)| *s == name) {
            Some((_, n)) => *n += 1,
            None => spellings.push((name, 1)),
        }
    }
    if spellings.is_empty() {
        let artists: Vec<String> = songs
            .iter()
            .filter_map(|&i| first_artist(&tracks[i]))
            .collect();
        let first = artists.first()?;
        return Some(if artists.iter().all(|a| fold(a) == fold(first)) {
            first.clone()
        } else {
            VARIOUS_ARTISTS.into()
        });
    }
    let mut best: Option<(&str, usize)> = None;
    for (name, n) in spellings {
        if best.is_none_or(|(_, most)| n > most) {
            best = Some((name, n));
        }
    }
    best.map(|(name, _)| name.to_owned())
}

/// Capitals and runs of spaces aside.
fn fold(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(folder: &str, title: &str, artist: &str, album: &str, album_artist: &str) -> Track {
        Track {
            source_id: "sd".into(),
            path: format!("/sd/{folder}/{title}.flac").into(),
            filename: format!("{title}.flac"),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            album_artist: album_artist.into(),
            online: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_folder_of_several_albums_is_shared_and_an_albums_own_is_not() {
        let mut tracks = [
            song("Mix", "a", "A", "One", ""),
            song("Mix", "b", "B", "Two", ""),
            song("Mix", "c", "C", "", ""),
            song("Album", "d", "A", "One", ""),
            song("Album", "e", "A", " one ", ""),
            song("Album", "f", "A", "", ""),
        ];
        mark_shared_folders(&mut tracks);
        let shared = tracks.each_ref().map(|t| t.shared_folder);
        assert_eq!(shared, [true, true, true, false, false, false]);
        // The other album is gone after the next scan.
        let mut left = [tracks[0].clone()];
        mark_shared_folders(&mut left);
        assert!(!left[0].shared_folder);
    }

    #[test]
    fn an_album_with_one_tagged_song_becomes_one_album() {
        // Y2Reborn #45: only "Too Long" carries Album Artist on Discovery.
        let titles = ["One More Time", "Aerodynamic", "Digital Love", "Too Long"];
        let mut tracks: Vec<Track> = titles
            .iter()
            .map(|t| {
                let tag = if *t == "Too Long" { "Daft Punk" } else { "" };
                song("Daft Punk/Discovery", t, "Daft Punk", "Discovery", tag)
            })
            .collect();
        unify_album_artists(&mut tracks);
        assert!(tracks.iter().all(|t| t.album_artist == "Daft Punk"));
        // Each song keeps its own tag for Last.fm.
        assert_eq!(tracks[0].own_album_artist.as_deref(), Some(""));
        assert_eq!(tracks[0].tagged_album_artist(), "");
        assert_eq!(tracks[3].own_album_artist, None);
        assert_eq!(tracks[3].tagged_album_artist(), "Daft Punk");
        // Once more (the next library publish) changes nothing.
        unify_album_artists(&mut tracks);
        assert_eq!(tracks[0].own_album_artist.as_deref(), Some(""));
    }

    #[test]
    fn a_whole_album_is_a_compilation_by_one_mark_or_by_various_artists() {
        let mut tracks = vec![
            song("Hits", "1", "A", "Hits", "A"),
            song("Hits", "2", "A", "Hits", "A"),
            song("Mix", "3", "A", "Mix", ""),
            song("Mix", "4", "B", "Mix", ""),
            song("Old", "5", "C", "Old", "VA"),
            song("Own", "6", "C", "Own", "C"),
            song("Loose", "7", "C", "", "Various Artists"),
        ];
        tracks[1].compilation = true;
        unify_album_artists(&mut tracks);
        let marked: Vec<bool> = tracks.iter().map(|t| t.compilation).collect();
        assert_eq!(marked, [true, true, true, true, true, false, false]);
    }

    #[test]
    fn a_compilation_without_album_artist_is_one_various_artists_album() {
        let mut tracks = vec![
            song("Now 50", "A", "Artist One", "Now 50", ""),
            song("Now 50", "B", "Artist Two", "Now 50", ""),
            song("Now 50", "C", "Artist Three", "Now 50", ""),
        ];
        unify_album_artists(&mut tracks);
        assert!(tracks.iter().all(|t| t.album_artist == VARIOUS_ARTISTS));
        assert_eq!(
            tracks[0].tagged_album_artist(),
            "",
            "Last.fm gets the song's own tag"
        );
    }

    #[test]
    fn songs_naming_different_album_artists_become_one_album() {
        // Downloaded songs often carry each song's artist as Album Artist.
        let mut tracks = vec![
            song("Mix", "A", "Artist One", "Summer Mix", "Artist One"),
            song("Mix", "B", "Artist Two", "Summer Mix", "Artist Two"),
            song("Mix", "C", "Artist Two", "Summer Mix", ""),
        ];
        unify_album_artists(&mut tracks);
        assert!(tracks.iter().all(|t| t.album_artist == VARIOUS_ARTISTS));
    }

    #[test]
    fn same_titled_albums_without_the_tag_stay_apart_and_untitled_songs_file_by_artist() {
        let mut tracks = vec![
            song("Queen/Hits", "A", "Queen", "Greatest Hits", ""),
            song("Queen/Hits", "B", "Queen", "Greatest Hits", ""),
            song("ABBA/Hits", "C", "ABBA", "Greatest Hits", ""),
            song("Loose", "D", "Artist One", "", ""),
            song("Loose", "E", "Artist Two feat. X", "", ""),
        ];
        unify_album_artists(&mut tracks);
        let artists: Vec<&str> = tracks.iter().map(|t| t.album_artist.as_str()).collect();
        assert_eq!(artists[..3], ["Queen", "Queen", "ABBA"]);
        assert_eq!(artists[3], "Artist One");
        assert_eq!(artists[4], tracks[4].artists()[0]);
        // Once more (the next library publish) changes nothing.
        let key = |t: &[Track]| -> Vec<(String, Option<String>)> {
            t.iter()
                .map(|t| (t.album_artist.clone(), t.own_album_artist.clone()))
                .collect()
        };
        let before = key(&tracks);
        unify_album_artists(&mut tracks);
        assert_eq!(key(&tracks), before);
    }

    #[test]
    fn capitals_and_spaces_join_the_most_common_spelling() {
        let mut tracks = vec![
            song("AC", "1", "AC/DC", "Back in Black", "AC/DC"),
            song("AC", "2", "AC/DC", "Back in Black", "ac/dc "),
            song("AC", "3", "AC/DC", "Back in Black", "AC/DC"),
            song("AC", "4", "AC/DC", "Back in Black", ""),
        ];
        unify_album_artists(&mut tracks);
        assert!(tracks.iter().all(|t| t.album_artist == "AC/DC"));
        assert_eq!(tracks[1].tagged_album_artist(), "ac/dc ");
    }

    #[test]
    fn two_album_artists_join_and_other_folders_and_loose_songs_stay_apart() {
        let mut tracks = vec![
            // Two different album artists on one record: one Various Artists album (it was two
            // albums before 9.3.30, and so a library of downloaded songs had hundreds).
            song("Split", "1", "X", "Split EP", "X"),
            song("Split", "2", "Y", "Split EP", "Y"),
            song("Split", "3", "Z", "Split EP", ""),
            // The same title in another folder is another album.
            song("Greatest/A", "1", "A", "Greatest Hits", "A"),
            song("Greatest/B", "1", "B", "Greatest Hits", ""),
            song("Greatest/B", "2", "B", "Greatest Hits", ""),
            // Songs without an album title: each under its own artist.
            song("Loose", "1", "L", "", "L"),
            song("Loose", "2", "M", "", ""),
        ];
        unify_album_artists(&mut tracks);
        let after: Vec<&str> = tracks.iter().map(|t| t.album_artist.as_str()).collect();
        let various = VARIOUS_ARTISTS;
        assert_eq!(after, [various, various, various, "A", "B", "B", "L", "M"]);
        assert_eq!(
            tracks[3].own_album_artist, None,
            "a tag that was right stays"
        );
        assert_eq!(tracks[4].own_album_artist.as_deref(), Some(""));
    }

    #[test]
    fn the_discs_of_a_compilation_stay_one_album() {
        let mut tracks = vec![
            song("Hits/CD1", "a", "X", "Hits", ""),
            song("Hits/CD1", "b", "X", "Hits", ""),
            song("Hits/CD2", "c", "X", "Hits", ""),
            song("Hits/CD2", "d", "Y", "Hits", ""),
        ];
        unify_album_artists(&mut tracks);
        assert!(
            tracks.iter().all(|t| t.album_artist == VARIOUS_ARTISTS),
            "{:?}",
            tracks.iter().map(|t| &t.album_artist).collect::<Vec<_>>()
        );
    }

    /// The files a song may take its picture from.
    fn covers(t: &Track) -> Vec<&str> {
        let songs = t.album_covers.as_deref().unwrap_or_default();
        songs.iter().map(|s| s.path.to_str().unwrap()).collect()
    }
    fn file(path: &str, album: &str, artwork: bool) -> Track {
        Track {
            source_id: "sd".into(),
            path: path.into(),
            filename: path.rsplit('/').next().unwrap().into(),
            album: album.into(),
            artist: "U2".into(),
            artwork,
            ..Default::default()
        }
    }

    #[test]
    fn songs_without_a_picture_borrow_their_albums() {
        // Y2Reborn #414: the first song had no picture, the third had.
        let mut tracks = [
            file("/m/A/CD1/1.mp3", "A", false),
            file("/m/A/CD1/2.mp3", "A", false),
            file("/m/A/CD2/1.mp3", "A", true),
            file("/m/B/1.mp3", "B", true),
            file("/m/C/1.mp3", "C", false),
            file("/m/x.mp3", "", false),
        ];
        mark_covers(&mut tracks);
        assert_eq!(covers(&tracks[0]), ["/m/A/CD2/1.mp3", "/m/A/CD1/1.mp3"]);
        assert_eq!(tracks[0].album_covers, tracks[2].album_covers);
        assert!(covers(&tracks[3]).is_empty(), "every song has its own");
        assert!(covers(&tracks[4]).is_empty(), "nowhere else to look");
        assert!(covers(&tracks[5]).is_empty(), "no album");
    }

    #[test]
    fn a_books_parts_share_a_picture_episodes_and_films_do_not() {
        let mut tracks = [
            file("/m/Audiobooks/Dune/1.mp3", "", true),
            file("/m/Audiobooks/Dune/2.mp3", "", false),
            file("/m/Podcasts/Show/1.mp3", "Show", true),
            file("/m/Podcasts/Show/2.mp3", "Show", false),
            file("/m/Series/1.mkv", "Series", true),
            file("/m/Series/2.mkv", "Series", false),
        ];
        tracks[4].codec = "h264/aac".into();
        tracks[5].codec = "hevc/aac".into();
        tracks.iter_mut().for_each(books::mark);
        mark_covers(&mut tracks);
        assert_eq!(covers(&tracks[1]), ["/m/Audiobooks/Dune/1.mp3"]);
        assert!(tracks[2..].iter().all(|t| t.album_covers.is_none()));
    }

    #[test]
    fn books_of_one_file_share_their_folder() {
        let mut tracks = [
            file("/m/Audiobooks/Dune.m4b", "", true),
            file("/m/Audiobooks/Emma.m4b", "", true),
            file("/m/Books/Emma/Emma.m4b", "", true),
        ];
        mark_shared_folders(&mut tracks);
        assert_eq!(
            tracks.map(|t| t.shared_folder),
            [true, true, false],
            "another book's cover.jpg is not theirs"
        );
    }
}
