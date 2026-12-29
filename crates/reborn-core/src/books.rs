//! Audiobooks: which files are books, how they form books and in what order
//! their parts play.
//!
//! A file is a book when a folder named Audiobooks or Hörbücher (any case,
//! anywhere in its path) holds it, when it is an `.m4b`, or when its genre
//! says Audiobook or Hörbuch. Nothing here is stored: it follows from the
//! path and the tags, so a rule change needs no rescan.
//!
//! A book is the file's folder. Folders such as `CD 2` or `Part 1` fold into
//! the book above them, never past the first folder below the Audiobooks
//! folder (`Audiobooks/Part 1/` stays a book). `.m4b` files are whole books:
//! in one folder they are separate books unless they share an album tag
//! (`Book Part 1.m4b`, `Book Part 2.m4b`). A file lying directly in the
//! Audiobooks folder is a book of its own.
//!
//! Books form a series (Y2Linux #144) when two or more share a SERIES (or
//! MVNM, or grouping) tag, or else the folder that holds them below the
//! Audiobooks folder (`Audiobooks/<Series>/<Book>/`, `Audiobooks/<Series>/*.m4b`).
//! A series plays in the tagged order (SERIES-PART, MVIN), then by title.
use crate::{sort::fold, Track};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::HashMap, path::Path};

/// Folder names (folded) that hold audiobooks.
const FOLDERS: [&str; 11] = [
    "audiobooks",
    "audiobook",
    "audio books",
    "horbucher",
    "horbuch",
    "hoerbuecher",
    "hoerbuch",
    "horspiele",
    "horspiel",
    "hoerspiele",
    "hoerspiel",
];
/// Folder names (folded) that hold podcasts, one folder for each show.
const PODCASTS: [&str; 2] = ["podcasts", "podcast"];
/// Genres (folded) that mark a file as a book.
const GENRES: [&str; 10] = [
    "audiobook",
    "audiobooks",
    "audio book",
    "horbuch",
    "horbucher",
    "hoerbuch",
    "horspiel",
    "horspiele",
    "hoerspiel",
    "audio drama",
];

fn is_m4b(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m4b"))
}

/// Where the Audiobooks folder is among `path`'s folders (component index).
fn marker(path: &Path) -> Option<usize> {
    let parent = path.parent()?;
    parent
        .components()
        .position(|c| FOLDERS.contains(&fold(&c.as_os_str().to_string_lossy()).as_str()))
}

/// A song's disc: its tag, else the number of its `CD 2` or `Disc 2` folder, else 0.
pub fn disc_number(track: &Track) -> u32 {
    if track.disc > 0 {
        return track.disc;
    }
    let folder = track.path.parent().and_then(Path::file_name);
    let Some(name) = folder.and_then(|n| n.to_str()) else {
        return 0;
    };
    ["disc", "disk", "cd"]
        .iter()
        .find_map(|word| {
            let start = name.get(..word.len())?;
            let rest = name.get(word.len()..)?;
            start.eq_ignore_ascii_case(word).then_some(rest)
        })
        .map(|rest| rest.trim_matches([' ', '-', '_', '.']))
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// `Disc 2`, `CD1`, `Part 3`, `Vol. 1`, `Side A` and the like.
pub fn subdivision(name: &str) -> bool {
    let folded = fold(name);
    let mut words = folded.split(' ');
    let (Some(word), rest) = (words.next(), words.collect::<Vec<_>>()) else {
        return false;
    };
    const NAMES: [&str; 11] = [
        "disc", "disk", "cd", "part", "pt", "vol", "volume", "tape", "side", "teil", "tl",
    ];
    // "cd1" or "cd 1": a name, then a number (or a side letter).
    let (name, number) = match word.find(|c: char| c.is_ascii_digit()) {
        Some(at) if rest.is_empty() => (&word[..at], word[at..].to_string()),
        _ if rest.len() == 1 => (word, rest[0].to_string()),
        _ => return false,
    };
    NAMES.contains(&name)
        && (number.chars().all(|c| c.is_ascii_digit()) && !number.is_empty()
            || (name == "side" && number.len() == 1))
}

/// Whether `track` is a book (computed once when the library loads).
pub fn is_book(track: &Track) -> bool {
    !track.is_radio()
        && (marker(&track.path).is_some()
            || show_marker(&track.path).is_some()
            || is_m4b(&track.path)
            || GENRES.contains(&fold(&track.genre).as_str()))
}

/// Where the Podcasts folder is among the folders of `path`; none below an Audiobooks folder.
fn show_marker(path: &Path) -> Option<usize> {
    if marker(path).is_some() {
        return None;
    }
    path.parent()?
        .components()
        .position(|c| PODCASTS.contains(&fold(&c.as_os_str().to_string_lossy()).as_str()))
}

/// What the key of an episode begins with.
pub const EPISODE: &str = "podcast|";
/// Whether `track` is a podcast episode: a book of one file, listed under its show.
pub fn is_episode(track: &Track) -> bool {
    !track.is_radio() && show_marker(&track.path).is_some()
}

/// The show of an episode: the folder below Podcasts, else its album tag.
fn show_of(track: &Track) -> Option<Show> {
    let below = show_marker(&track.path)? + 1;
    let folder = track.path.parent()?.components().nth(below);
    let name = match folder {
        Some(folder) => folder.as_os_str().to_string_lossy().into_owned(),
        None if track.album.trim().is_empty() => "Other Episodes".into(),
        None => track.album.trim().to_owned(),
    };
    let key = fold(&name);
    Some(Show { key, name })
}

/// The folder that may hold a book's series: the book's own folder when
/// other books share it (`.m4b` files side by side), else the folder above
/// it (`Series/Book/Book.m4b` too); only one below the Audiobooks folder.
fn series_folder(track: &Track, dir: &Path, shared_dir: bool) -> Option<std::path::PathBuf> {
    let mark = marker(&track.path)?;
    let folder = if shared_dir { dir } else { dir.parent()? };
    (folder.components().count() > mark + 1).then(|| folder.to_path_buf())
}

/// The book a file belongs to: its stable key, the folder it is named after
/// and whether the file alone is the book (then its title names it).
fn identity(track: &Track) -> (String, std::path::PathBuf, bool) {
    let parent = track.path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mark = marker(&track.path);
    let depth = parent.components().count();
    if is_episode(track) {
        let key = format!("{EPISODE}{}|{}", track.source_id, track.path.display());
        return (key, parent, true);
    }
    // Directly in the Audiobooks folder: a book of its own.
    if mark.is_some_and(|m| m + 1 == depth) && !is_m4b(&track.path) {
        return (
            format!("{}|{}", track.source_id, track.path.display()),
            parent,
            true,
        );
    }
    // Fold disc folders into the book, never above the first folder below
    // the Audiobooks folder.
    let floor = mark.map_or(1, |m| m + 2);
    let mut dir = parent;
    while dir.components().count() > floor
        && dir
            .file_name()
            .is_some_and(|n| subdivision(&n.to_string_lossy()))
    {
        dir.pop();
    }
    let mut key = format!("{}|{}", track.source_id, dir.display());
    let mut alone = false;
    if is_m4b(&track.path) {
        let album = fold(&track.album);
        if album.is_empty() {
            key.push('|');
            key.push_str(&track.filename);
            alone = true;
        } else {
            key.push_str("|album:");
            key.push_str(&album);
        }
    }
    (key, dir, alone)
}

/// One audiobook: its parts in play order, as indexes into the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    /// Stable identity (source, folder, and for `.m4b` the album or file).
    pub key: String,
    pub title: String,
    /// The album artist or artist all parts share, else an author folder.
    pub author: String,
    pub parts: Vec<usize>,
    /// Sum of the parts; 0 when any part's length is unknown.
    pub duration_ms: u64,
    /// A part with a cover, for the book's picture.
    pub art: Option<usize>,
    /// The series it belongs to, when another book shares it.
    pub series: Option<Series>,
    /// The show, when it is a podcast episode.
    pub show: Option<Show>,
}

