//! Photos (y2r-qnwh.16): the albums, an album's grid, one photo and the slideshow. They are filters
//! of Videos, so an older Reborn that finds one in the saved session shows its films. The app lists
//! the albums and decodes; it does so only while a page of these is the last thing drawn.
use crate::{
    canvas::{Canvas, Icon},
    components,
    text::{self, Face},
    theme::{color, HEIGHT, WIDTH},
    views_library, Item, Ui,
};
use reborn_core::{
    photos::{Album, Photo},
    platform::LowBattery,
    Action, AppModel, Effect, Screen, Track,
};
use reborn_graphics::{Quad, Tex};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

/// The page of all albums, and Home's key for it.
pub const PHOTOS: &str = "photos";
const GRID: &str = "photos:";
const ONE: &str = "photo:";
const ALBUM_ROW: &str = "photo_album:";

const COLUMNS: usize = 5;
const LINES: usize = 3;
const PAGE: usize = COLUMNS * LINES;
const CELL: f32 = 86.;
const GAP: f32 = 5.;
const LEFT: f32 = 8.;
const FRAME: f32 = 3.;
const TOP: f32 = 50.;
const BLACK: u32 = 0x0000_00FF;

const CAPTION: Duration = Duration::from_millis(2500);
pub const SECONDS: [u8; 3] = [5, 10, 20];
/// Without a button the slideshow ends, and the screen goes off as it would.
const SHOW_LASTS: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Card {
    #[default]
    Out,
    In,
    /// The computer has it.
    Lent,
}

/// The photo the renderer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub key: u64,
    pub width: u32,
    pub height: u32,
}

struct Show {
    ends: Instant,
    /// When the photo now on the screen came.
    since: Option<(u64, Instant)>,
    /// Photos in a row that could not be shown.
    failed: usize,
}

/// The page, the changes of the albums and the card.
type Made = (String, u64, Card);

#[derive(Default)]
pub struct Photos {
    /// There are some, or were since the start: Home has the place.
    pub any: bool,
    pub card: Card,
    pub shown: Option<Shown>,
    albums: Option<Vec<Album>>,
    /// The card had albums since the start.
    card_had: bool,
    failed: HashMap<u64, &'static str>,
    drawn: Cell<bool>,
    wanted: RefCell<Vec<usize>>,
    caption_until: Option<Instant>,
    show: Option<Show>,
    /// The page's rows and what they were made of, for a list of thousands.
    items: RefCell<Option<(Made, Vec<Item>)>>,
    changes: u64,
    /// The time per photo was changed and is not saved yet.
    pub unsaved: bool,
}

/// What the app has to read for the page on the screen.
#[derive(Debug, Default, PartialEq)]
pub struct Wanted {
    pub photo: Option<(u64, PathBuf)>,
    pub next: Option<(u64, PathBuf)>,
    pub thumbs: Vec<(u64, PathBuf)>,
}

enum Page<'a> {
    Albums,
    Grid(&'a str),
    One(&'a str),
}

fn page(m: &AppModel) -> Option<Page<'_>> {
    if m.screen != Screen::Videos {
        return None;
    }
    let filter = m.navigation.filter.as_str();
    (filter == PHOTOS)
        .then_some(Page::Albums)
        .or_else(|| filter.strip_prefix(GRID).map(Page::Grid))
        .or_else(|| filter.strip_prefix(ONE).map(Page::One))
}
pub(crate) fn here(m: &AppModel) -> bool {
    page(m).is_some()
}
pub(crate) fn grid_here(m: &AppModel) -> bool {
    matches!(page(m), Some(Page::Grid(_)))
}
/// Reborn draws it, whatever the skin; an album that is gone is a skin's empty page.
pub(crate) fn own_page(ui: &Ui, m: &AppModel) -> bool {
    (grid_here(m) || one_here(m)) && ui.photos.count(m) > 0
}
/// One photo on black, the same in every look.
pub(crate) fn one_here(m: &AppModel) -> bool {
    matches!(page(m), Some(Page::One(_)))
}
pub fn shows_one(m: &AppModel) -> bool {
    one_here(m)
}

