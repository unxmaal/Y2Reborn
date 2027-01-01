//! The library as a car's browser sees it: folders and songs by number, in the player's own order.
//!
//! A number (uid) is counter, folder and row. The counter changes with whatever moves a row, so an
//! old number never means another song. A long list is made in slices (`step`) between the main
//! loop's other work; until it is there the answer is `Later`.

use crate::catalog::{self, Catalog, Row};
use crate::{display_or_unknown, play_options, smart_ui, track_title, Ui};
use reborn_core::{smart::Entry, AppModel, ArtistsList, Screen, Track};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::path::PathBuf;

/// Rows one answer holds.
pub const PAGE: usize = 64;
/// Bytes of a name; the rest of a longer one is left out.
pub const NAME: usize = 240;
/// Songs, names or entries one `step` goes through.
pub const SLICE: usize = 512;
/// Names sorted at once.
const RUN: usize = 4096;
/// Opened folders whose numbers are remembered.
pub const FOLDERS: usize = 256;
/// Lists of one album, artist or playlist that are kept.
pub const SINGLES: usize = 4;
/// The first number of a folder that is not one of the fixed ones.
const OPENED: u16 = 16;

/// What a folder holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Top,
    Playlists,
    Smart,
    Albums,
    Artists,
    Songs,
    Playlist(PathBuf),
    /// A list that fills itself, by its Songs filter, and what it was made from.
    Filled(String, Option<u64>),
    Artist(String),
    Album(String),
}
const FIXED: [Place; 6] = [
    Place::Top,
    Place::Playlists,
    Place::Smart,
    Place::Albums,
    Place::Artists,
    Place::Songs,
];
impl Place {
    fn single(&self) -> bool {
        !FIXED.contains(self)
    }
}