/// A podcast: the same folder name inside and on the card is one show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Show {
    pub key: String,
    pub name: String,
}

/// A book's series (Y2Linux #144).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    /// Stable identity: the folded tag, or the source and the folder.
    pub key: String,
    pub name: String,
    /// The tagged place in thousandths (`2.5` is 2500); `None` untagged.
    pub part: Option<u64>,
}

/// The first number in a series-part tag ("3", "2.5", "3/10", "Book 4") in
/// thousandths.
fn part_of(tag: &str) -> Option<u64> {
    let start = tag.find(|c: char| c.is_ascii_digit())?;
    let rest = &tag[start..];
    let end = rest
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || (c == '.' || c == ',') && i > 0))
        .map_or(rest.len(), |(i, _)| i);
    let number: f64 = rest[..end]
        .trim_end_matches(['.', ','])
        .replace(',', ".")
        .parse()
        .ok()?;
    (number < 1e12).then(|| (number * 1000.).round() as u64)
}

/// A book's series candidate before the "two books" rule: the tag all parts
/// share, else the folder above the book.
fn candidate(tracks: &[Track], parts: &[usize], folder: Option<&Path>) -> Option<Series> {
    let all = || parts.iter().map(|&i| &tracks[i]);
    let part = shared(all().map(|t| t.series_part.as_str())).and_then(part_of);
    if let Some(name) = shared(all().map(|t| t.series.as_str())) {
        return Some(Series {
            key: format!("tag:{}", fold(name)),
            name: name.to_owned(),
            part,
        });
    }
    let folder = folder?;
    Some(Series {
        key: format!("dir:{}|{}", tracks[parts[0]].source_id, folder.display()),
        name: folder.file_name()?.to_string_lossy().into_owned(),
        part,
    })
}

/// Keeps a series only where two or more books share it, named as the
/// first of them (A to Z) spells it.
fn keep_shared_series(books: &mut [Book]) {
    let mut seen: HashMap<String, (usize, String)> = HashMap::new();
    for s in books.iter().filter_map(|b| b.series.as_ref()) {
        seen.entry(s.key.clone()).or_insert((0, s.name.clone())).0 += 1;
    }
    for b in books {
        match b.series.as_mut().map(|s| (&seen[&s.key], s)) {
            Some(((count, _), _)) if *count < 2 => b.series = None,
            Some(((_, name), s)) => s.name.clone_from(name),
            None => {}
        }
    }
}

/// The books of the series `key` in their order: the tagged place first
/// (untagged after), then the title with numbers compared as numbers.
pub fn series_books<'a>(books: &'a [Book], key: &str) -> Vec<&'a Book> {
    let mut list: Vec<&Book> = books
        .iter()
        .filter(|b| b.series.as_ref().is_some_and(|s| s.key == key))
        .collect();
    list.sort_by(|a, b| {
        let place = |x: &Book| x.series.as_ref().and_then(|s| s.part).unwrap_or(u64::MAX);
        place(a)
            .cmp(&place(b))
            .then_with(|| natural(&a.title, &b.title))
            .then_with(|| a.key.cmp(&b.key))
    });
    list
}

/// The episodes of the show `key`, the newest first: by name when every name begins with a number
/// (a date, an episode's number), else by the file's time.
pub fn episodes<'a>(tracks: &[Track], books: &'a [Book], key: &str) -> Vec<&'a Book> {
    let mut list: Vec<&Book> = books
        .iter()
        .filter(|b| b.show.as_ref().is_some_and(|s| s.key == key))
        .collect();
    let file = |b: &Book| &tracks[b.parts[0]];
    let numbered = list
        .iter()
        .all(|b| file(b).filename.starts_with(|c: char| c.is_ascii_digit()));
    list.sort_by(|a, b| {
        let (x, y) = (file(b), file(a));
        let time = if numbered {
            Ordering::Equal
        } else {
            x.mtime.cmp(&y.mtime)
        };
        time.then_with(|| natural(&x.filename, &y.filename))
            .then_with(|| a.key.cmp(&b.key))
    });
    list
}

/// The value every item shares, if there is one and it is not empty.
fn shared<'a>(mut values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let first = values.next()?.trim();
    (!first.is_empty() && values.all(|v| v.trim() == first)).then_some(first)
}

/// Every book in `tracks` (only online books), A to Z by title.
pub fn books(tracks: &[Track]) -> Vec<Book> {
    let mut groups: HashMap<String, (std::path::PathBuf, bool, Vec<usize>)> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        if t.book && t.online {
            let (key, dir, alone) = identity(t);
            groups
                .entry(key)
                .or_insert_with(|| (dir, alone, vec![]))
                .2
                .push(i);
        }
    }
    // How many books each folder holds (several `.m4b` books share one).
    let mut per_dir: HashMap<(&str, &Path), usize> = HashMap::new();
    for (dir, _, parts) in groups.values() {
        *per_dir
            .entry((&tracks[parts[0]].source_id, dir))
            .or_default() += 1;
    }
    let shared_dir: HashMap<String, bool> = groups
        .iter()
        .map(|(key, (dir, _, parts))| {
            let source = tracks[parts[0]].source_id.as_str();
            (key.clone(), per_dir[&(source, dir.as_path())] > 1)
        })
        .collect();
    let mut books: Vec<Book> = groups
        .into_iter()
        .map(|(key, (dir, alone, mut parts))| {
            let folder = series_folder(&tracks[parts[0]], &dir, shared_dir[&key]);
            order(tracks, &mut parts);
            let all = || parts.iter().map(|&i| &tracks[i]);
            let show = show_of(&tracks[parts[0]]);
            let title = shared(all().map(|t| t.album.as_str()))
                .filter(|_| show.is_none())
                .map(str::to_owned)
                .or_else(|| alone.then(|| tracks[parts[0]].title.clone()))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| {
                    dir.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            let author = show
                .as_ref()
                .map(|s| s.name.as_str())
                .or_else(|| shared(all().map(|t| t.album_artist.as_str())))
                .or_else(|| shared(all().map(|t| t.artist.as_str())))
                .map(str::to_owned)
                .unwrap_or_else(|| author_folder(&tracks[parts[0]].path, &dir));
            let duration_ms = if all().any(|t| t.duration_ms == 0) {
                0
            } else {
                all().map(|t| t.duration_ms).sum()
            };
            let art = parts.iter().copied().find(|&i| tracks[i].artwork);
            let series = match show {
                Some(_) => None,
                None => candidate(tracks, &parts, folder.as_deref()),
            };
            Book {
                key,
                title,
                author,
                parts,
                duration_ms,
                art,
                series,
                show,
            }
        })
        .collect();
    books.sort_by_cached_key(|b| (fold(&b.title), fold(&b.author), b.key.clone()));
    keep_shared_series(&mut books);
    books
}

