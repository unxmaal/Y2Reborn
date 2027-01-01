//! The library as a car's browser sees it: folders and songs by number, in the player's own order.
//!
//! A number (uid) is counter, folder and row. The counter changes with whatever moves a row, so an
//! old number never means another song. A long list is made in slices (`step`) between the main
//! loop's other work; until it is there the answer is `Later`. A long folder shows ranges of its
//! rows (`car_ranges`), and no two rows of a folder have the same name.

use crate::catalog::{self, Catalog, Row};
use crate::{car_ranges, display_or_unknown, play_options, smart_ui, track_title, Ui};
use reborn_core::sort::{past_article, SortAs};
use reborn_core::{smart::Entry, AlbumOrder, AppModel, ArtistsList, Screen, Track};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::ops::Range;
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
    Playlist(PathBuf),
    /// A list that fills itself, by its Songs filter, and what it was made from.
    Filled(String, Option<u64>),
    Artist(String),
    Album(String),
    /// Some pieces of a list too long for one folder.
    Range(Box<Place>, Range<u32>),
}
const FIXED: [Place; 5] = [
    Place::Top,
    Place::Playlists,
    Place::Smart,
    Place::Albums,
    Place::Artists,
];
impl Place {
    fn single(&self) -> bool {
        !FIXED.contains(self)
    }
    /// The list its rows are from.
    fn list(&self) -> &Self {
        match self {
            Self::Range(list, _) => list,
            _ => self,
        }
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
    fn kind(&self, row: usize) -> Kind {
        match self {
            Self::Menu(rows) => match rows[row].1 {
                Place::Playlist(_) | Place::Filled(..) => Kind::Playlist,
                _ => Kind::Folder,
            },
            Self::Albums(_) => Kind::Album,
            Self::Artists(_) => Kind::Artist,
            Self::Tracks(rows) => Kind::Song(rows[row] as usize),
        }
    }
}

/// A list as it is kept, and the row each of its pieces begins at.
struct Kept {
    place: Place,
    list: List,
    cuts: Vec<u32>,
}
/// What a folder shows of its list.
enum Shown {
    Rows(Range<usize>),
    /// Pieces, and the row itself where it stands alone.
    Ranges(Vec<(Range<u32>, Option<usize>)>),
}
impl Kept {
    fn piece(&self, n: u32) -> usize {
        let end = self.list.len();
        self.cuts.get(n as usize).map_or(end, |&row| row as usize)
    }
    fn shown(&self, m: &AppModel, folder: &Place) -> Shown {
        let pieces = match folder {
            Place::Range(_, pieces) => pieces.clone(),
            _ => 0..self.cuts.len() as u32,
        };
        if pieces.len() <= 1 {
            return Shown::Rows(self.piece(pieces.start)..self.piece(pieces.end));
        }
        let groups = car_ranges::groups(pieces);
        let room = car_ranges::label_room(groups.len());
        let alone = |g: &Range<u32>| {
            let (from, to) = (self.piece(g.start), self.piece(g.end));
            let fits = || text(m, &self.list, from).0.len() <= room;
            let folder = !matches!(self.list, List::Tracks(_));
            (folder && to - from == 1 && fits()).then_some(from)
        };
        let groups = groups.into_iter().map(|g| (g.clone(), alone(&g)));
        Shown::Ranges(groups.collect())
    }
    /// Every row of a folder.
    fn lines(&self, m: &AppModel, folder: &Place) -> Vec<(Kind, String)> {
        let (rows, longest): (Vec<_>, _) = match self.shown(m, folder) {
            Shown::Rows(rows) => (
                rows.map(|row| (self.list.kind(row), text(m, &self.list, row)))
                    .collect(),
                NAME,
            ),
            Shown::Ranges(groups) => {
                let room = car_ranges::label_room(groups.len());
                let line = |(g, alone): &(Range<u32>, Option<usize>)| match alone {
                    Some(row) => (self.list.kind(*row), text(m, &self.list, *row)),
                    None => (Kind::Folder, (self.label(m, g, room), String::new())),
                };
                (groups.iter().map(line).collect(), room)
            }
        };
        let (kinds, rows): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let names = car_ranges::distinct(&rows, longest);
        kinds.into_iter().zip(names).collect()
    }
    fn label(&self, m: &AppModel, pieces: &Range<u32>, room: usize) -> String {
        let (first, last) = (self.piece(pieces.start), self.piece(pieces.end) - 1);
        let name = |row: usize| match &self.list {
            List::Tracks(_) => (row + 1).to_string(),
            List::Artists(rows) => clean(past_article(&rows[row], SortAs::Artist)),
            List::Albums(rows) if self.place == Place::Albums => {
                let t = &m.library.tracks[rows[row] as usize];
                match m.settings.album_order {
                    AlbumOrder::Title => clean(past_article(&t.album, SortAs::Title)),
                    AlbumOrder::Artist => {
                        let artist = catalog::shown_artist(&t.album_artist, t);
                        clean(past_article(artist, SortAs::Artist))
                    }
                }
            }
            _ => text(m, &self.list, row).0,
        };
        car_ranges::label(&name(first), &name(last), room)
    }
}
/// A row's name, and who it is by.
fn text(m: &AppModel, list: &List, row: usize) -> (String, String) {
    let song = |i: u32| &m.library.tracks[i as usize];
    match list {
        List::Menu(rows) => (clean(&rows[row].0), String::new()),
        List::Artists(rows) => (clean(&rows[row]), String::new()),
        List::Albums(rows) => {
            let t = song(rows[row]);
            (clean(&t.album), clean(&catalog::album_artist(t)))
        }
        List::Tracks(rows) => {
            let t = song(rows[row]);
            (clean(track_title(t)), clean(&t.artist))
        }
    }
}
/// Goes on with the pieces of a list, by `SLICE` rows; whether there is more to do.
fn cut(m: &AppModel, place: &Place, list: &List, cuts: &mut Vec<u32>) -> bool {
    let all = list.len();
    if let List::Tracks(_) = list {
        // Counted, not read: done at once however long it is.
        cuts.extend((0..all.max(1) as u32).step_by(car_ranges::SONGS));
        return false;
    }
    if cuts.is_empty() {
        cuts.push(0);
    }
    for _ in 0..SLICE / car_ranges::FULL {
        let from = cuts[cuts.len() - 1] as usize;
        let to = all.min(from + car_ranges::FULL);
        let rows: Vec<_> = (from..to).map(|row| text(m, list, row)).collect();
        let mut fit = car_ranges::fitting(&rows, NAME);
        if *place == Place::Playlists && from == 0 && fit < all {
            fit = 1; // Smart Playlists stays a row of its own above the ranges.
        }
        if from + fit >= all {
            return false;
        }
        cuts.push((from + fit) as u32);
    }
    true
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
    pub fn and_then<U>(self, then: impl FnOnce(T) -> Answer<U>) -> Answer<U> {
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
#[derive(Clone, PartialEq, Eq)]
struct Stamp(
    crate::LibraryStamp,
    crate::ListedArtists,
    (reborn_core::AlbumOrder, reborn_core::ArtistAlbums),
    (u64, bool, u64),
    Vec<String>,
    BTreeMap<String, reborn_core::PlaylistSort>,
);

/// A whole-library list under way. Names are sorted as one text, its parts set apart by a zero byte.
struct Making {
    place: Place,
    next: usize,
    /// Albums with their first song and year, or artists and whether a song is their own.
    groups: BTreeMap<String, (u32, u16)>,
    sorted: Sorted,
    done: List,
    cuts: Vec<u32>,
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
    kept: Vec<Kept>,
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
            catalog::who_is_listed(m),
            (m.settings.album_order, m.settings.artist_albums),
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
        self.with(ui, m, folder, |place, kept| {
            let rows = match kept.shown(m, place) {
                Shown::Rows(rows) => rows.len(),
                Shown::Ranges(groups) => groups.len(),
            };
            let rows = rows as u32;
            Opened { folder, rows }
        })
    }
    /// Opens the folder a row stands for.
    pub fn open(&mut self, ui: &Ui, m: &AppModel, uid: u64) -> Answer<Opened> {
        let at = uid as u32 as usize;
        let place = self.row(ui, m, uid, |place, kept| {
            let row = match kept.shown(m, place) {
                Shown::Rows(rows) => (at < rows.len()).then(|| rows.start + at)?,
                Shown::Ranges(groups) => match groups.get(at)? {
                    (_, Some(row)) => *row,
                    (pieces, None) => {
                        let list = Box::new(place.list().clone());
                        return Some(Place::Range(list, pieces.clone()));
                    }
                },
            };
            Some(match &kept.list {
                List::Menu(rows) => rows[row].1.clone(),
                List::Albums(rows) => {
                    Place::Album(crate::album_filter(&m.library.tracks[rows[row] as usize]))
                }
                List::Artists(rows) => Place::Artist(rows[row].to_string()),
                List::Tracks(_) => return None,
            })
        });
        place.and_then(|place| self.enter(ui, m, place, (uid >> 32) as u16))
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
                    // The way up is in use as well.
                    let mut up = above;
                    while self.place(up).is_some() && up >= OPENED {
                        up = self.opened[self.opened.len() - 1].2;
                    }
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
        self.with(ui, m, folder, |place, kept| {
            let uid = |row| u64::from(counter) << 48 | u64::from(folder) << 32 | row as u64;
            (kept.lines(m, place).into_iter().enumerate())
                .skip(start as usize)
                .take(count.min(PAGE))
                .map(|(row, (kind, name))| Line {
                    uid: uid(row),
                    kind,
                    name,
                })
                .collect()
        })
    }
    /// One row by its number.
    pub fn line(&mut self, ui: &Ui, m: &AppModel, uid: u64) -> Answer<Line> {
        self.row(ui, m, uid, |place, kept| {
            let (kind, name) = (kept.lines(m, place).into_iter()).nth(uid as u32 as usize)?;
            Some(Line { uid, kind, name })
        })
    }

    fn row<T>(
        &mut self,
        ui: &Ui,
        m: &AppModel,
        uid: u64,
        read: impl FnOnce(&Place, &Kept) -> Option<T>,
    ) -> Answer<T> {
        if (uid >> 48) as u16 != self.counter(ui, m) {
            return Answer::Changed;
        }
        self.with(ui, m, (uid >> 32) as u16, read)
            .and_then(Answer::found)
    }
    fn with<T>(
        &mut self,
        ui: &Ui,
        m: &AppModel,
        folder: u16,
        read: impl FnOnce(&Place, &Kept) -> T,
    ) -> Answer<T> {
        self.counter(ui, m);
        let Some(folder) = self.place(folder) else {
            return Answer::Gone;
        };
        let place = folder.list();
        if let Some(at) = self.kept.iter().position(|k| k.place == *place) {
            let used = self.kept.remove(at);
            self.kept.push(used);
        } else {
            let Some(list) = self.make(ui, m, place) else {
                return Answer::Later;
            };
            let mut cuts = vec![];
            if cut(m, place, &list, &mut cuts) {
                self.begin(place, list, m.library.tracks.len(), cuts);
                return Answer::Later;
            }
            self.keep(place.clone(), list, cuts);
        }
        Answer::Ready(read(&folder, &self.kept[self.kept.len() - 1]))
    }
    fn keep(&mut self, place: Place, list: List, cuts: Vec<u32>) {
        self.kept.push(Kept { place, list, cuts });
        if self.kept.iter().filter(|k| k.place.single()).count() > SINGLES {
            let at = self.kept.iter().position(|k| k.place.single());
            let place = self.kept.remove(at.unwrap_or(0)).place;
            // Made again it may hold other songs under the same numbers.
            if matches!(place, Place::Filled(..)) {
                self.opened.retain(|(_, p, _)| *p.list() != place);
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
                let ready =
                    (play_options::SMART.iter()).map(|(f, name, _)| filled(name, (*f).into()));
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
                    self.begin(place, List::Tracks(vec![]), 0, vec![]);
                    return None;
                }
                drop(index);
                List::Tracks(music(tracks, ui.playable_shown(m, tracks, playlist)))
            }
            Place::Albums | Place::Artists => {
                let (screen, empty) = match place {
                    Place::Albums => (Screen::Albums, List::Albums(vec![])),
                    _ => (Screen::Artists, List::Artists(vec![])),
                };
                let Some(rows) = ui.catalog.borrow().kept(m, tracks, screen) else {
                    self.begin(place, empty, 0, vec![]);
                    return None;
                };
                match place {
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
            Place::Range(list, _) => return self.make(ui, m, list),
        })
    }
    fn begin(&mut self, place: &Place, done: List, next: usize, cuts: Vec<u32>) {
        if self.making.as_ref().is_some_and(|w| w.place == *place) {
            return;
        }
        self.making = Some(Making {
            place: place.clone(),
            next,
            groups: BTreeMap::new(),
            sorted: Sorted::default(),
            done,
            cuts,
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
        self.keep(work.place, work.done, work.cuts);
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
                return cut(m, &self.place, &self.done, &mut self.cuts);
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
        if self.place == Place::Artists {
            return (mark != 0).then(|| joined(catalog::artist_key(name)));
        }
        let (album, artist) = name.split_once('\0')?;
        Some(match m.settings.album_order {
            reborn_core::AlbumOrder::Title => {
                let (title, artist) = (catalog::title_key(album), catalog::artist_key(artist));
                format!("{}\0{}", joined(title), joined(artist))
            }
            reborn_core::AlbumOrder::Artist => {
                let shown = catalog::shown_artist(artist, &tracks[first as usize]);
                let order = m.settings.artist_albums;
                let (year, title) = catalog::within_artist(order, mark, album);
                let shown = joined(catalog::artist_key(shown));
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
#[cfg(test)]
#[path = "car_lists_tests.rs"]
mod tests;