/// Why no slideshow may run: it would hold the screen on against what protects the battery.
fn refused(m: &AppModel) -> Option<&'static str> {
    if m.platform.battery.level != LowBattery::Normal {
        return Some("The battery is low. No slideshow until it is charged.");
    }
    m.battery_saver_active()
        .then_some("Battery Saver is on. No slideshow while it is.")
}

impl Photos {
    fn album(&self, key: &str) -> Option<&Album> {
        self.albums.as_ref()?.iter().find(|a| a.key == key)
    }
    fn open<'a>(&'a self, m: &AppModel) -> Option<&'a Album> {
        match page(m)? {
            Page::Albums => None,
            Page::Grid(key) | Page::One(key) => self.album(key),
        }
    }
    fn at<'a>(&'a self, m: &AppModel) -> Option<&'a Photo> {
        self.open(m)?.photos.get(m.navigation.focus)
    }
    pub fn listed(&self) -> bool {
        self.albums.is_some()
    }
    pub fn found(&mut self, albums: Vec<Album>) {
        self.any |= !albums.is_empty();
        self.card_had |= albums.iter().any(|a| a.card);
        self.failed.clear();
        self.changes += 1;
        self.albums = Some(albums);
    }
    /// The card is out or lent: what was on it is not asked for again.
    pub fn card_gone(&mut self) {
        let albums = self.albums.as_mut();
        if let Some(albums) = albums.filter(|all| all.iter().any(|a| a.card)) {
            albums.retain(|a| !a.card);
            self.changes += 1;
        }
    }
    pub fn failed(&mut self, key: u64, why: &'static str) {
        self.failed.insert(key, why);
    }
    /// A page of these was the last thing drawn: not while an app has the screen.
    pub fn drawn(&self) -> bool {
        self.drawn.get()
    }
    /// Every way of drawing begins with it.
    pub(crate) fn not_drawn(&self) {
        self.drawn.set(false);
        self.wanted.borrow_mut().clear();
    }
    pub(crate) fn draws(&self, m: &AppModel) {
        self.drawn.set(here(m));
    }
    pub fn slideshow(&self) -> bool {
        self.show.is_some()
    }

    fn rows(&self) -> Vec<Item> {
        let both = |card: bool| self.albums.iter().flatten().any(|a| a.card == card);
        let both = both(true) && both(false);
        let mut rows: Vec<Item> = self
            .albums
            .iter()
            .flatten()
            .map(|a| {
                let count = components::count(a.photos.len(), "photo", "photos");
                let place = if both && a.card { " · SD card" } else { "" };
                Item::new(&a.name, format!("{ALBUM_ROW}{}", a.key))
                    .with_secondary(format!("{count}{place}"))
            })
            .collect();
        let gone = match self.card {
            Card::Lent => Some("With the computer"),
            Card::Out if self.card_had => Some("Not in the player"),
            _ => None,
        };
        if let Some(gone) = gone.filter(|_| !rows.is_empty()) {
            let mut row = Item::new("SD Card", "photo_card").with_secondary(gone);
            row.enabled = false;
            rows.push(row);
        }
        rows
    }

    pub(crate) fn count(&self, m: &AppModel) -> usize {
        match page(m) {
            Some(Page::Albums) => self.with_items(m, <[Item]>::len),
            _ => self.open(m).map_or(0, |a| a.photos.len()),
        }
    }
    pub(crate) fn with_items<R>(&self, m: &AppModel, read: impl FnOnce(&[Item]) -> R) -> R {
        let made = (m.navigation.filter.clone(), self.changes, self.card);
        let mut items = self.items.borrow_mut();
        if items.as_ref().is_none_or(|(of, _)| *of != made) {
            let photos = self.open(m).map(|a| a.photos.iter().enumerate());
            let photos = photos.into_iter().flatten();
            let rows = match page(m) {
                Some(Page::Albums) => self.rows(),
                _ => photos
                    .map(|(i, p)| Item::new(&p.name, format!("{ONE}{i}")))
                    .collect(),
            };
            *items = Some((made, rows));
        }
        read(items.as_ref().map_or(&[], |(_, rows)| rows))
    }

    /// Heading and explanation where there is nothing to show.
    pub(crate) fn empty_copy(&self, m: &AppModel) -> (&'static str, &'static str) {
        if !self.listed() {
            return ("Looking for Photos…", "");
        }
        match (self.card, page(m)) {
            (Card::Lent, _) => (
                "The Computer Has the SD Card",
                "Eject the card on the computer to see its photos here.",
            ),
            (Card::Out, _) if self.card_had => (
                "The SD Card Is Out",
                "These photos are on the card. Put it back to see them.",
            ),
            (_, Some(Page::Albums)) => (
                "No Photos Yet",
                "Copy pictures into a folder named Photos, in Internal Storage or on the SD card.",
            ),
            _ => ("This Album Is Gone", "Press Back to see the others."),
        }
    }
}

