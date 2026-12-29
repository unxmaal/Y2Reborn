//! The app drawer: every installed app in two rows that scroll sideways. Holding Back shows it on
//! Home, and leaving an app the same way ends here (Y2Linux docs/developer/PROGRAMS.md). A page of
//! `Screen::SettingsSystem` like the other app pages, drawn by Reborn in every skin's colours.
use crate::{
    apps_page::{DRAWER, INSTALLED, STORE},
    canvas::{Canvas, Icon},
    components, light, motion,
    pages::{row, Page},
    skin,
    text::{self, Face},
    theme::{alpha, color, fade, HEIGHT, WIDTH},
    Ui,
};
use reborn_core::{apps::App, AppModel, Screen};
use reborn_graphics::{Quad, Tex};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Opening an app: its tile grows into a page with its icon and name. The app is asked for once
/// this has passed, and the platform keeps that page on until the app draws.
pub const LAUNCH: Duration = Duration::from_millis(420);
/// An app that did not come by then: the drawer is back.
const GIVE_UP: Duration = Duration::from_secs(6);

const HOME: &str = "drawer_home";
const LIST: &str = "drawer_list";
const ROWS: usize = 2;
const COLUMNS: usize = 4;
const TILE: f32 = 84.;
const COLUMN: f32 = 108.;
const LINE: f32 = 132.;
const LEFT: f32 = (WIDTH - COLUMNS as f32 * COLUMN + COLUMN - TILE) / 2.;
const TOP: f32 = 52.;
pub(crate) const ROUND: f32 = 0.2;
/// The tiles of apps without an icon: white reads on each, in dark looks and light ones.
const TINTS: [u32; 8] = [
    0x3D6FD9FF, 0x2C8F6DFF, 0xC2533CFF, 0x8656C4FF, 0xB07A1CFF, 0x2787A8FF, 0xB3477DFF, 0x5A951FFF,
];
/// The icon's edge and middle on the page an app opens with.
const OPENED: f32 = 112.;
const OPENED_Y: f32 = 142.;

/// The app that is opening.
#[derive(Clone, Debug)]
pub struct Launch {
    id: String,
    name: String,
    /// Where its tile was.
    from: [f32; 3],
    since: Instant,
}

fn installed(m: &AppModel) -> impl Iterator<Item = &App> {
    let apps = m.platform.snapshot.apps.iter().flat_map(|a| &a.apps);
    apps.filter(|app| app.from.is_none() && !app.home)
}

pub(crate) fn page(ui: &Ui, m: &AppModel) -> Page {
    let mut rows = vec![row("Reborn", HOME, "Your music")];
    rows.extend(installed(m).map(|app| {
        // One the store took back says why on its page.
        let key = match ui.app_store.withdrawn(app) {
            Some(_) => format!("{INSTALLED}{}", app.id),
            None => format!("app_open:{}", app.id),
        };
        row(&app.name, &key, app.description.clone())
    }));
    rows.push(row("Get Apps", STORE, "New apps from the store"));
    rows.push(row("All Apps", LIST, "Install, update and remove apps"));
    Page::rows(rows)
}

fn id_of(key: &str) -> Option<&str> {
    key.strip_prefix("app_open:")
        .or_else(|| key.strip_prefix(INSTALLED))
}

/// The first column shown: the focused one is never at the edge while there is more beyond it.
fn first_column(focus: usize, count: usize) -> usize {
    let last = count.div_ceil(ROWS).saturating_sub(COLUMNS);
    (focus / ROWS).saturating_sub(1).min(last)
}

/// A tile's corner with the gallery scrolled to `first`.
fn place(index: usize, first: f32) -> (f32, f32) {
    (
        LEFT + ((index / ROWS) as f32 - first) * COLUMN,
        TOP + (index % ROWS) as f32 * LINE,
    )
}

