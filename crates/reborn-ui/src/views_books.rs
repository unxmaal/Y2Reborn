//! Audiobooks: the list of books, a book's page with its chapters, and what
//! Now Playing shows while a book plays (chapter, book, author, time left).
use crate::{
    canvas::Canvas,
    components::{self, cover_rounded},
    text::{self, Face},
    theme::{color, WIDTH},
    views_library::pill_row,
    Item, Ui,
};
use reborn_core::{
    books::{self, Book, Listening},
    AppModel, Track,
};
use std::{borrow::Cow, cell::Ref, ops::Deref};

/// The books of a library, with the library they were made from (its
/// address and length).
pub(crate) type BookCache = (crate::LibraryStamp, Vec<Book>);

/// What the Audiobooks rows were made from: the library, every book's
/// progress, how many files' chapters are known and the playing book.
#[derive(PartialEq)]
pub(crate) struct RowsStamp {
    library: crate::LibraryStamp,
    /// The page: all books, or one series (`series_filter`), and whether series group.
    filter: String,
    series: bool,
    shelf: books::Shelf,
    chapters: usize,
    playing: Option<String>,
    podcasts: (u64, bool),
}

/// The Audiobooks rows with what they were made from.
pub(crate) type BookRowsCache = (RowsStamp, Vec<Item>);

/// The chapters of the book page open now, with the library, the book and the number of files whose
/// chapters are known they were made from.
pub(crate) type PageCache = (crate::LibraryStamp, String, usize, Listening);

/// A book page's chapters where they are kept: the playing book's own, or the page's.
enum PageChapters<'a> {
    Playing(&'a Listening),
    Kept(Ref<'a, Listening>),
}
impl Deref for PageChapters<'_> {
    type Target = Listening;
    fn deref(&self) -> &Listening {
        match self {
            Self::Playing(l) => l,
            Self::Kept(l) => l,
        }
    }
}

/// A length for people: "9 h 41 min", "41 min", "40 s".
pub fn length(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => format!("{} s", ms / 1000),
        1..60 => format!("{minutes} min"),
        _ => match minutes % 60 {
            0 => format!("{} h", minutes / 60),
            rest => format!("{} h {rest} min", minutes / 60),
        },
    }
}

impl Ui {
    /// Every book in the library (cached until the library changes).
    pub(crate) fn books(&self, tracks: &[Track]) -> Vec<Book> {
        self.with_books(tracks, <[Book]>::to_vec)
    }
    pub(crate) fn episode_count(&self, tracks: &[Track]) -> usize {
        self.with_books(tracks, |books| {
            books.iter().filter(|b| b.show.is_some()).count()
        })
    }
    pub(crate) fn book(&self, tracks: &[Track], key: &str) -> Option<Book> {
        self.with_books(tracks, |books| books.iter().find(|b| b.key == key).cloned())
    }
    fn with_books<R>(&self, tracks: &[Track], read: impl FnOnce(&[Book]) -> R) -> R {
        let stamp = crate::library_stamp(tracks);
        let mut cache = self.books.borrow_mut();
        let books = match cache.take() {
            Some((seen, books)) if seen == stamp => books,
            _ => books::books(tracks),
        };
        let result = read(&books);
        *cache = Some((stamp, books));
        result
    }