impl Ui {
    pub(crate) fn select_photos(&mut self, m: &mut AppModel, key: &str) -> bool {
        if key == PHOTOS {
            Self::go(m, Screen::Videos, PHOTOS);
        } else if let Some(album) = key.strip_prefix(ALBUM_ROW) {
            Self::go(m, Screen::Videos, format!("{GRID}{album}"));
        } else {
            return false;
        }
        true
    }

    /// The wheel and Select on a grid and on a photo.
    pub(crate) fn photos_action(&mut self, m: &mut AppModel, action: Action) -> Option<Effect> {
        let one = one_here(m);
        if !(one || grid_here(m)) || !self.page_takes_keys(m) {
            return None;
        }
        let step = match action {
            // One photo at a time: each is read from the storage.
            Action::WheelClockwise(_) if one => 1,
            Action::WheelCounterClockwise(_) if one => -1,
            Action::WheelClockwise(n) => i64::from(n.max(1)),
            Action::WheelCounterClockwise(n) => -i64::from(n.max(1)),
            Action::NavigateDown => 1,
            Action::NavigateUp => -1,
            Action::Select if self.photos.count(m) == 0 => return Some(Effect::None),
            Action::Select if one => {
                self.switch_show(m);
                return Some(Effect::None);
            }
            Action::Select => {
                self.open_photo(m);
                return Some(Effect::None);
            }
            _ => return None,
        };
        let last = self.photos.count(m).saturating_sub(1) as i64;
        let to = (m.navigation.focus as i64 + step).clamp(0, last) as usize;
        self.go_to_photo(m, to);
        if one {
            self.photos.caption_until = Some(Instant::now() + CAPTION);
            if let Some(show) = &mut self.photos.show {
                show.ends = Instant::now() + SHOW_LASTS;
            }
        }
        Some(Effect::None)
    }

    /// The grid behind a photo follows it, so Back returns to where one is.
    fn go_to_photo(&self, m: &mut AppModel, to: usize) {
        m.navigation.focus = to;
        m.navigation.scroll = scroll(m.navigation.scroll, to);
        if !one_here(m) {
            return;
        }
        let nav = &mut m.navigation;
        let album = nav.filter.strip_prefix(ONE).unwrap_or_default();
        if let Some(grid) = nav.history.last_mut() {
            if grid.screen == Screen::Videos && grid.filter.strip_prefix(GRID) == Some(album) {
                (grid.focus, grid.scroll) = (to, scroll(grid.scroll, to));
            }
        }
    }

    /// As when an app draws the frame.
    pub fn no_page_drawn(&self) {
        self.nothing_moves_until(|| ());
    }