fn picture(c: &mut Canvas, ui: &Ui, app: &App, [x, y, size]: [f32; 3], opacity: f32) {
    if let Some(file) = &app.icon {
        let key = reborn_core::logo_key(&format!("{file} {}", app.version));
        if ui.thumb_resident(key) {
            c.draw.push(Quad {
                tex: Tex::Thumb(key),
                ..Quad::rect(x, y, size, size, fade(color::TEXT, opacity))
            });
            return;
        }
        ui.want_icon(key, file);
    }
    let pick = app.id.bytes().fold(7usize, |sum, b| {
        sum.wrapping_mul(131).wrapping_add(usize::from(b))
    });
    let tint = TINTS[pick % TINTS.len()];
    c.rrect(x, y, size, size, size * ROUND, fade(tint, opacity));
    let letter: String = app
        .name
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    let ink = fade(color::ON_ACCENT, opacity);
    c.text_mid_center(x + size / 2., y + size / 2., &letter, Face::S36, ink);
}

fn sign(c: &mut Canvas, icon: Icon, x: f32, y: f32, back: u32, ink: u32) {
    c.rrect(x, y, TILE, TILE, TILE * ROUND, back);
    c.icon(icon, x + TILE / 2., y + TILE / 2., 34., ink);
}

pub(crate) fn screen(c: &mut Canvas, ui: &Ui, m: &AppModel, interactive: bool) {
    components::status_bar(c, ui, m, "Apps", true);
    let page = page(ui, m);
    let focus = m.navigation.focus.min(page.rows.len().saturating_sub(1));
    let first = first_column(focus, page.rows.len()) as f32;
    let first = ui.ease("drawer first", None, first, motion::CALM, 0.004);
    if interactive {
        // It glides in the gallery, not on the screen: both move at once.
        let column = ui.ease(
            "drawer x",
            None,
            (focus / ROWS) as f32,
            motion::QUICK,
            0.004,
        );
        let line = ui.ease(
            "drawer y",
            None,
            (focus % ROWS) as f32,
            motion::QUICK,
            0.004,
        );
        let (x, y) = (LEFT + (column - first) * COLUMN, TOP + line * LINE);
        let edge = TILE + 12.;
        c.rrect(x - 6., y - 6., edge, edge, edge * ROUND, color::GLASS);
        c.rrect_outline(x - 6., y - 6., edge, edge, edge * ROUND, 2., ui.accent());
    }
    for (index, row) in page.rows.iter().enumerate() {
        let (x, y) = place(index, first);
        if x + COLUMN < 0. || x > WIDTH {
            continue;
        }
        let app = id_of(&row.key).and_then(|id| installed(m).find(|a| a.id == id));
        match (app, row.key.as_str()) {
            (Some(app), _) => picture(c, ui, app, [x, y, TILE], 1.),
            (None, HOME) => sign(c, Icon::Note, x, y, ui.accent(), color::ON_ACCENT),
            (None, STORE) => sign(c, Icon::Download, x, y, color::GLASS, color::TEXT),
            (None, _) => sign(c, Icon::Sliders, x, y, color::GLASS, color::TEXT),
        }
        let (face, ink) = if interactive && index == focus {
            (Face::S13, color::TEXT)
        } else {
            (Face::R13, color::MUTED)
        };
        let name = text::fit(face, &row.label, COLUMN - 6.);
        c.text_mid_center(x + TILE / 2., y + TILE + 16., &name, face, ink);
    }
    if let Some(row) = page.rows.get(focus) {
        let about = text::fit(Face::R11, &row.secondary, WIDTH - 48.);
        c.text_mid_center(WIDTH / 2., HEIGHT - 22., &about, Face::R11, color::DIM);
    }
}

/// The page an app opens with, over `frame`, in the look's colours.
pub(crate) fn draw_launch(ui: &Ui, m: &AppModel, frame: &mut Vec<Quad>) {
    let Some(launch) = &ui.launch else { return };
    let p = ui.ease("drawer launch", Some(0.), 1., motion::CALM, 0.004);
    let between = |from: f32, to: f32| from + (to - from) * p;
    let [x, y, size] = launch.from;
    let mut c = Canvas::new();
    let skin = ui.skin.as_deref();
    let bg = skin.map_or(color::BG, |skin| skin.bg());
    let (w, h) = (between(size, WIDTH), between(size, HEIGHT));
    let (left, top) = (between(x, 0.), between(y, 0.));
    c.rrect(left, top, w, h, between(size * ROUND, 0.), bg);
    let since = c.draw.len();
    let edge = between(size, OPENED);
    let icon = [
        between(x, (WIDTH - OPENED) / 2.),
        between(y, OPENED_Y - OPENED / 2.),
        edge,
    ];
    if let Some(app) = installed(m).find(|a| a.id == launch.id) {
        picture(&mut c, ui, app, icon, 1.);
    }
    let ink = alpha(color::TEXT, (p * 255.) as u8);
    let name = text::fit(Face::S20, &launch.name, WIDTH - 60.);
    c.text_mid_center(
        WIDTH / 2.,
        OPENED_Y + OPENED / 2. + 34.,
        &name,
        Face::S20,
        ink,
    );
    match skin {
        Some(skin) => skin::remap(&mut c, since, &skin.palette, ui.cover_accent()),
        None if ui.light => light::apply(&mut c.draw),
        None => {}
    }
    frame.extend(c.finish());
}