    /// The chapters of `book`'s page, put together once: a book of 1 600 files asked for all of them
    /// several times on each wheel step (Y2Linux #192).
    fn page_chapters<'a>(
        &'a self,
        m: &'a AppModel,
        tracks: &[Track],
        book: &Book,
    ) -> PageChapters<'a> {
        if let Some(playing) = m.book.as_ref().filter(|l| l.key == book.key) {
            return PageChapters::Playing(playing);
        }
        let (library, known) = (crate::library_stamp(tracks), m.library.chapters.len());
        let kept = matches!(&*self.book_page.borrow(), (l, key, n, _)
            if *l == library && *key == book.key && *n == known);
        if !kept {
            let made = listening(m, tracks, book).into_owned();
            *self.book_page.borrow_mut() = (library, book.key.clone(), known, made);
        }
        PageChapters::Kept(Ref::map(self.book_page.borrow(), |page| &page.3))
    }

    /// The Audiobooks rows, built again only when what they show changed; the
    /// playing book's place moves with the sound, so its row is refreshed.
    pub(crate) fn with_book_rows<R>(
        &self,
        m: &AppModel,
        tracks: &[Track],
        read: impl FnOnce(&[Item]) -> R,
    ) -> R {
        let playing = m.book.as_ref().map(|l| l.key.clone());
        let podcasts = (self.podcasts.revision, m.settings.podcasts_delete_played);
        let fresh = matches!(&*self.book_rows.borrow(), Some((s, _))
            if s.library == crate::library_stamp(tracks)
                && s.filter == m.navigation.filter
                && s.series == m.settings.audiobook_series
                && s.shelf == m.library.shelf
                && s.chapters == m.library.chapters.len()
                && s.playing == playing
                && s.podcasts == podcasts);
        if !fresh {
            let stamp = RowsStamp {
                library: crate::library_stamp(tracks),
                filter: m.navigation.filter.clone(),
                series: m.settings.audiobook_series,
                shelf: m.library.shelf.clone(),
                chapters: m.library.chapters.len(),
                playing: playing.clone(),
                podcasts,
            };
            *self.book_rows.borrow_mut() = Some((stamp, book_rows(self, m, tracks)));
        } else if let Some(key) = playing {
            let mut cache = self.book_rows.borrow_mut();
            let wanted = format!("book:{key}");
            let row = cache
                .as_mut()
                .and_then(|(_, rows)| rows.iter_mut().find(|r| r.key == wanted));
            // Every count and window of a frame comes here: the book is read where it is kept,
            // not copied.
            let line = |books: &[Book]| {
                let book = books.iter().find(|b| b.key == key)?;
                Some(status(m, tracks, book))
            };
            if let Some(row) = row {
                if let Some(line) = self.with_books(tracks, line) {
                    row.secondary = line;
                }
            }
        }
        let cache = self.book_rows.borrow();
        read(cache.as_ref().map_or(&[][..], |(_, rows)| rows.as_slice()))
    }
}

/// A book with its chapters as far as they are known (the playing book's
/// own, else from the marks read so far, else one per file). The playing
/// book's are read where they are: its row and page ask on every frame.
pub(crate) fn listening<'a>(m: &'a AppModel, tracks: &[Track], book: &Book) -> Cow<'a, Listening> {
    if let Some(playing) = m.book.as_ref().filter(|l| l.key == book.key) {
        return Cow::Borrowed(playing);
    }
    let parts: Vec<&Track> = book.parts.iter().map(|&i| &tracks[i]).collect();
    let marks: Vec<_> = parts
        .iter()
        .map(|t| m.library.chapters.get(&t.path).cloned().unwrap_or_default())
        .collect();
    let mut l = Listening::new(book, tracks, 1.0);
    l.chapters = books::spans(&parts, &marks);
    Cow::Owned(l)
}

/// Where the listener is in `book`: (part index, position), live for the
/// playing book, else from the shelf; `None` for a new or finished book.
fn place(m: &AppModel, tracks: &[Track], book: &Book) -> Option<(usize, u64)> {
    if let Some((l, part)) = m.book_part().filter(|(l, _)| l.key == book.key) {
        return (!l.parts.is_empty()).then_some((part, m.position_ms));
    }
    let (_, p) = m.library.shelf.find(book, tracks)?;
    if p.finished {
        return None;
    }
    let part = book.parts.iter().position(|&i| {
        tracks[i].path == p.part_path
            || (tracks[i].filename == p.part_name && tracks[i].size == p.part_size)
    })?;
    Some((part, p.position_ms))
}