/// `Audiobooks/<Author>/<Book>`: the folder between, when there is one.
fn author_folder(path: &Path, book: &Path) -> String {
    let Some(m) = marker(path) else {
        return String::new();
    };
    let names: Vec<_> = book.components().collect();
    if names.len() == m + 3 {
        names[m + 1].as_os_str().to_string_lossy().into_owned()
    } else {
        String::new()
    }
}

/// Play order: disc, folder, track number (only when every part has one),
/// then file name with numbers compared as numbers.
pub fn order(tracks: &[Track], parts: &mut [usize]) {
    let numbered = parts.iter().all(|&i| tracks[i].track > 0);
    parts.sort_by(|&a, &b| {
        let (x, y) = (&tracks[a], &tracks[b]);
        x.disc
            .cmp(&y.disc)
            .then_with(|| {
                natural(
                    &x.path.parent().unwrap_or(Path::new("")).to_string_lossy(),
                    &y.path.parent().unwrap_or(Path::new("")).to_string_lossy(),
                )
            })
            .then_with(|| {
                if numbered {
                    x.track.cmp(&y.track)
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| natural(&x.filename, &y.filename))
            .then_with(|| x.id.cmp(&y.id))
    });
}

/// Compare with runs of digits as numbers ("2" before "10"), ignoring case.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |s: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = s.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        s.next();
                    }
                    n
                };
                let (n, m) = (take(&mut a), take(&mut b));
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let ord = n.len().cmp(&m.len()).then_with(|| n.cmp(m));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

// ------------------------------------------------------------- listening

/// A chapter mark inside a file, as the media layer reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterMark {
    pub start_ms: u64,
    pub end_ms: u64,
    pub title: String,
}

/// One chapter of a book: which part (file) holds it and where in that part.
/// `end_ms` 0 means "to the part's end".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub part: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub title: String,
}

/// The chapters of a book: a part's own chapter marks when it has any, else
/// the part itself. `marks[i]` belongs to `parts[i]`.
pub fn spans(parts: &[&Track], marks: &[Vec<ChapterMark>]) -> Vec<Span> {
    let mut out = vec![];
    for (i, track) in parts.iter().enumerate() {
        let number = out.len();
        match marks.get(i).filter(|m| !m.is_empty()) {
            Some(marks) => out.extend(marks.iter().enumerate().map(|(n, m)| Span {
                part: i,
                start_ms: if n == 0 { 0 } else { m.start_ms },
                end_ms: if n + 1 == marks.len() { 0 } else { m.end_ms },
                title: if m.title.trim().is_empty() {
                    format!("Chapter {}", number + n + 1)
                } else {
                    m.title.trim().to_owned()
                },
            })),
            None => out.push(Span {
                part: i,
                start_ms: 0,
                end_ms: 0,
                title: track.title.clone(),
            }),
        }
    }
    out
}

/// Lowest audiobook playback speed, in percent (`0.5×`).
pub const MIN_SPEED_PERCENT: u16 = 50;
/// Highest audiobook playback speed, in percent (`2×`).
pub const MAX_SPEED_PERCENT: u16 = 200;
/// Step per wheel detent on the audiobook playback speed slider, in percent (`0.05×`).
pub const SPEED_STEP_PERCENT: u16 = 5;

/// Clamps a playback speed factor (e.g. `1.65`) to the valid percent range (`50..=200`).
pub fn speed_percent(speed: f32) -> u16 {
    let pct = (speed * 100.).round() as i32;
    pct.clamp(i32::from(MIN_SPEED_PERCENT), i32::from(MAX_SPEED_PERCENT)) as u16
}

/// Previous restarts the chapter after this long in it, else goes back one.
pub const RESTART_AFTER_MS: u64 = 5_000;
/// The farthest the Previous and Next buttons move a book (Y2Linux #103: a
/// bump in a pocket sent a one-chapter book back to 0:00). A chapter start
/// farther away is reached from the menu's Previous/Next Chapter or Chapters.
pub const BUTTON_REACH_MS: u64 = 10 * 60_000;
/// What a button press skips instead when the chapter start is out of reach.
pub const BUTTON_SKIP_MS: u64 = 30_000;