    /// The first photos were found; the row chosen on Home stays chosen.
    pub fn photos_on_home(&mut self, m: &mut AppModel, tracks: &[Track]) {
        let home = m.screen == Screen::Home;
        let row = |ui: &Self, m: &AppModel| ui.row_at(m, tracks, m.navigation.focus);
        let before = row(self, m).filter(|_| home).map(|r| r.key);
        self.photos.any = true;
        let rows = self.rows(m, tracks);
        if let Some(at) = before.and_then(|key| rows.iter().position(|r| r.key == key)) {
            m.navigation.focus = at;
        }
    }

    fn open_photo(&mut self, m: &mut AppModel) {
        let Some(Page::Grid(album)) = page(m) else {
            return;
        };
        let (focus, filter) = (m.navigation.focus, format!("{ONE}{album}"));
        Self::go(m, Screen::Videos, filter);
        self.go_to_photo(m, focus);
        self.photos.caption_until = Some(Instant::now() + CAPTION);
    }

    fn switch_show(&mut self, m: &AppModel) {
        if self.photos.show.take().is_some() {
            self.photos.caption_until = Some(Instant::now() + CAPTION);
        } else if let Some(why) = refused(m) {
            self.flash(why);
        } else {
            self.photos.caption_until = None;
            self.photos.show = Some(Show {
                ends: Instant::now() + SHOW_LASTS,
                since: None,
                failed: 0,
            });
        }
    }

    pub(crate) fn photo_menu_rows(&self, m: &AppModel) -> Vec<Item> {
        if self.photos.count(m) == 0 {
            return vec![];
        }
        let label = match self.photos.slideshow() {
            true => "Stop Slideshow",
            false => "Start Slideshow",
        };
        vec![
            Item::new(label, "photo_show"),
            Item::new("Time per Photo", "photo_seconds")
                .with_secondary(format!("{} s", m.settings.photo_seconds)),
        ]
    }

    pub(crate) fn photo_menu(&mut self, m: &mut AppModel, key: &str) -> Option<Effect> {
        match key {
            "photo_seconds" => {
                let now = m.settings.photo_seconds;
                let next = SECONDS.into_iter().find(|s| *s > now);
                m.settings.photo_seconds = next.unwrap_or(SECONDS[0]);
                self.photos.unsaved = true;
            }
            "photo_show" => {
                let row = m.navigation.context_key.clone().unwrap_or_default();
                Self::close_modal(m);
                if refused(m).is_none() && self.select_photos(m, &row) {
                    self.go_to_photo(m, 0);
                }
                if refused(m).is_none() {
                    self.open_photo(m);
                }
                self.switch_show(m);
            }
            _ => return None,
        }
        Some(Effect::None)
    }

    /// The slideshow goes on and a caption goes; whether something changed.
    pub fn photos_tick(&mut self, m: &mut AppModel, now: Instant) -> bool {
        let mut changed = false;
        if self.photos.caption_until.is_some_and(|until| now >= until) {
            self.photos.caption_until = None;
            changed = true;
        }
        if self.photos.show.is_none() {
            return changed;
        }
        if !one_here(m) || m.screen_off || self.photos.count(m) == 0 {
            self.photos.show = None;
            return true;
        }
        if let Some(why) = refused(m) {
            self.photos.show = None;
            self.flash(why);
            return true;
        }
        let (count, at) = (self.photos.count(m), self.photos.at(m).map(|p| p.key));
        let failed = at.is_some_and(|key| self.photos.failed.contains_key(&key));
        let there = at.filter(|key| self.photos.shown.is_some_and(|s| s.key == *key));
        let free = self.page_takes_keys(m);
        let stays = Duration::from_secs(m.settings.photo_seconds.max(1).into());
        let Some(show) = &mut self.photos.show else {
            return changed;
        };
        if now >= show.ends || show.failed >= count {
            self.photos.show = None;
            return true;
        }
        if let Some(key) = there {
            // A question over the photo holds it.
            if !free || show.since.is_none_or(|(of, _)| of != key) {
                show.since = Some((key, now));
            }
            show.failed = 0;
        }
        let over = |(of, at): (u64, Instant)| Some(of) == there && now >= at + stays;
        if !free || !(failed || show.since.is_some_and(over)) {
            return changed;
        }
        show.failed += usize::from(failed);
        self.go_to_photo(m, (m.navigation.focus + 1) % count);
        true
    }