fn finished(m: &AppModel, tracks: &[Track], book: &Book) -> bool {
    m.library
        .shelf
        .find(book, tracks)
        .is_some_and(|(_, p)| p.finished)
}

/// "Chapter 3 of 12 · 45 %", "Finished", or the author and the length.
pub(crate) fn status(m: &AppModel, tracks: &[Track], book: &Book) -> String {
    if finished(m, tracks, book) {
        return FINISHED.into();
    }
    place_line(book, &listening(m, tracks, book), place(m, tracks, book))
}

/// What `status` says of a book not finished: where the listener is in its
/// chapters `l`, else its author and length.
fn place_line(book: &Book, l: &Listening, at: Option<(usize, u64)>) -> String {
    if book.show.is_some() {
        let progress = at.and_then(|(part, position)| l.progress(part, position));
        return match progress.filter(|(_, total)| *total > 0) {
            Some((done, total)) => format!("{} left", length(total.saturating_sub(done))),
            None if at.is_some() => "Started".into(),
            None if book.duration_ms > 0 => length(book.duration_ms),
            None => String::new(),
        };
    }
    match at {
        Some((part, position)) => {
            let chapter = l.chapter_at(part, position).map_or(1, |c| c + 1);
            let mut s = format!("Chapter {chapter} of {}", l.chapters.len());
            if let Some((done, total)) = l.progress(part, position).filter(|(_, t)| *t > 0) {
                s += &format!(" · {} %", done * 100 / total);
            }
            s
        }
        None => [
            book.author.clone(),
            if book.duration_ms > 0 {
                length(book.duration_ms)
            } else {
                components::count(l.chapters.len(), "chapter", "chapters")
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · "),
    }
}

/// The line under the author on the book's own page: where the listener is and what is left, or
/// the length and the chapters of a new one.
fn page_line(book: &Book, l: &Listening, at: Option<(usize, u64)>, is_finished: bool) -> String {
    let mut line = match at {
        _ if is_finished => FINISHED.into(),
        None => {
            let parts = match listed(l) {
                0 => String::new(),
                count => components::count(count, "chapter", "chapters"),
            };
            let time = (book.duration_ms > 0).then(|| length(book.duration_ms));
            let said = time.into_iter().chain(Some(parts));
            said.filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        }
        _ => place_line(book, l, at),
    };
    if let Some((done, total)) = at
        .and_then(|(part, pos)| l.progress(part, pos))
        .filter(|(d, t)| *t > *d && book.show.is_none())
    {
        line += &format!(" · {} left", length(total - done));
    }
    line
}

/// The book's page for a skin's `page` layout: its title, and the author and that line. The rows
/// come from `page_window`.
pub(crate) fn skin_page(ui: &Ui, m: &AppModel, tracks: &[Track]) -> crate::pages::Page {
    let Some(book) = ui.book(tracks, &m.navigation.filter) else {
        return crate::pages::Page::hero("This book is not available", "");
    };
    let l = ui.page_chapters(m, tracks, &book);
    let at = place(m, tracks, &book);
    let line = page_line(&book, &l, at, finished(m, tracks, &book));
    let body: Vec<_> = [book.author.clone(), line]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    crate::pages::Page::hero(book.title.clone(), body.join("\n"))
}

/// What a finished book's line says.
const FINISHED: &str = "Finished";

/// The prefix of a series' row key and of its page's filter.
pub(crate) const SERIES: &str = "series:";

/// A series' row key and its page's filter: the key, then its name for the
/// page's title.
fn series_filter(s: &books::Series) -> String {
    format!("{SERIES}{}\u{1f}{}", s.key, s.name)
}

/// The series a filter opens: (key, name).
pub(crate) fn parse_series(filter: &str) -> Option<(&str, &str)> {
    filter.strip_prefix(SERIES)?.split_once('\u{1f}')
}

/// The filter of the list of shows.
pub(crate) const PODCASTS: &str = "podcasts";
/// A show's row and page are a series' with this before the key: an older Reborn that reads a
/// session saved there knows the form and shows an empty page.
const SHOW: &str = "show:";

/// The show whose page this filter opens.
pub(crate) fn show_key(filter: &str) -> Option<&str> {
    parse_series(filter)?.0.strip_prefix(SHOW)
}
fn show_item(key: &str, name: &str) -> Item {
    Item::new(name, format!("{SERIES}{SHOW}{key}\u{1f}{name}"))
}

/// The shows A to Z, each with its new episodes and all of them, then what can be done.
fn show_rows(ui: &Ui, m: &AppModel, tracks: &[Track], all: &[Book]) -> Vec<Item> {
    let mut shows: std::collections::BTreeMap<&str, (Item, usize, usize)> = Default::default();
    for b in all {
        let Some(show) = &b.show else { continue };
        let (item, new, count) = shows
            .entry(&show.key)
            .or_insert_with(|| (show_item(&show.key, &show.name), 0, 0));
        item.art = item.art.or(b.art);
        *new += usize::from(standing(m, tracks, b).0 == 1);
        *count += 1;
    }
    let here = all.iter().filter(|b| b.show.is_some());
    let here = here.map(|b| tracks[b.parts[0]].path.as_path()).collect();
    for show in &ui.podcasts.shows {
        let entry = shows.entry(&show.key);
        let (_, _, count) = entry.or_insert_with(|| (show_item(&show.key, &show.name), 0, 0));
        *count += ui.podcasts.elsewhere(&show.key, &here);
    }
    let row = |(mut item, new, count): (Item, usize, usize)| {
        item.secondary = components::count(count, "episode", "episodes");
        if new > 0 {
            item.secondary = format!("{new} new · {}", item.secondary);
        }
        item
    };
    let rows = shows.into_values().map(row);
    rows.chain(ui.podcasts.actions(m)).collect()
}

/// Its place among the last heard and the date of that, the newest first.
type Recent = std::cmp::Reverse<(u64, i64)>;

/// Where a book stands: 0 in progress (and its place among the last heard), 1 new, 2 finished.
fn standing(m: &AppModel, tracks: &[Track], b: &Book) -> (u8, (u64, i64)) {
    let saved = m.library.shelf.find(b, tracks).map(|(_, p)| p.clone());
    let playing = m.book.as_ref().is_some_and(|l| l.key == b.key);
    match saved {
        _ if playing => (0, (u64::MAX, 0)),
        Some(p) if p.finished => (2, (0, 0)),
        Some(p) => (0, (p.heard, p.updated)),
        None => (1, (0, 0)),
    }
}

fn book_item(m: &AppModel, tracks: &[Track], b: &Book) -> Item {
    let mut item =
        Item::new(b.title.clone(), format!("book:{}", b.key)).with_secondary(status(m, tracks, b));
    item.art = b.art;
    item
}

/// Audiobooks: books in progress first (the last listened first), then the
/// new ones A to Z, finished books last. A series (Y2Linux #144) is one row,
/// standing where its most recently heard (else its first new) book would;
/// its page lists its books in series order.
pub(crate) fn book_rows(ui: &Ui, m: &AppModel, tracks: &[Track]) -> Vec<Item> {
    let all = ui.books(tracks);
    if m.navigation.filter == PODCASTS {
        return show_rows(ui, m, tracks, &all);
    }
    if let Some(rows) = crate::podcasts::question_page(&m.navigation.filter) {
        return rows;
    }
    if let Some((key, _)) = parse_series(&m.navigation.filter) {
        if let Some(show) = key.strip_prefix(SHOW) {
            let list = books::episodes(tracks, &all, show);
            let here = list.into_iter().map(|b| {
                let file = &tracks[b.parts[0]];
                (book_item(m, tracks, b), file.path.as_path(), file.mtime)
            });
            return ui.podcasts.episodes(show, here.collect());
        }
        return books::series_books(&all, key)
            .into_iter()
            .map(|b| book_item(m, tracks, b))
            .collect();
    }
    let grouped = m.settings.audiobook_series;
    let mut rows: Vec<((u8, Recent, String), Item)> = vec![];
    let mut series: std::collections::HashMap<&str, usize> = Default::default();
    for b in all.iter().filter(|b| b.show.is_none()) {
        let (group, recent) = standing(m, tracks, b);
        let order = (group, std::cmp::Reverse(recent), String::new());
        match b.series.as_ref().filter(|_| grouped) {
            Some(s) => match series.get(s.key.as_str()) {
                Some(&at) => rows[at].0 = rows[at].0.clone().min(order),
                None => {
                    series.insert(&s.key, rows.len());
                    rows.push((order, Item::new(s.name.clone(), series_filter(s))));
                }
            },
            None => rows.push((order, book_item(m, tracks, b))),
        }
    }
    for (key, &at) in &series {
        let members = books::series_books(&all, key);
        let item = &mut rows[at].1;
        item.art = members.iter().find_map(|b| b.art);
        let author = members
            .iter()
            .map(|b| b.author.as_str())
            .try_fold(None, |seen: Option<&str>, a| match seen {
                Some(s) if s != a => Err(()),
                _ => Ok(Some(a)),
            })
            .ok()
            .flatten()
            .filter(|a| !a.is_empty());
        item.secondary = [
            Some(components::count(members.len(), "book", "books")),
            author.map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    }
    // A new series stands among the new books A to Z by its name.
    for (order, item) in &mut rows {
        if order.0 == 1 {
            order.2 = reborn_core::sort::fold(&item.label);
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter().map(|(_, item)| item).collect()
}

/// A book's page: Continue (or Play) and Start Over, then its chapters.
pub(crate) fn page_rows(ui: &Ui, m: &AppModel, tracks: &[Track]) -> Vec<Item> {
    page_window(ui, m, tracks, 0, usize::MAX)
}

/// The chapters a page lists: none for an episode that is one chapter, itself.
fn listed(l: &Listening) -> usize {
    match l.chapters.len() {
        1 if l.key.starts_with(books::EPISODE) => 0,
        count => count,
    }
}

/// How many rows the page has.
pub(crate) fn page_len(ui: &Ui, m: &AppModel, tracks: &[Track]) -> usize {
    ui.book(tracks, &m.navigation.filter).map_or(0, |book| {
        page_buttons(ui, m, tracks, &book).len() + listed(&ui.page_chapters(m, tracks, &book))
    })
}

/// Up to `count` of the page's rows from row `offset`: only these are made.
pub(crate) fn page_window(
    ui: &Ui,
    m: &AppModel,
    tracks: &[Track],
    offset: usize,
    count: usize,
) -> Vec<Item> {
    let Some(book) = ui.book(tracks, &m.navigation.filter) else {
        return vec![];
    };
    let buttons = page_buttons(ui, m, tracks, &book);
    let l = ui.page_chapters(m, tracks, &book);
    let end = (buttons.len() + listed(&l)).min(offset.saturating_add(count));
    (offset..end)
        .filter_map(|row| match row.checked_sub(buttons.len()) {
            Some(chapter) => chapter_row(&l, chapter),
            None => buttons.get(row).cloned(),
        })
        .collect()
}

fn page_buttons(ui: &Ui, m: &AppModel, tracks: &[Track], book: &Book) -> Vec<Item> {
    let mut rows = buttons(place(m, tracks, book).is_some(), finished(m, tracks, book));
    rows.extend(delete_button(ui, tracks, book));
    rows
}
/// For an episode the player downloaded itself.
fn delete_button(ui: &Ui, tracks: &[Track], book: &Book) -> Option<Item> {
    let own = book.show.is_some() && ui.podcasts.owns(&tracks[book.parts[0]].path);
    own.then(|| Item::new("Delete", "podcast_delete"))
}

/// The buttons above a book's chapters: Continue (or Play), and Start Over
/// once it is begun or finished.
fn buttons(started: bool, finished: bool) -> Vec<Item> {
    let mut rows = vec![if started {
        Item::new("Continue", "book_resume")
    } else {
        Item::new("Play", "book_resume")
    }];
    if started || finished {
        rows.push(Item::new("Start Over", "book_restart"));
    }
    rows
}

/// Chapter `n` of a book's page: its title and length.
fn chapter_row(l: &Listening, n: usize) -> Option<Item> {
    let chapter = l.chapters.get(n)?;
    let (_, ms) = l.chapter_span(n).unwrap_or((0, 0));
    Some(
        Item::new(chapter.title.clone(), format!("chapter:{n}")).with_secondary(if ms > 0 {
            components::time(ms)
        } else {
            String::new()
        }),
    )
}

/// The book page, drawn like an album page: cover, title, author, where
/// the listener is, the buttons, then the chapters (the current one in the
/// accent colour).
pub(crate) fn book_page(
    c: &mut Canvas,
    ui: &Ui,
    m: &AppModel,
    tracks: &[Track],
    interactive: bool,
) {
    let accent = ui.accent();
    let title = crate::screens::screen_title(m);
    components::status_bar(c, ui, m, &title, true);
    let Some(book) = ui.book(tracks, &m.navigation.filter) else {
        c.text_center(
            240.,
            180.,
            "This book is not available",
            Face::R15,
            color::MUTED,
        );
        return;
    };
    // Where the listener is, worked out once for the frame; rows are made
    // only for the chapters in view (a book may have hundreds).
    let at = place(m, tracks, &book);
    let is_finished = finished(m, tracks, &book);
    let l = ui.page_chapters(m, tracks, &book);
    let mut buttons = buttons(at.is_some(), is_finished);
    buttons.extend(delete_button(ui, tracks, &book));
    let pills = buttons.len();
    let count = pills + listed(&l);
    let focus = m.navigation.focus.min(count.saturating_sub(1));
    // The header stays; only the chapters under it scroll (8.37).
    let first = components::header_list_first(focus, pills, count, m.navigation.scroll);
    let current = at.and_then(|(part, pos)| l.chapter_at(part, pos));
    let range = components::header_list_rows(ui, first, pills, count);
    let rows_at = c.draw.len();
    for index in range {
        let chapter = index - pills;
        let Some(row) = chapter_row(&l, chapter) else {
            break;
        };
        let y = components::header_list_y(index, pills, first);
        let selected = interactive && index == focus;
        if selected {
            components::focus_row(c, 10., y + 1., WIDTH - 20., 50.);
        }
        c.text_mid_center(
            34.,
            y + 26.,
            &(chapter + 1).to_string(),
            Face::R11,
            if selected { color::TEXT } else { color::DIM },
        );
        let face = if selected { Face::S15 } else { Face::R15 };
        let tint = if current == Some(chapter) {
            accent
        } else {
            color::TEXT
        };
        let tail = text::width(Face::R11, &row.secondary) + 20.;
        c.text_mid(58., y + 26., 360. - tail, &row.label, face, tint);
        c.text_mid_right(
            WIDTH - 28.,
            y + 26.,
            &row.secondary,
            Face::R11,
            if selected { color::TEXT } else { color::DIM },
        );
    }
    components::header_list_motion(c, rows_at, first, count - pills, accent);
    // The header over the list: a chapter gliding up passes under it.
    c.rect(0., 38., WIDTH, components::PAGE_LIST_TOP - 38., color::BG);
    {
        let art = book.art.and_then(|i| tracks.get(i).map(|t| (i, t)));
        match book.parts.first().and_then(|&i| tracks.get(i)) {
            Some(t) if art.is_none() && ui.skin_no_cover(None).is_none() => {
                components::placeholder_of(c, 24., 44., 104., 9., components::art_key(t), Some(t));
            }
            _ => cover_rounded(c, ui, art, 24., 44., 104., 9.),
        }
        c.text_mid(144., 72., 316., &book.title, Face::S25, color::TEXT);
        c.text_mid(144., 98., 310., &book.author, Face::R15, color::TEXT);
        let line = page_line(&book, &l, at, is_finished);
        c.text_mid(144., 119., 310., &line, Face::R11, color::MUTED);
        let labels: Vec<(&str, bool)> = buttons
            .iter()
            .enumerate()
            .map(|(i, r)| (r.label.as_str(), focus == i))
            .collect();
        pill_row(c, 144., 134., &labels, interactive);
    }
}

/// What Now Playing shows for a book: chapter title, book, author, the
/// chapter's start and length, and the book's place and length.
pub(crate) struct BookNow {
    pub chapter: String,
    pub book: String,
    pub author: String,
    pub chapter_start: u64,
    pub chapter_ms: u64,
    pub done_ms: u64,
    pub total_ms: u64,
    pub speed: f32,
    /// The chapter's number (from 0) and how many the book has.
    pub index: usize,
    pub count: usize,
}
impl BookNow {
    /// Where in the chapter `position_ms` (of the part) is.
    pub fn elapsed(&self, position_ms: u64) -> u64 {
        position_ms
            .saturating_sub(self.chapter_start)
            .min(self.chapter_ms)
    }
    /// "23 % · 16 h 7 min left" (empty while the book's length is unknown).
    pub fn left(&self) -> String {
        (self.done_ms * 100)
            .checked_div(self.total_ms)
            .map(|percent| {
                format!(
                    "{percent} % · {} left",
                    length(self.total_ms.saturating_sub(self.done_ms))
                )
            })
            .unwrap_or_default()
    }
}
pub(crate) fn now(m: &AppModel) -> Option<BookNow> {
    let (l, part) = m.book_part()?;
    let at = l.chapter_at(part, m.position_ms)?;
    let (start, ms) = l.chapter_span(at)?;
    let (done, total) = l.progress(part, m.position_ms).unwrap_or((0, 0));
    Some(BookNow {
        chapter: l.chapters[at].title.clone(),
        // An episode's one chapter has its title already.
        book: match listed(l) {
            0 => String::new(),
            _ => l.title.clone(),
        },
        author: l.author.clone(),
        chapter_start: start,
        chapter_ms: ms,
        done_ms: done,
        total_ms: total,
        speed: l.speed,
        index: at,
        count: l.chapters.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_read_as_hours_and_minutes() {
        assert_eq!(length(40_000), "40 s");
        assert_eq!(length(41 * 60_000), "41 min");
        assert_eq!(length(9 * 3_600_000 + 41 * 60_000), "9 h 41 min");
        assert_eq!(length(2 * 3_600_000), "2 h");
    }

    #[test]
    fn the_book_heard_last_stands_first_after_the_clock_was_set_back() {
        let tracks: Vec<Track> = ["Alpha", "Beta", "Gamma"]
            .iter()
            .map(|name| Track {
                path: format!("/sd/Audiobooks/{name}/01.mp3").into(),
                album: (*name).into(),
                duration_ms: 3_600_000,
                online: true,
                book: true,
                ..Default::default()
            })
            .collect();
        let list = books::books(&tracks);
        let mut m = AppModel::default();
        // Alpha while the date was a month ahead, then Beta with the right one.
        for (book, now) in [(0, 1_802_600_000), (1, 1_800_000_000)] {
            let shelf = &mut m.library.shelf;
            shelf.record(&list[book], &tracks, 0, 600_000, 1., now);
        }
        let first = |m: &AppModel| book_rows(&Ui::default(), m, &tracks)[0].label.clone();
        assert_eq!(first(&m), "Beta");
        // Places saved by the version before: by date, as then.
        for place in m.library.shelf.books.values_mut() {
            place.heard = 0;
        }
        assert_eq!(first(&m), "Alpha");
    }
}