/// The book being listened to: its parts (by path, so songs added to the
/// queue never confuse it) and its chapters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Listening {
    pub key: String,
    pub title: String,
    pub author: String,
    pub parts: Vec<std::path::PathBuf>,
    /// Lengths of the parts (0 unknown), for book time and percent.
    pub part_ms: Vec<u64>,
    pub chapters: Vec<Span>,
    /// Playback speed of this book (1.0 normal).
    #[serde(default = "normal_speed")]
    pub speed: f32,
}
fn normal_speed() -> f32 {
    1.0
}
impl Listening {
    pub fn new(book: &Book, tracks: &[Track], speed: f32) -> Self {
        let parts: Vec<&Track> = book.parts.iter().map(|&i| &tracks[i]).collect();
        Self {
            key: book.key.clone(),
            title: book.title.clone(),
            author: book.author.clone(),
            parts: parts.iter().map(|t| t.path.clone()).collect(),
            part_ms: parts.iter().map(|t| t.duration_ms).collect(),
            chapters: spans(&parts, &[]),
            speed,
        }
    }
    /// Which part `track` is, if it belongs to this book.
    pub fn part_of(&self, track: &Track) -> Option<usize> {
        // As bytes: comparing 1 600 paths part by part on every wheel step was felt (Y2Linux #192).
        let path = track.path.as_os_str();
        self.parts.iter().position(|p| p.as_os_str() == path)
    }
    fn end_of(&self, span: &Span) -> u64 {
        if span.end_ms > 0 {
            span.end_ms
        } else {
            self.part_ms.get(span.part).copied().unwrap_or(0)
        }
    }
    /// The chapter playing at `position_ms` of `part`.
    pub fn chapter_at(&self, part: usize, position_ms: u64) -> Option<usize> {
        self.chapters
            .iter()
            .rposition(|c| c.part == part && c.start_ms <= position_ms)
            .or_else(|| self.chapters.iter().position(|c| c.part == part))
    }
    /// Chapter `index`'s start, its length and how far `position_ms` is in it.
    pub fn chapter_span(&self, index: usize) -> Option<(u64, u64)> {
        let c = self.chapters.get(index)?;
        Some((c.start_ms, self.end_of(c).saturating_sub(c.start_ms)))
    }
    /// Where Next goes: the start of the following chapter, `None` at the end.
    pub fn next(&self, part: usize, position_ms: u64) -> Option<(usize, u64)> {
        let at = self.chapter_at(part, position_ms)?;
        self.chapters.get(at + 1).map(|c| (c.part, c.start_ms))
    }
    /// Where Previous goes: this chapter's start after `RESTART_AFTER_MS` in
    /// it (or in the first chapter), else the previous chapter's start.
    pub fn previous(&self, part: usize, position_ms: u64) -> Option<(usize, u64)> {
        let at = self.chapter_at(part, position_ms)?;
        let c = &self.chapters[at];
        if at == 0 || position_ms.saturating_sub(c.start_ms) > RESTART_AFTER_MS {
            return Some((c.part, c.start_ms));
        }
        let p = &self.chapters[at - 1];
        Some((p.part, p.start_ms))
    }
    /// The chapter the menu's Previous/Next Chapter goes to: the next one,
    /// this one's start after `RESTART_AFTER_MS` in it, else the one before.
    /// `None` after the last chapter.
    pub fn chapter_step(&self, part: usize, position_ms: u64, forward: bool) -> Option<usize> {
        let at = self.chapter_at(part, position_ms)?;
        let into = position_ms.saturating_sub(self.chapters[at].start_ms);
        match forward {
            true => Some(at + 1).filter(|&n| n < self.chapters.len()),
            false if at == 0 || into > RESTART_AFTER_MS => Some(at),
            false => Some(at - 1),
        }
    }
    /// Where the Previous or Next button goes (Y2Linux #103): the chapter
    /// step when it lands within `BUTTON_REACH_MS`, else `BUTTON_SKIP_MS` back
    /// or on inside this part. `None` only for Next with nothing left.
    pub fn button_step(
        &self,
        part: usize,
        position_ms: u64,
        forward: bool,
    ) -> Option<(usize, u64)> {
        let chapter = if forward {
            self.next(part, position_ms)
        } else {
            self.previous(part, position_ms)
        };
        if let Some(target) = chapter.filter(|&t| self.within_reach((part, position_ms), t)) {
            return Some(target);
        }
        if !forward {
            // At a part's start the skip goes on into the part before, so
            // Previous still reaches it.
            let before = part
                .checked_sub(1)
                .map(|p| (p, self.part_ms.get(p).copied().unwrap_or(0)));
            return Some(match before {
                Some((p, length)) if position_ms < BUTTON_SKIP_MS && length > 0 => {
                    (p, length.saturating_sub(BUTTON_SKIP_MS - position_ms))
                }
                _ => (part, position_ms.saturating_sub(BUTTON_SKIP_MS)),
            });
        }
        let end = self.part_ms.get(part).copied().unwrap_or(0);
        let on = position_ms + BUTTON_SKIP_MS;
        match chapter {
            _ if end > 0 && on < end => Some((part, on)),
            // The rest of this part is shorter than a skip: the next chapter.
            Some(target) => Some(target),
            None if end == 0 => Some((part, on)),
            None => None,
        }
    }
    /// Whether `to` is at most `BUTTON_REACH_MS` from `from`; a step into
    /// another part of unknown length counts as near (a file is a chapter).
    fn within_reach(&self, from: (usize, u64), to: (usize, u64)) -> bool {
        let distance = if from.0 == to.0 {
            Some(from.1.abs_diff(to.1))
        } else {
            self.progress(from.0, from.1)
                .zip(self.progress(to.0, to.1))
                .map(|((a, _), (b, _))| a.abs_diff(b))
        };
        distance.is_none_or(|d| d <= BUTTON_REACH_MS)
    }
    /// Milliseconds of the book before `part` plus `position_ms`; with the
    /// whole length, `None` when a part's length is unknown.
    pub fn progress(&self, part: usize, position_ms: u64) -> Option<(u64, u64)> {
        if self.part_ms.contains(&0) {
            return None;
        }
        let before: u64 = self.part_ms.iter().take(part).sum();
        Some((before + position_ms, self.part_ms.iter().sum()))
    }
}

// --------------------------------------------------------------- progress

/// Where a book was left. The part is kept by path and by name + size, so
/// a renamed or moved folder finds its place again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub part_path: std::path::PathBuf,
    pub part_name: String,
    pub part_size: u64,
    pub position_ms: u64,
    /// Unix seconds of the last listening.
    pub updated: i64,
    /// Counts up with every place saved: the order books were heard in, whatever the clock said.
    #[serde(default)]
    pub heard: u64,
    #[serde(default)]
    pub finished: bool,
    #[serde(default = "normal_speed")]
    pub speed: f32,
}