    /// The page's photo first, then the grid's page, then what is likely next.
    pub fn photos_wanted(&self, m: &AppModel) -> Wanted {
        let Some(album) = self.photos.open(m) else {
            return Wanted::default();
        };
        let ask = |i: usize| {
            let photo = album.photos.get(i)?;
            let known = self.photos.failed.contains_key(&photo.key);
            (!known).then(|| (photo.key, photo.path.clone()))
        };
        if one_here(m) {
            let at = m.navigation.focus;
            let next = (at + 1) % album.photos.len().max(1);
            return Wanted {
                photo: ask(at),
                next: ask(next).filter(|_| next != at),
                thumbs: vec![],
            };
        }
        let wanted = self.photos.wanted.borrow();
        Wanted {
            thumbs: wanted.iter().filter_map(|i| ask(*i)).collect(),
            ..Wanted::default()
        }
    }
}

/// The first photo of the grid's window: whole lines, the focused one among them.
fn scroll(scroll: usize, focus: usize) -> usize {
    let (line, first) = (focus / COLUMNS, scroll / COLUMNS);
    first.min(line).max((line + 1).saturating_sub(LINES)) * COLUMNS
}

pub(crate) fn draw(c: &mut Canvas, ui: &Ui, m: &AppModel, interactive: bool) {
    match page(m) {
        Some(Page::Grid(_)) => {
            components::status_bar(c, ui, m, &title(ui, m), true);
            grid(c, ui, m, interactive);
        }
        Some(Page::One(_)) => one(c, ui, m),
        _ => views_library::folder_list(c, ui, m, &[], interactive),
    }
}

pub(crate) fn title(ui: &Ui, m: &AppModel) -> String {
    let album = ui.photos.open(m);
    album.map_or_else(|| "Photos".into(), |a| a.name.clone())
}

/// Below the title, which a skin draws itself.
pub(crate) fn grid(c: &mut Canvas, ui: &Ui, m: &AppModel, interactive: bool) {
    let Some(album) = ui.photos.open(m) else {
        return views_library::empty(c, ui, m, interactive);
    };
    let count = album.photos.len();
    let focus = m.navigation.focus.min(count.saturating_sub(1));
    let first = scroll(m.navigation.scroll, focus);
    let left = LEFT;
    ui.photos.wanted.borrow_mut().extend(
        (first..(first + 2 * PAGE).min(count)).filter(|i| !ui.thumb_resident(album.photos[*i].key)),
    );
    let place = |i: usize| {
        let (column, line) = ((i - first) % COLUMNS, (i - first) / COLUMNS);
        let step = CELL + GAP;
        (left + column as f32 * step, TOP + line as f32 * step)
    };
    for (i, photo) in album.photos.iter().enumerate().skip(first).take(PAGE) {
        if i != focus {
            let (x, y) = place(i);
            thumb(c, ui, photo, x, y, CELL);
        }
    }
    // Over its neighbours.
    if let Some(photo) = album.photos.get(focus) {
        let (x, y) = place(focus);
        // Larger, its frame included, and never over the grid's own edges.
        let size = CELL + 8.;
        let inside = |at: f32, from: f32, cells: usize| {
            let end = from + cells as f32 * (CELL + GAP) - GAP;
            (at - 4.).clamp(from + FRAME, end - size - FRAME)
        };
        let (x, y) = (inside(x, left, COLUMNS), inside(y, TOP, LINES));
        let at = c.draw.len();
        if interactive {
            let whole = size + 2. * FRAME;
            c.rect(x - FRAME, y - FRAME, whole, whole, ui.accent());
        }
        c.rect(x, y, size, size, color::BG);
        thumb(c, ui, photo, x, y, size);
        if interactive {
            c.mark_focus(at);
        }
        let y = TOP + LINES as f32 * (CELL + GAP) + 13.;
        let count = format!("{} of {count}", focus + 1);
        let end = left + COLUMNS as f32 * (CELL + GAP) - GAP;
        let (name, count) = (
            (photo.name.as_str(), color::TEXT),
            (count.as_str(), color::MUTED),
        );
        if let Some(skin) = &ui.skin {
            crate::skin::two_words(c, skin, (left, end, y), name, count);
        } else {
            let room = end - left - text::width(Face::R13, count.0) - 12.;
            c.text_mid(left, y, room, name.0, Face::R13, name.1);
            c.text_mid_right(end, y, count.0, Face::R13, count.1);
        }
    }
    let height = LINES as f32 * (CELL + GAP) - GAP;
    let (lines, at) = (count.div_ceil(COLUMNS), first / COLUMNS);
    components::scroll_rail(c, TOP, height, at, lines, LINES, ui.accent());
}