/// The rows of one folder, small enough to keep: a song or an album is a place in the library.
#[derive(Debug, PartialEq, Eq)]
enum List {
    Menu(Vec<(String, Place)>),
    Tracks(Vec<u32>),
    Albums(Vec<u32>),
    Artists(Vec<Box<str>>),
}
impl List {
    fn len(&self) -> usize {
        match self {
            Self::Menu(rows) => rows.len(),
            Self::Tracks(rows) | Self::Albums(rows) => rows.len(),
            Self::Artists(rows) => rows.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Playlist,
    Album,
    Artist,
    /// A song, by its place in the library.
    Song(usize),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub uid: u64,
    pub kind: Kind,
    pub name: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer<T> {
    Ready(T),
    /// The list is being made: call `step` until it is done and ask again.
    Later,
    /// The number is from before the library or the playlists changed.
    Changed,
    /// No such folder or row, or one opened too long ago.
    Gone,
}
impl<T> Answer<T> {
    fn and_then<U>(self, then: impl FnOnce(T) -> Answer<U>) -> Answer<U> {
        match self {
            Self::Ready(value) => then(value),
            Self::Later => Answer::Later,
            Self::Changed => Answer::Changed,
            Self::Gone => Answer::Gone,
        }
    }
    /// A row that is not there is gone.
    fn found(value: Option<T>) -> Self {
        value.map_or(Self::Gone, Self::Ready)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened {
    pub folder: u16,
    pub rows: u32,
}

/// Whatever moves a row when it changes.
#[derive(Clone, PartialEq)]
struct Stamp(
    crate::LibraryStamp,
    catalog::Sorting,
    (u64, bool, u64),
    Vec<String>,
    BTreeMap<String, reborn_core::PlaylistSort>,
);

/// A whole-library list under way. Names are sorted as one text, a zero byte between its parts.
struct Making {
    place: Place,
    next: usize,
    /// Albums with their first song and year, or artists and whether a song is their own.
    groups: BTreeMap<String, (u32, u16)>,
    sorted: Sorted,
    done: List,
}

/// Names put in order piece by piece: sorted runs, then the first of all runs again and again.
#[derive(Default)]
struct Sorted {
    run: Vec<(String, u32)>,
    runs: Vec<std::vec::IntoIter<(String, u32)>>,
    firsts: BinaryHeap<Reverse<(String, u32, usize)>>,
}
impl Sorted {
    fn push(&mut self, name: String, i: u32) {
        if self.run.len() == RUN {
            self.seal();
        }
        self.run.push((name, i));
    }
    fn seal(&mut self) {
        let mut run = std::mem::take(&mut self.run);
        run.sort_unstable();
        self.runs.push(run.into_iter());
    }
    fn pop(&mut self) -> Option<(String, u32)> {
        if !self.run.is_empty() {
            self.seal();
            for at in 0..self.runs.len() {
                self.first(at);
            }
        }
        let Reverse((name, i, at)) = self.firsts.pop()?;
        self.first(at);
        Some((name, i))
    }
    fn first(&mut self, at: usize) {
        if let Some((name, i)) = self.runs[at].next() {
            self.firsts.push(Reverse((name, i, at)));
        }
    }
}

pub struct CarLists {
    counter: u16,
    stamp: Option<Stamp>,
    /// Folders opened by number, with the one each lies in; the latest used last.
    opened: VecDeque<(u16, Place, u16)>,
    next: u16,
    /// The latest used last.
    kept: Vec<(Place, List)>,
    making: Option<Making>,
}

/// A name for the air: no control characters, at most `NAME` bytes, never half a character.
pub fn clean(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > NAME {
            break;
        }
        out.push(c);
    }
    display_or_unknown(out.trim()).into()
}

impl CarLists {
    /// `start`: any number, another one after each start of the player.
    pub fn new(start: u16) -> Self {
        Self {
            counter: start.max(1),
            stamp: None,
            opened: VecDeque::new(),
            next: OPENED,
            kept: vec![],
            making: None,
        }
    }

    /// The counter now; it moves on when the library, the playlists or an order changed.
    pub fn counter(&mut self, ui: &Ui, m: &AppModel) -> u16 {
        let stamp = Stamp(
            crate::library_stamp(&m.library.tracks),
            catalog::Sorting::of(m),
            (
                ui.playlists.generation(),
                ui.playlists.loaded,
                m.smart.generation(),
            ),
            m.settings.playlist_order.clone(),
            m.settings.playlist_sort.clone(),
        );
        if self.stamp.as_ref() != Some(&stamp) && self.stamp.replace(stamp).is_some() {
            self.turn();
        }
        self.counter
    }
    /// Every number given out so far is over.
    fn turn(&mut self) {
        self.counter = self.counter.checked_add(1).unwrap_or(1);
        self.opened.clear();
        self.next = OPENED;
        self.kept.clear();
        self.making = None;
    }

    fn place(&mut self, folder: u16) -> Option<Place> {
        if let Some(place) = FIXED.get(usize::from(folder)) {
            return Some(place.clone());
        }
        let at = self.opened.iter().position(|(n, ..)| *n == folder)?;
        let used = self.opened.remove(at)?;
        let place = used.1.clone();
        self.opened.push_back(used);
        Some(place)
    }

    /// The folder above, none above the first.
    pub fn parent(&mut self, ui: &Ui, m: &AppModel, folder: u16) -> Answer<Opened> {
        self.counter(ui, m);
        let above = match FIXED.get(usize::from(folder)) {
            Some(Place::Top) => return Answer::Gone,
            Some(Place::Smart) => 1,
            Some(_) => 0,
            None => match self.opened.iter().find(|(n, ..)| *n == folder) {
                Some((_, _, above)) => *above,
                None => return Answer::Gone,
            },
        };
        self.rows(ui, m, above)
    }
    /// How many rows a folder has.
    pub fn rows(&mut self, ui: &Ui, m: &AppModel, folder: u16) -> Answer<Opened> {
        self.with(ui, m, folder, |_, list| Opened {
            folder,
            rows: list.len() as u32,
        })
    }
    /// Opens the folder a row stands for.
    pub fn open(&mut self, ui: &Ui, m: &AppModel, uid: u64) -> Answer<Opened> {
        let tracks = &m.library.tracks;
        let place = self.row(ui, m, uid, |list, row| {
            Some(match list {
                List::Menu(rows) => rows[row].1.clone(),
                List::Albums(rows) => {
                    Place::Album(crate::album_filter(&tracks[rows[row] as usize]))
                }
                List::Artists(rows) => Place::Artist(rows[row].to_string()),
                List::Tracks(_) => return None,
            })
        });
        place.and_then(|place| match place {
            Some(place) => self.enter(ui, m, place, (uid >> 32) as u16),
            None => Answer::Gone,
        })
    }
    fn enter(&mut self, ui: &Ui, m: &AppModel, mut place: Place, above: u16) -> Answer<Opened> {
        if let Place::Filled(filter, made) = &mut place {
            *made = play_options::follows(m, filter);
        }
        let folder = match FIXED.iter().position(|p| *p == place) {
            Some(n) => n as u16,
            None => match self.opened.iter().find(|o| o.1 == place && o.2 == above) {
                Some((n, ..)) => *n,
                None if self.next == u16::MAX => {
                    self.turn();
                    return Answer::Changed;
                }
                None => {
                    self.place(above);
                    if self.opened.len() == FOLDERS {
                        self.opened.pop_front();
                    }
                    self.opened.push_back((self.next, place, above));
                    self.next += 1;
                    self.next - 1
                }
            },
        };
        self.rows(ui, m, folder)
    }
    /// Up to `PAGE` rows of a folder from `start` on.
    pub fn page(
        &mut self,
        ui: &Ui,
        m: &AppModel,
        folder: u16,
        start: u32,
        count: usize,
    ) -> Answer<Vec<Line>> {
        let counter = self.counter(ui, m);
        self.with(ui, m, folder, |tracks, list| {
            let from = list.len().min(start as usize);
            let to = list.len().min(from + count.min(PAGE));
            let uid = |row| u64::from(counter) << 48 | u64::from(folder) << 32 | row as u64;
            (from..to)
                .map(|row| line(tracks, list, row, uid(row)))
                .collect()
        })
    }
    /// One row by its number.
    pub fn line(&mut self, ui: &Ui, m: &AppModel, uid: u64) -> Answer<Line> {
        self.row(ui, m, uid, |list, row| {
            line(&m.library.tracks, list, row, uid)
        })
    }

    fn row<T>(
        &mut self,
        ui: &Ui,
        m: &AppModel,
        uid: u64,
        read: impl FnOnce(&List, usize) -> T,
    ) -> Answer<T> {
        if (uid >> 48) as u16 != self.counter(ui, m) {
            return Answer::Changed;
        }
        let row = uid as u32 as usize;
        self.with(ui, m, (uid >> 32) as u16, |_, list| {
            (row < list.len()).then(|| read(list, row))
        })
        .and_then(Answer::found)
    }
    fn with<T>(
        &mut self,
        ui: &Ui,
        m: &AppModel,
        folder: u16,
        read: impl FnOnce(&[Track], &List) -> T,
    ) -> Answer<T> {
        self.counter(ui, m);
        let Some(place) = self.place(folder) else {
            return Answer::Gone;
        };
        if let Some(at) = self.kept.iter().position(|(p, _)| *p == place) {
            let used = self.kept.remove(at);
            self.kept.push(used);
        } else {
            let Some(list) = self.make(ui, m, &place) else {
                return Answer::Later;
            };
            self.keep(place, list);
        }
        let (_, list) = &self.kept[self.kept.len() - 1];
        Answer::Ready(read(&m.library.tracks, list))
    }
    fn keep(&mut self, place: Place, list: List) {
        self.kept.push((place, list));
        if self.kept.iter().filter(|(p, _)| p.single()).count() > SINGLES {
            let at = self.kept.iter().position(|(p, _)| p.single());
            let (place, _) = self.kept.remove(at.unwrap_or(0));
            // Made again it may hold other songs under the same numbers.
            if matches!(place, Place::Filled(..)) {
                self.opened.retain(|(_, p, _)| *p != place);
            }
        }
    }

    /// The list of a folder, if one pass over the songs in memory makes it; else it is begun.
    fn make(&mut self, ui: &Ui, m: &AppModel, place: &Place) -> Option<List> {
        let tracks = &m.library.tracks;
        let menu = |rows: &[(&str, Place)]| {
            List::Menu(rows.iter().map(|(n, p)| ((*n).into(), p.clone())).collect())
        };
        Some(match place {
            Place::Top => menu(&[
                ("Playlists", Place::Playlists),
                ("Albums", Place::Albums),
                ("Artists", Place::Artists),
                ("Songs", Place::Songs),
            ]),
            Place::Playlists => {
                let own = ui.playlist_order(m).into_iter().map(|i| {
                    let p = &ui.playlists.lists[i];
                    (p.name.clone(), Place::Playlist(p.path.clone()))
                });
                let smart = ("Smart Playlists".into(), Place::Smart);
                List::Menu(std::iter::once(smart).chain(own).collect())
            }
            Place::Smart => {
                let filled =
                    |name: &str, filter: String| (name.into(), Place::Filled(filter, None));
                // Music's own lists (Recently Added and so on) are no playlists.
                let ready = (play_options::SMART.iter())
                    .filter(|(f, ..)| play_options::LISTS.iter().all(|(l, _)| l != f))
                    .map(|(f, name, _)| filled(name, (*f).into()));
                let own = m.smart.entries().iter().filter_map(|entry| match entry {
                    Entry::List(l) => Some(filled(&l.name, format!("{}{}", smart_ui::OWN, l.id))),
                    Entry::Unread(..) => None,
                });
                List::Menu(ready.chain(own).collect())
            }
            Place::Filled(filter, _) => {
                let songs = play_options::list_songs(m, tracks, filter).unwrap_or_default();
                List::Tracks(music(tracks, songs))
            }
            Place::Album(filter) => {
                let rows = Catalog::page(m, tracks, Screen::Album, filter);
                List::Tracks(
                    rows.iter()
                        .filter_map(Row::track)
                        .map(|i| i as u32)
                        .collect(),
                )
            }
            Place::Artist(name) => {
                let prefix = match m.settings.artists_list {
                    ArtistsList::AlbumArtists => "albumartist:",
                    _ => "artist:",
                };
                let rows = Catalog::page(m, tracks, Screen::Artist, &format!("{prefix}{name}"));
                List::Albums(albums(&rows))
            }
            Place::Playlist(path) => {
                let Some(playlist) = ui.playlists.get(path) else {
                    return Some(List::Tracks(vec![]));
                };
                let mut index = ui.playlist_index.borrow_mut();
                if !(index.read(tracks, 0) && index.find_some(tracks, playlist, 0)) {
                    drop(index);
                    self.begin(place, List::Tracks(vec![]));
                    return None;
                }
                drop(index);
                List::Tracks(music(tracks, ui.playable_shown(m, tracks, playlist)))
            }
            Place::Songs | Place::Albums | Place::Artists => {
                let (screen, empty) = match place {
                    Place::Songs => (Screen::Tracks, List::Tracks(vec![])),
                    Place::Albums => (Screen::Albums, List::Albums(vec![])),
                    _ => (Screen::Artists, List::Artists(vec![])),
                };
                let Some(rows) = ui.catalog.borrow().kept(m, tracks, screen) else {
                    self.begin(place, empty);
                    return None;
                };
                match place {
                    Place::Songs => List::Tracks(
                        rows.iter()
                            .filter_map(Row::track)
                            .map(|i| i as u32)
                            .collect(),
                    ),
                    Place::Albums => List::Albums(albums(&rows)),
                    _ => List::Artists(
                        (rows.iter())
                            .filter_map(|row| match row {
                                Row::Item(item) => crate::artist_of_filter(&item.key),
                                _ => None,
                            })
                            .map(Into::into)
                            .collect(),
                    ),
                }
            }
        })
    }
    fn begin(&mut self, place: &Place, done: List) {
        if self.making.as_ref().is_some_and(|w| w.place == *place) {
            return;
        }
        self.making = Some(Making {
            place: place.clone(),
            next: 0,
            groups: BTreeMap::new(),
            sorted: Sorted::default(),
            done,
        });
    }

    /// Goes on with the list an answer waits for, by `SLICE`; whether there is more to do.
    pub fn step(&mut self, ui: &Ui, m: &AppModel) -> bool {
        self.counter(ui, m);
        let Some(mut work) = self.making.take() else {
            return false;
        };
        let tracks = &m.library.tracks;
        if let Place::Playlist(path) = &work.place {
            let mut index = ui.playlist_index.borrow_mut();
            let Some(playlist) = ui.playlists.get(path) else {
                return false;
            };
            if !index.read(tracks, SLICE) || !index.find_some(tracks, playlist, SLICE) {
                self.making = Some(work);
                return true;
            }
            return false;
        }
        if work.go(m, tracks) {
            self.making = Some(work);
            return true;
        }
        self.keep(work.place, work.done);
        false
    }
    /// Nobody waits any more.
    pub fn stop(&mut self) {
        self.making = None;
    }
}

impl Making {
    fn go(&mut self, m: &AppModel, tracks: &[Track]) -> bool {
        if self.next < tracks.len() {
            let to = tracks.len().min(self.next + SLICE);
            for (t, i) in tracks[self.next..to].iter().zip(self.next as u32..) {
                if t.is_music() {
                    self.read(m, t, i);
                }
            }
            self.next = to;
            return true;
        }
        for _ in 0..SLICE {
            let Some((name, (first, mark))) = self.groups.pop_first() else {
                break;
            };
            if let Some(key) = self.group_key(m, tracks, &name, first, mark) {
                self.sorted.push(key, first);
            }
        }
        if !self.groups.is_empty() {
            return true;
        }
        for _ in 0..SLICE {
            let Some((key, i)) = self.sorted.pop() else {
                return false;
            };
            match &mut self.done {
                List::Tracks(rows) | List::Albums(rows) => rows.push(i),
                List::Artists(rows) => rows.push(key.rsplit('\0').next().unwrap_or("").into()),
                List::Menu(_) => {}
            }
        }
        true
    }
    fn read(&mut self, m: &AppModel, t: &Track, i: u32) {
        match self.place {
            Place::Songs => {
                let key = joined(catalog::title_key(track_title(t), m.settings.sort_articles));
                self.sorted.push(key, i);
            }
            Place::Albums => {
                let name = format!("{}\0{}", t.album, t.album_artist);
                let album = self.groups.entry(name).or_insert((i, 0));
                album.1 = crate::earliest_year(album.1, t.year);
            }
            _ => {
                let own = !catalog::hides_guests(m) || !t.compilation;
                for name in catalog::listed_artists(m, t) {
                    let artist = self.groups.entry(name.into()).or_insert((i, 0));
                    artist.1 |= u16::from(own);
                }
            }
        }
    }
    /// Where an album or artist stands; none for an artist who is not listed.
    fn group_key(
        &self,
        m: &AppModel,
        tracks: &[Track],
        name: &str,
        first: u32,
        mark: u16,
    ) -> Option<String> {
        let articles = m.settings.sort_articles;
        if self.place == Place::Artists {
            let first = !m.settings.favorite_artists.iter().any(|f| f == name);
            let key = |n| joined(catalog::artist_key(n, articles));
            return (mark != 0).then(|| format!("{}{}", u8::from(first), key(name)));
        }
        let (album, artist) = name.split_once('\0')?;
        Some(match m.settings.album_order {
            reborn_core::AlbumOrder::Title => {
                let (title, artist) = (
                    catalog::title_key(album, articles),
                    catalog::artist_key(artist, articles),
                );
                format!("{}\0{}", joined(title), joined(artist))
            }
            reborn_core::AlbumOrder::Artist => {
                let shown = catalog::shown_artist(artist, &tracks[first as usize]);
                let order = m.settings.artist_albums;
                let (year, title) =
                    catalog::within_artist(order, mark, catalog::title_key(album, articles));
                let shown = joined(catalog::artist_key(shown, articles));
                format!("{shown}\0{year:05}{}\0{artist}", joined(title))
            }
        })
    }
}
fn joined((sorted, name): (String, String)) -> String {
    format!("{sorted}\0{name}")
}
/// A playlist's songs without the books and films in it.
fn music(tracks: &[Track], songs: Vec<usize>) -> Vec<u32> {
    let music = songs.into_iter().filter(|&i| tracks[i].is_music());
    music.map(|i| i as u32).collect()
}
/// The first song of each album among these rows.
fn albums(rows: &[Row]) -> Vec<u32> {
    let album = |row: &Row| match row {
        Row::Item(item) if item.key.starts_with("album:") => item.art,
        _ => None,
    };
    rows.iter().filter_map(album).map(|i| i as u32).collect()
}
fn line(tracks: &[Track], list: &List, row: usize, uid: u64) -> Line {
    let (kind, name) = match list {
        List::Menu(rows) => {
            let (name, place) = &rows[row];
            let list = matches!(place, Place::Playlist(_) | Place::Filled(..));
            (if list { Kind::Playlist } else { Kind::Folder }, &**name)
        }
        List::Albums(rows) => (Kind::Album, &*tracks[rows[row] as usize].album),
        List::Artists(rows) => (Kind::Artist, &*rows[row]),
        List::Tracks(rows) => {
            let i = rows[row] as usize;
            (Kind::Song(i), track_title(&tracks[i]))
        }
    };
    let name = clean(name);
    Line { uid, kind, name }
}

#[cfg(test)]
#[path = "car_lists_tests.rs"]
mod tests;