/// Every book's progress, by book key (`state/books.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub books: std::collections::BTreeMap<String, Progress>,
}
impl Shelf {
    /// The shelf in a file's `bytes`; JSON of another shape is none, not an empty one.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}

/// Rewind on resume: a little after a short pause, more after a long one.
pub fn rewind_ms(paused_seconds: i64) -> u64 {
    match paused_seconds {
        ..600 => 5_000,
        600..86_400 => 15_000,
        _ => 30_000,
    }
}

impl Shelf {
    fn next_heard(&self) -> u64 {
        self.books.values().map(|p| p.heard).max().unwrap_or(0) + 1
    }
    /// This book's progress and the key it is stored under: its own key, or
    /// a record whose part is one of the book's files (by name and size).
    pub fn find<'a>(&'a self, book: &Book, tracks: &[Track]) -> Option<(&'a str, &'a Progress)> {
        if let Some((key, p)) = self.books.get_key_value(&book.key) {
            return Some((key.as_str(), p));
        }
        let own = |p: &Progress| book.parts.iter().any(|&i| tracks[i].path == p.part_path);
        // Rips cut to equal lengths share names and sizes: only a file that is gone was renamed.
        let renamed = |p: &Progress| {
            book.parts
                .iter()
                .any(|&i| tracks[i].filename == p.part_name && tracks[i].size == p.part_size)
                && !tracks.iter().any(|t| t.path == p.part_path)
        };
        let found = self.books.iter().find(|(_, p)| own(p));
        found
            .or_else(|| self.books.iter().find(|(_, p)| renamed(p)))
            .map(|(key, p)| (key.as_str(), p))
    }
    /// Remember `book` at `part` (an index into its parts), `position_ms`.
    /// The first seconds of a book are not worth a place; a renamed book's
    /// old record moves to its new key.
    pub fn record(
        &mut self,
        book: &Book,
        tracks: &[Track],
        part: usize,
        position_ms: u64,
        speed: f32,
        now: i64,
    ) {
        let old = self.find(book, tracks).map(|(k, _)| k.to_owned());
        let started = part > 0 || position_ms >= 10_000;
        // Saving a place that did not move (a pause, a shutdown) keeps the
        // time it was last listened at: the rewind and the order follow it.
        let heard = self.next_heard();
        let kept = old
            .as_ref()
            .and_then(|k| self.books.get(k))
            .filter(|p| {
                book.parts
                    .get(part)
                    .is_some_and(|&i| tracks[i].path == p.part_path)
                    && p.position_ms == position_ms
                    && (p.speed - speed).abs() < 0.001
            })
            .map(|p| (p.updated, p.heard));
        let finished = old
            .as_ref()
            .and_then(|k| self.books.get(k))
            .is_some_and(|p| p.finished && part == 0 && position_ms < 10_000);
        // A book's first seconds are no place yet; a started book keeps one,
        // also at 0:00 (Y2Linux #103: a jump there erased it). Only Clear
        // Progress (`forget`) and Mark Finished remove it.
        let had_place = old.is_some();
        if let Some(old) = old {
            self.books.remove(&old);
        }
        if !started && !finished && !had_place {
            return;
        }
        let Some(&index) = book.parts.get(part) else {
            return;
        };
        let t = &tracks[index];
        self.books.insert(
            book.key.clone(),
            Progress {
                part_path: t.path.clone(),
                part_name: t.filename.clone(),
                part_size: t.size,
                position_ms,
                updated: kept.map_or(now, |(updated, _)| updated),
                heard: kept.map_or(heard, |(_, heard)| heard),
                finished,
                speed,
            },
        );
    }
    /// Mark `book` finished (or not): finished books start over.
    pub fn set_finished(&mut self, book: &Book, tracks: &[Track], finished: bool, now: i64) {
        let speed = self.find(book, tracks).map_or(1.0, |(_, p)| p.speed);
        let heard = self.next_heard();
        self.forget(book, tracks);
        if finished {
            let t = &tracks[book.parts[0]];
            self.books.insert(
                book.key.clone(),
                Progress {
                    part_path: t.path.clone(),
                    part_name: t.filename.clone(),
                    part_size: t.size,
                    position_ms: 0,
                    updated: now,
                    heard,
                    finished: true,
                    speed,
                },
            );
        }
    }
    /// Forget the finished episodes heard longest ago whose file is `gone` (asked with its storage
    /// and path), until `most` places are left. A book, a place in the middle and a renamed file
    /// stay. How many went.
    pub fn trim(
        &mut self,
        most: usize,
        tracks: &[Track],
        gone: impl Fn(&str, &Path) -> bool,
    ) -> usize {
        let over = self.books.len().saturating_sub(most);
        if over == 0 {
            return 0;
        }
        let known: std::collections::HashSet<(&str, u64)> = tracks
            .iter()
            .map(|t| (t.filename.as_str(), t.size))
            .collect();
        let mut old: Vec<(u64, String)> = self
            .books
            .iter()
            .filter(|(_, p)| p.finished && !known.contains(&(p.part_name.as_str(), p.part_size)))
            .filter(|(key, p)| {
                let source = key.strip_prefix(EPISODE).and_then(|k| k.split_once('|'));
                source.is_some_and(|(source, _)| gone(source, &p.part_path))
            })
            .map(|(key, p)| (p.heard, key.clone()))
            .collect();
        old.sort();
        old.truncate(over);
        for (_, key) in &old {
            self.books.remove(key);
        }
        old.len()
    }
    pub fn forget(&mut self, book: &Book, tracks: &[Track]) {
        if let Some(key) = self.find(book, tracks).map(|(k, _)| k.to_owned()) {
            self.books.remove(&key);
        }
    }
    /// Where `book` continues: (part index, position) with the rewind, the
    /// start for a new or finished book. A place within 5 s of a part's end
    /// continues at the next part. A part with another ending is the same part.
    pub fn resume(&self, book: &Book, tracks: &[Track], now: i64) -> (usize, u64) {
        let Some((_, p)) = self.find(book, tracks).filter(|(_, p)| !p.finished) else {
            return (0, 0);
        };
        let at = |same: &dyn Fn(&Track) -> bool| book.parts.iter().position(|&i| same(&tracks[i]));
        let part = at(&|t| t.path == p.part_path)
            .or_else(|| at(&|t| t.filename == p.part_name && t.size == p.part_size))
            .or_else(|| at(&|t| t.path.with_extension("") == p.part_path.with_extension("")));
        let Some(part) = part else {
            // Its file is gone: the part that followed it.
            let gone = p.part_path.to_string_lossy();
            let after = at(&|t| natural(&t.path.to_string_lossy(), &gone).is_gt());
            return (after.unwrap_or(0), 0);
        };
        let length = tracks[book.parts[part]].duration_ms;
        if length > 0 && p.position_ms + 5_000 >= length && part + 1 < book.parts.len() {
            return (part + 1, 0);
        }
        let back = rewind_ms(now - p.updated);
        (part, p.position_ms.saturating_sub(back))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Track {
        let mut t = Track {
            id: path.len() as i64,
            source_id: "internal".into(),
            path: path.into(),
            filename: Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            title: Path::new(path)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            duration_ms: 60_000,
            online: true,
            ..Default::default()
        };
        t.book = is_book(&t);
        t
    }
    fn keys(tracks: &[Track]) -> Vec<(String, Vec<String>)> {
        books(tracks)
            .into_iter()
            .map(|b| {
                (
                    b.title,
                    b.parts
                        .iter()
                        .map(|&i| tracks[i].filename.clone())
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_file_under_podcasts_is_an_episode_of_its_folders_show() {
        let mut all = vec![
            file("/m/Podcasts/Tech Talk/2024-02-01 Two.mp3"),
            file("/m/Podcasts/Tech Talk/2024-10-01 Ten.mp3"),
            file("/card/PODCAST/tech talk/Season 2/2024-05-01 Five.m4b"),
            file("/m/Podcasts/loose.mp3"),
            file("/m/Audiobooks/Podcasts/Dune/01.mp3"),
            file("/m/Music/Podcasts.mp3"),
        ];
        all[3].album = "News".into();
        let is: Vec<_> = all.iter().map(|t| (t.book, is_episode(t))).collect();
        let (episode, book, song) = ((true, true), (true, false), (false, false));
        assert_eq!(is, [episode, episode, episode, episode, book, song]);
        let books = books(&all);
        assert_eq!(books.len(), 5);
        let shown = |key: &str| -> Vec<usize> {
            let list = episodes(&all, &books, key);
            list.iter().map(|b| b.parts[0]).collect()
        };
        assert_eq!(shown("tech talk"), [1, 2, 0]);
        assert_eq!(shown("news"), [3]);
        // One name without a number: the files' times.
        all[0].filename = "Two.mp3".into();
        for (t, time) in all.iter_mut().zip([30, 10, 20]) {
            t.mtime = time;
        }
        let list = episodes(&all, &books, "tech talk");
        assert_eq!(
            list.iter().map(|b| b.parts[0]).collect::<Vec<_>>(),
            [0, 2, 1]
        );
        assert!(list
            .iter()
            .all(|b| b.series.is_none() && b.author.to_lowercase() == "tech talk"));
    }

    #[test]
    fn folders_m4b_and_genre_make_books_and_music_stays_music() {
        assert!(file("/m/Audiobooks/Dune/01.mp3").book);
        assert!(
            file("/m/Media/HÖRBÜCHER/Momo/01.mp3").book,
            "any case, umlauts"
        );
        assert!(file("/m/Hoerbuecher/Momo/01.mp3").book);
        assert!(file("/m/Music/Book.M4B").book);
        assert!(!file("/m/Music/Song.m4a").book);
        assert!(
            !file("/m/MyAudiobooks/x.mp3").book,
            "a word inside a name is not the folder"
        );
        assert!(
            !file("/m/Music/Audiobooks.mp3").book,
            "a file name is not the folder"
        );
        let mut tagged = file("/m/Music/Talk/01.mp3");
        tagged.genre = "Hörbuch".into();
        assert!(is_book(&tagged));
        let mut radio = Track::radio(&Default::default());
        radio.path = "/Audiobooks/stream".into();
        assert!(!is_book(&radio));
    }

    #[test]
    fn disc_folders_fold_into_the_book_and_author_folders_stay() {
        let tracks = [
            file("/m/Audiobooks/Frank Herbert/Dune/CD 2/01.mp3"),
            file("/m/Audiobooks/Frank Herbert/Dune/CD 1/02.mp3"),
            file("/m/Audiobooks/Frank Herbert/Dune/CD 1/01.mp3"),
            file("/m/Audiobooks/Frank Herbert/Dune/CD 10/01.mp3"),
            file("/m/Audiobooks/Part 1/a.mp3"),
            file("/m/Audiobooks/Loose.mp3"),
        ];
        let books = books(&tracks);
        let dune = books.iter().find(|b| b.title == "Dune").unwrap();
        assert_eq!(
            dune.author, "Frank Herbert",
            "the author folder names the author"
        );
        let order: Vec<_> = dune.parts.iter().map(|&i| tracks[i].path.clone()).collect();
        assert_eq!(
            order,
            [
                "/m/Audiobooks/Frank Herbert/Dune/CD 1/01.mp3",
                "/m/Audiobooks/Frank Herbert/Dune/CD 1/02.mp3",
                "/m/Audiobooks/Frank Herbert/Dune/CD 2/01.mp3",
                "/m/Audiobooks/Frank Herbert/Dune/CD 10/01.mp3",
            ]
            .map(std::path::PathBuf::from)
        );
        assert_eq!(dune.duration_ms, 4 * 60_000);
        assert!(
            books.iter().any(|b| b.title == "Part 1"),
            "a book named like a part"
        );
        assert!(
            books.iter().any(|b| b.title == "Loose"),
            "a loose file is a book"
        );
        assert_eq!(books.len(), 3);
    }

    #[test]
    fn m4b_files_are_whole_books_unless_they_share_an_album() {
        let mut tracks = vec![
            file("/m/Audiobooks/Tolkien/Hobbit.m4b"),
            file("/m/Audiobooks/Tolkien/Return of the King.m4b"),
            file("/m/Music/Book Part 2.m4b"),
            file("/m/Music/Book Part 1.m4b"),
        ];
        tracks[2].album = "The Book".into();
        tracks[3].album = "The Book".into();
        assert_eq!(
            keys(&tracks),
            [
                ("Hobbit".to_string(), vec!["Hobbit.m4b".to_string()]),
                (
                    "Return of the King".to_string(),
                    vec!["Return of the King.m4b".to_string()]
                ),
                (
                    "The Book".to_string(),
                    vec!["Book Part 1.m4b".to_string(), "Book Part 2.m4b".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn tags_name_the_book_and_order_follows_disc_then_track_then_name() {
        let mut tracks = vec![
            file("/m/Audiobooks/x/b.mp3"),
            file("/m/Audiobooks/x/a.mp3"),
            file("/m/Audiobooks/x/c.mp3"),
        ];
        for (t, (n, d)) in tracks.iter_mut().zip([(1, 2), (2, 1), (1, 1)]) {
            t.album = "Momo".into();
            t.album_artist = "Michael Ende".into();
            t.track = n;
            t.disc = d;
        }
        let book = &books(&tracks)[0];
        assert_eq!(
            (book.title.as_str(), book.author.as_str()),
            ("Momo", "Michael Ende")
        );
        let names: Vec<_> = book
            .parts
            .iter()
            .map(|&i| tracks[i].filename.as_str())
            .collect();
        assert_eq!(names, ["c.mp3", "a.mp3", "b.mp3"]);
        // One part without a number: names decide, naturally.
        tracks[0].track = 0;
        tracks[0].disc = 0;
        tracks[1].disc = 0;
        tracks[2].disc = 0;
        let mut parts = vec![0, 1, 2];
        order(&tracks, &mut parts);
        assert_eq!(parts, [1, 0, 2]);
        // An unknown length leaves the book's length unknown.
        tracks[1].duration_ms = 0;
        assert_eq!(books(&tracks)[0].duration_ms, 0);
    }

    fn mark(start_ms: u64, end_ms: u64, title: &str) -> ChapterMark {
        ChapterMark {
            start_ms,
            end_ms,
            title: title.into(),
        }
    }

    #[test]
    fn chapters_come_from_marks_or_from_the_parts() {
        let a = file("/m/Audiobooks/B/1.mp3");
        let b = file("/m/Audiobooks/B/2.m4b");
        let spans = spans(
            &[&a, &b],
            &[
                vec![],
                vec![mark(0, 20_000, "Intro"), mark(20_000, 60_000, " ")],
            ],
        );
        let shown: Vec<_> = spans
            .iter()
            .map(|s| (s.part, s.start_ms, s.end_ms, s.title.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (0, 0, 0, "1"),
                (1, 0, 20_000, "Intro"),
                (1, 20_000, 0, "Chapter 3")
            ],
            "a part without marks is one chapter; the last mark runs to the end"
        );
    }

    #[test]
    fn next_and_previous_move_by_chapter_and_previous_restarts_after_five_seconds() {
        let tracks = vec![file("/m/Audiobooks/B/1.mp3"), file("/m/Audiobooks/B/2.mp3")];
        let book = &books(&tracks)[0];
        let mut l = Listening::new(book, &tracks, 1.0);
        let parts: Vec<&Track> = book.parts.iter().map(|&i| &tracks[i]).collect();
        l.chapters = spans(
            &parts,
            &[
                vec![mark(0, 30_000, "One"), mark(30_000, 60_000, "Two")],
                vec![],
            ],
        );
        assert_eq!(l.chapter_at(0, 31_000), Some(1));
        assert_eq!(l.next(0, 1_000), Some((0, 30_000)), "same file: a seek");
        assert_eq!(l.next(0, 31_000), Some((1, 0)), "into the next file");
        assert_eq!(l.next(1, 5_000), None, "the end stays where it is");
        assert_eq!(
            l.previous(0, 40_000),
            Some((0, 30_000)),
            "restart after 5 s"
        );
        assert_eq!(
            l.previous(0, 33_000),
            Some((0, 0)),
            "early: the chapter before"
        );
        assert_eq!(
            l.previous(0, 2_000),
            Some((0, 0)),
            "the first chapter restarts"
        );
        assert_eq!(l.previous(1, 1_000), Some((0, 30_000)));
        assert_eq!(l.chapter_span(1), Some((30_000, 30_000)));
        assert_eq!(l.progress(1, 30_000), Some((90_000, 120_000)));
        // Near chapter starts the buttons step like the menu does.
        assert_eq!(l.button_step(0, 40_000, false), Some((0, 30_000)));
        assert_eq!(l.button_step(0, 31_000, true), Some((1, 0)));
        assert_eq!(l.button_step(1, 45_000, true), None, "nothing left to skip");
        // The menu's Previous/Next Chapter, by chapter number.
        assert_eq!(l.chapter_step(0, 40_000, true), Some(2));
        assert_eq!(
            l.chapter_step(0, 40_000, false),
            Some(1),
            "restart after 5 s"
        );
        assert_eq!(l.chapter_step(0, 31_000, false), Some(0));
        assert_eq!(l.chapter_step(1, 1_000, true), None, "the last chapter");
    }

    #[test]
    fn a_button_never_moves_a_long_chapter_far() {
        // Y2Linux #103: one 20-hour file, one chapter (no marks, or not read
        // yet). A bump of Previous sent it to 0:00.
        let mut tracks = vec![file("/m/Audiobooks/B/book.m4b")];
        tracks[0].duration_ms = 20 * 3_600_000;
        let book = &books(&tracks)[0];
        let l = Listening::new(book, &tracks, 1.0);
        let at = 5 * 3_600_000;
        assert_eq!(l.button_step(0, at, false), Some((0, at - BUTTON_SKIP_MS)));
        assert_eq!(l.button_step(0, at, true), Some((0, at + BUTTON_SKIP_MS)));
        assert_eq!(
            l.button_step(0, 10_000, false),
            Some((0, 0)),
            "near: the start"
        );
        let end = tracks[0].duration_ms;
        assert_eq!(l.button_step(0, end - 10_000, true), None);
        // Two long files: Previous at the second's start goes on into the first.
        let mut tracks = vec![file("/m/Audiobooks/B/1.mp3"), file("/m/Audiobooks/B/2.mp3")];
        for t in &mut tracks {
            t.duration_ms = 3_600_000;
        }
        let book = &books(&tracks)[0];
        let l = Listening::new(book, &tracks, 1.0);
        assert_eq!(l.button_step(1, 2_000, false), Some((0, 3_572_000)));
        assert_eq!(
            l.button_step(0, 3_590_000, true),
            Some((1, 0)),
            "near: the next file"
        );
    }

    #[test]
    fn a_started_book_keeps_its_place_at_its_start() {
        let mut tracks = vec![file("/m/Audiobooks/B/book.m4b")];
        tracks[0].duration_ms = 3_600_000;
        let book = books(&tracks).remove(0);
        let mut shelf = Shelf::default();
        shelf.record(&book, &tracks, 0, 1_800_000, 1.0, 1_000);
        // Previous to 0:00, then a checkpoint: the book stays started.
        shelf.record(&book, &tracks, 0, 0, 1.0, 1_010);
        assert_eq!(shelf.books[&book.key].position_ms, 0);
        shelf.forget(&book, &tracks);
        assert!(shelf.books.is_empty(), "Clear Progress still clears");
    }

    #[test]
    fn progress_is_kept_rewound_and_found_again_after_a_rename() {
        let mut tracks = vec![file("/m/Audiobooks/B/1.mp3"), file("/m/Audiobooks/B/2.mp3")];
        for (t, size) in tracks.iter_mut().zip([100, 200]) {
            t.size = size;
        }
        let book = books(&tracks).remove(0);
        let mut shelf = Shelf::default();
        shelf.record(&book, &tracks, 0, 4_000, 1.0, 1_000);
        assert!(shelf.books.is_empty(), "the first seconds are no place");
        shelf.record(&book, &tracks, 1, 40_000, 1.25, 1_000);
        // Saved again unmoved (a shutdown while paused): the time stays.
        shelf.record(&book, &tracks, 1, 40_000, 1.25, 1_900);
        assert_eq!(shelf.books[&book.key].updated, 1_000);
        assert_eq!(shelf.resume(&book, &tracks, 1_060), (1, 35_000), "5 s back");
        assert_eq!(shelf.resume(&book, &tracks, 1_000 + 3_600), (1, 25_000));
        assert_eq!(shelf.resume(&book, &tracks, 1_000 + 200_000), (1, 10_000));
        // A place at a part's very end continues with the next part.
        shelf.record(&book, &tracks, 0, 58_000, 1.0, 1_000);
        assert_eq!(shelf.resume(&book, &tracks, 1_001), (1, 0));
        // The folder is renamed: same files, new key and paths.
        let mut moved = tracks.clone();
        for t in &mut moved {
            t.path = std::path::PathBuf::from(
                t.path.to_string_lossy().replace("/B/", "/Book B/").as_ref() as &str,
            );
        }
        let renamed = books(&moved).remove(0);
        assert_ne!(renamed.key, book.key);
        assert_eq!(shelf.resume(&renamed, &moved, 1_001), (1, 0));
        shelf.record(&renamed, &moved, 1, 20_000, 1.0, 2_000);
        assert_eq!(shelf.books.len(), 1, "the record moved to the new key");
        assert!(shelf.books.contains_key(&renamed.key));
        // Finished books start over; a few seconds in, still finished.
        shelf.set_finished(&renamed, &moved, true, 3_000);
        assert_eq!(shelf.resume(&renamed, &moved, 3_001), (0, 0));
        shelf.record(&renamed, &moved, 0, 3_000, 1.0, 3_010);
        assert!(shelf.books[&renamed.key].finished);
        shelf.record(&renamed, &moved, 0, 30_000, 1.0, 3_100);
        assert!(
            !shelf.books[&renamed.key].finished,
            "listening again unfinishes it"
        );
        shelf.forget(&renamed, &moved);
        assert!(shelf.books.is_empty());
    }

    #[test]
    fn a_place_outlives_its_file() {
        let part = |n: &str| file(&format!("/m/Audiobooks/B/{n}"));
        let tracks = ["1.mp3", "2.mp3", "10.mp3"].map(part).to_vec();
        let book = books(&tracks).remove(0);
        let mut shelf = Shelf::default();
        shelf.record(&book, &tracks, 1, 40_000, 1.0, 1_000);
        let resume = |names: &[&str]| {
            let tracks: Vec<_> = names.iter().map(|n| part(n)).collect();
            shelf.resume(&books(&tracks).remove(0), &tracks, 1_001)
        };
        assert_eq!(
            resume(&["1.mp3", "2.m4a", "10.mp3"]),
            (1, 35_000),
            "encoded anew"
        );
        assert_eq!(
            resume(&["1.mp3", "10.mp3"]),
            (1, 0),
            "deleted: the part after it"
        );
        assert_eq!(resume(&["1.mp3"]), (0, 0), "nothing after it");
    }

    /// Two books of a fixed-length rip: "01.mp3" has the same size in both.
    fn same_sized(paths: [&str; 2]) -> Vec<Track> {
        let mut tracks = paths.map(file).to_vec();
        for t in &mut tracks {
            t.size = 2_400_000;
        }
        tracks
    }

    #[test]
    fn a_new_book_does_not_start_at_another_book_s_place() {
        let tracks = same_sized(["/m/Audiobooks/A/01.mp3", "/m/Audiobooks/B/01.mp3"]);
        let books = books(&tracks);
        let mut shelf = Shelf::default();
        shelf.record(&books[0], &tracks, 0, 40_000, 1.0, 1_000);
        assert_eq!(shelf.resume(&books[1], &tracks, 1_001), (0, 0));
    }

    #[test]
    fn listening_to_one_book_does_not_erase_another_book_s_place() {
        let tracks = same_sized(["/m/Audiobooks/A/01.mp3", "/m/Audiobooks/B/01.mp3"]);
        let books = books(&tracks);
        let mut shelf = Shelf::default();
        shelf.record(&books[0], &tracks, 0, 40_000, 1.0, 1_000);
        shelf.record(&books[1], &tracks, 0, 15_000, 1.0, 2_000);
        let place = shelf.books.get(&books[0].key).map(|p| p.position_ms);
        assert_eq!(place, Some(40_000), "the first book's place");
    }

    #[test]
    fn a_book_resumes_on_its_own_cd_when_cds_share_file_names_and_sizes() {
        let tracks = same_sized(["/m/Audiobooks/A/CD 1/01.mp3", "/m/Audiobooks/A/CD 2/01.mp3"]);
        let book = books(&tracks).remove(0);
        let mut shelf = Shelf::default();
        shelf.record(&book, &tracks, 1, 40_000, 1.0, 1_000);
        assert_eq!(shelf.resume(&book, &tracks, 1_001), (1, 35_000));
    }

    #[test]
    fn speed_percent_clamps_and_rounds_to_range() {
        assert_eq!(speed_percent(0.5), 50);
        assert_eq!(speed_percent(1.0), 100);
        assert_eq!(speed_percent(1.65), 165);
        assert_eq!(speed_percent(1.7), 170);
        assert_eq!(speed_percent(2.0), 200);
        assert_eq!(speed_percent(0.2), MIN_SPEED_PERCENT);
        assert_eq!(speed_percent(3.0), MAX_SPEED_PERCENT);
    }

    #[test]
    fn natural_order_reads_numbers_as_numbers() {
        assert_eq!(natural("Chapter 2", "chapter 10"), Ordering::Less);
        assert_eq!(natural("01", "1"), Ordering::Equal);
        assert_eq!(natural("b", "A"), Ordering::Greater);
        assert!(subdivision("CD1") && subdivision("Disc 02") && subdivision("Part 3"));
        assert!(subdivision("Side A") && subdivision("Teil 2"));
        assert!(!subdivision("Discovery") && !subdivision("Part of Me") && !subdivision("CD"));
    }

    fn series_of(books: &[Book], title: &str) -> Option<String> {
        let b = books.iter().find(|b| b.title == title).unwrap();
        b.series.as_ref().map(|s| s.name.clone())
    }

    #[test]
    fn horspiele_folders_and_genre_are_books() {
        assert!(file("/m/Hörspiele/Die drei ???/001/01.mp3").book);
        assert!(file("/m/Hoerspiele/Momo/01.mp3").book);
        let mut tagged = file("/m/Music/Drama/01.mp3");
        tagged.genre = "Hörspiel".into();
        assert!(is_book(&tagged));
    }

    #[test]
    fn a_folder_of_two_books_is_their_series_and_one_book_stays_alone() {
        let tracks = [
            file("/m/Audiobooks/Die drei ???/010 Der Fluch/01.mp3"),
            file("/m/Audiobooks/Die drei ???/002 Der Super-Papagei/01.mp3"),
            file("/m/Audiobooks/Die drei ???/001 Der Phantomsee/CD 1/01.mp3"),
            file("/m/Audiobooks/Discworld/02 The Light Fantastic.m4b"),
            file("/m/Audiobooks/Discworld/01 The Colour of Magic.m4b"),
            file("/m/Audiobooks/Die drei ???/011 Im Folder/011 Im Folder.m4b"),
            file("/m/Audiobooks/Frank Herbert/Dune/01.mp3"),
            file("/m/Audiobooks/Momo/01.mp3"),
            file("/m/Audiobooks/Loose.m4b"),
            file("/m/Music/A.m4b"),
            file("/m/Music/B.m4b"),
        ];
        let books = books(&tracks);
        assert_eq!(
            series_of(&books, "010 Der Fluch").as_deref(),
            Some("Die drei ???")
        );
        assert_eq!(
            series_of(&books, "01 The Colour of Magic").as_deref(),
            Some("Discworld"),
            "loose .m4b files in one folder"
        );
        assert_eq!(series_of(&books, "Dune"), None, "one book is no series");
        assert_eq!(series_of(&books, "Momo"), None, "directly below Audiobooks");
        assert_eq!(series_of(&books, "Loose"), None);
        assert_eq!(
            series_of(&books, "A"),
            None,
            "outside an Audiobooks folder: tags only"
        );
        let key = books.iter().find_map(|b| b.series.clone()).unwrap().key;
        let titles: Vec<_> = series_books(&books, &key)
            .iter()
            .map(|b| b.title.clone())
            .collect();
        assert_eq!(
            titles,
            [
                "001 Der Phantomsee",
                "002 Der Super-Papagei",
                "010 Der Fluch",
                "011 Im Folder"
            ],
            "numbers as numbers; an .m4b alone in its folder belongs to the folder above"
        );
    }

    #[test]
    fn series_tags_group_anywhere_and_order_by_their_part() {
        let mut tracks = vec![
            file("/m/Music/Pratchett/Mort.m4b"),
            file("/m/Music/Pratchett/Equal Rites.m4b"),
            file("/m/Music/Pratchett/Sourcery.m4b"),
            file("/m/Music/Other/Guards! Guards!.m4b"),
        ];
        for (t, part) in tracks.iter_mut().zip(["4", "3/41", "", "8"]) {
            t.series = "Discworld".into();
            t.series_part = part.into();
        }
        tracks[3].series = "DISCWORLD ".into();
        let books = books(&tracks);
        let key = books[0].series.clone().unwrap().key;
        assert!(books
            .iter()
            .all(|b| b.series.as_ref().unwrap().name == "Discworld"));
        let titles: Vec<_> = series_books(&books, &key)
            .iter()
            .map(|b| b.title.clone())
            .collect();
        assert_eq!(
            titles,
            ["Equal Rites", "Mort", "Guards! Guards!", "Sourcery"],
            "case and spaces fold; untagged last"
        );
        assert_eq!(part_of("2.5"), Some(2500));
        assert_eq!(part_of("Book 10"), Some(10_000));
        assert_eq!(part_of("1,5"), Some(1500));
        assert_eq!(part_of("x"), None);
    }

    #[test]
    fn a_book_resumes_near_its_place_whatever_the_clock_says() {
        let mut tracks = vec![file("/m/Audiobooks/B/1.mp3")];
        tracks[0].duration_ms = 3_600_000;
        let book = books(&tracks).remove(0);
        let mut shelf = Shelf::default();
        shelf.record(&book, &tracks, 0, 600_000, 1.0, 1_800_000_000);
        // 1970, 2000, a little back, 2106.
        for now in [0, 946_684_800, 1_790_000_000, 4_300_000_000] {
            let (part, at) = shelf.resume(&book, &tracks, now);
            assert!(part == 0 && (570_000..=600_000).contains(&at), "at {at}");
        }
    }

    #[test]
    fn a_shelf_saved_before_loads_and_its_books_stand_below_one_heard_now() {
        let tracks = [file("/m/Audiobooks/A/1.mp3"), file("/m/Audiobooks/B/1.mp3")];
        let list = books(&tracks);
        let key = serde_json::to_string(&list[0].key).unwrap();
        let saved = format!(
            r#"{{"books":{{{key}:{{"part_path":"/m/Audiobooks/A/1.mp3","part_name":"1.mp3",
                "part_size":0,"position_ms":20000,
                "updated":1800000000,"finished":false,"speed":1.5}}}}}}"#
        );
        let mut shelf: Shelf = serde_json::from_str(&saved).unwrap();
        let old = shelf.books[&list[0].key].clone();
        assert_eq!((old.position_ms, old.speed, old.heard), (20_000, 1.5, 0));
        shelf.record(&list[1], &tracks, 0, 20_000, 1.0, 5);
        assert!(shelf.books[&list[1].key].heard > old.heard);
        // Saved again unmoved: its place among the books stays.
        let heard = shelf.books[&list[1].key].heard;
        shelf.record(&list[1], &tracks, 0, 20_000, 1.0, 9);
        assert_eq!(shelf.books[&list[1].key].heard, heard);
    }
}