fn thumb(c: &mut Canvas, ui: &Ui, photo: &Photo, x: f32, y: f32, size: f32) {
    if ui.thumb_resident(photo.key) {
        c.draw.push(Quad {
            tex: Tex::Thumb(photo.key),
            ..Quad::rect(x, y, size, size, color::TEXT)
        });
        return;
    }
    c.rect(x, y, size, size, color::GLASS);
    let middle = (x + size / 2., y + size / 2.);
    if !ui.photos.failed.contains_key(&photo.key) {
        return;
    }
    let ending = photo.name.rsplit('.').next().unwrap_or_default();
    if ending.to_ascii_lowercase().starts_with("hei") {
        c.text_mid_center(middle.0, middle.1, "HEIC", Face::S13, color::MUTED);
    } else {
        c.icon(Icon::Warning, middle.0, middle.1, 24., color::MUTED);
    }
}

fn one(c: &mut Canvas, ui: &Ui, m: &AppModel) {
    c.rect(0., 0., WIDTH, HEIGHT, BLACK);
    let Some(photo) = ui.photos.at(m) else {
        return views_library::empty(c, ui, m, false);
    };
    let failed = ui.photos.failed.get(&photo.key);
    // The last one stays until this one is read.
    if let Some(shown) = ui.photos.shown.filter(|_| failed.is_none()) {
        let (x, y) = (shown.width as f32, shown.height as f32);
        let (left, top) = (((WIDTH - x) / 2.).round(), ((HEIGHT - y) / 2.).round());
        c.draw.push(Quad {
            tex: Tex::Video,
            ..Quad::rect(left, top, x, y, color::TEXT)
        });
    }
    if let Some(why) = failed {
        c.icon(Icon::Warning, WIDTH / 2., 140., 36., color::MUTED);
        for (i, line) in text::wrap(Face::S15, why, 380., 3).iter().enumerate() {
            let y = 190. + 22. * i as f32;
            c.text_mid_center(WIDTH / 2., y, line, Face::S15, color::TEXT);
        }
    }
    let late = ui.photos.shown.is_none_or(|s| s.key != photo.key);
    let caption = ui.photos.caption_until.is_some() || failed.is_some();
    if !caption && !(late && ui.photos.show.is_none()) {
        return;
    }
    c.fade_from_bottom(0., HEIGHT - 70., WIDTH, 70., 0x0000_00D0);
    let count = ui.photos.count(m);
    let place = format!("{} of {count}", m.navigation.focus + 1);
    let room = WIDTH - 48. - text::width(Face::R13, &place);
    let y = HEIGHT - 20.;
    c.text_mid(16., y, room, &photo.name, Face::S15, color::TEXT);
    c.text_mid_right(WIDTH - 16., y, &place, Face::R13, color::MUTED);
}

#[cfg(test)]
#[path = "photos_tests.rs"]
mod tests;