impl Ui {
    /// The drawer is open.
    pub fn on_drawer(&self, m: &AppModel) -> bool {
        m.screen == Screen::SettingsSystem && m.navigation.filter == DRAWER
    }

    /// Show the drawer over Home, on the app just left.
    pub fn open_drawer(&self, m: &mut AppModel, left: Option<&str>) {
        Self::home(m);
        Self::go(m, Screen::SettingsSystem, DRAWER);
        let left = left.map(|id| format!("app_open:{id}"));
        let rows = page(self, m).rows;
        let at = rows.iter().position(|row| Some(&row.key) == left.as_ref());
        m.navigation.focus = at.unwrap_or(0);
    }

    /// A tile of the drawer that is no app's; `None`: another page's key.
    pub(crate) fn select_drawer(&mut self, m: &mut AppModel, key: &str) -> bool {
        match key {
            HOME => Self::home(m),
            LIST => Self::go(m, Screen::SettingsSystem, crate::apps_page::APPS),
            _ => return false,
        }
        true
    }

    /// Holding Select on an app opens its page.
    pub(crate) fn drawer_context(&self, m: &mut AppModel, key: &str) -> bool {
        let app = id_of(key).filter(|_| self.on_drawer(m));
        let Some(id) = app.map(str::to_owned) else {
            return false;
        };
        Self::go(m, Screen::SettingsSystem, format!("{INSTALLED}{id}"));
        true
    }

    /// The app is on its way: its page grows out of its tile, or out of the middle.
    pub fn start_launch(&mut self, m: &AppModel, id: &str) {
        let count = page(self, m).rows.len();
        let from = if self.on_drawer(m) {
            let first = first_column(m.navigation.focus, count) as f32;
            let (x, y) = place(m.navigation.focus, first);
            [x, y, TILE]
        } else {
            [(WIDTH - TILE) / 2., OPENED_Y - TILE / 2., TILE]
        };
        let name = installed(m).find(|a| a.id == id);
        self.launch = Some(Launch {
            id: id.to_owned(),
            name: name.map(|a| a.name.clone()).unwrap_or_default(),
            from,
            since: Instant::now(),
        });
    }

    /// Its page is complete: from now on the display is the platform's to hand over.
    pub fn launched(&self) -> bool {
        self.launch
            .as_ref()
            .is_some_and(|l| l.since.elapsed() >= LAUNCH)
    }

    /// The app did not come (`refused`, or it takes too long); whether that ended a launch.
    pub fn end_launch(&mut self, refused: bool) -> bool {
        let ends = |l: &mut Launch| refused || l.since.elapsed() >= GIVE_UP;
        self.launch.take_if(ends).is_some()
    }

    pub(crate) fn want_icon(&self, key: u64, file: &str) {
        self.icons.borrow_mut().insert(key);
        let mut wanted = self.wanted_icons.borrow_mut();
        if wanted.len() < 32 && !wanted.iter().any(|(k, _)| *k == key) {
            wanted.push((key, file.into()));
        }
    }

    /// Whether this thumbnail is an app's icon, not a cover.
    pub fn is_icon(&self, key: u64) -> bool {
        self.icons.borrow().contains(&key)
    }

    /// App icons the last `draw` could not show yet, with their file.
    pub fn take_wanted_icons(&self) -> Vec<(u64, PathBuf)> {
        std::mem::take(&mut self.wanted_icons.borrow_mut())
    }
}

#[cfg(test)]
#[path = "app_drawer_tests.rs"]
mod app_drawer_tests;
