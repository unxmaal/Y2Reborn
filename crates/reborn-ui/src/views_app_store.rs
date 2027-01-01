//! Get Apps as it looks (`app_store_page` says what stands on it): a search field and the category
//! over the list, an app's page with its pictures, and one picture on the whole screen.
use crate::{
    app_drawer::{self, TileOf},
    app_store_page::{
        id_of, kind_label, kind_of, FIND, GET, KIND, MORE, NEW, PICTURES, SEARCH, STRIP, UPDATE,
    },
    apps_page::apps,
    canvas::{Canvas, Icon, Moving},
    components, keyboard,
    pages::Page,
    text::{self, Face},
    theme::{color, HEIGHT, WIDTH},
    views_settings::{group_page, group_rows_of, hint},
    views_store::{full_picture, picture_words, small_file},
    Item, Ui,
};
use reborn_core::{apps::StoreApp, AppModel};

const ROW: f32 = 62.;
const TOP: f32 = 82.;
const ROWS: usize = 4;
const BAR_Y: f32 = keyboard::FIELD_Y;
const BAR_H: f32 = keyboard::FIELD_H;
const KIND_W: f32 = 134.;

pub(crate) fn screen(
    c: &mut Canvas,
    ui: &Ui,
    m: &AppModel,
    page: &Page,
    focus: usize,
    interactive: bool,
) {
    let filter = m.navigation.filter.as_str();
    let app = id_of(filter).and_then(|id| ui.app_store.app(id));
    if let Some(app) = app {
        if filter.starts_with(PICTURES) {
            let shown = ui.app_store.picture.as_ref();
            let ready = shown.is_some_and(|(id, index)| *id == app.id && *index == focus);
            full_picture(c, [0., 0., WIDTH, HEIGHT], ready);
            return picture_words(c, page, focus);
        }
        if filter.starts_with(MORE) {
            return more(c, page);
        }
        about(c, ui, m, app);
        group_rows_of(c, ui, m, page, focus, interactive, [206., 40.]);
        return hint(c, page);
    }
    if page.hero.is_some() {
        return group_page(c, ui, m, page, focus, interactive, 38.);
    }
    let lead = bar(c, ui, m, page, interactive.then_some(focus));
    list(c, ui, m, page, [focus, lead], interactive);
    match filter.strip_prefix(FIND) {
        Some(text) if ui.app_store.search(text).is_empty() => {
            let words = text::fit(Face::S20, &format!("No app for “{text}”"), 420.);
            c.text_mid_center(WIDTH / 2., 214., &words, Face::S20, color::TEXT);
        }
        _ => hint(c, page),
    }
}

/// The search's field and the category; how many rows of the page they are.
fn bar(c: &mut Canvas, ui: &Ui, m: &AppModel, page: &Page, focus: Option<usize>) -> usize {
    let kind = page.rows.iter().position(|row| row.key == KIND);
    let width = match kind {
        Some(_) => WIDTH - 24. - KIND_W - 8.,
        None => WIDTH - 24.,
    };
    let field = page.rows.iter().position(|row| row.key == SEARCH);
    if focus.is_some() && focus == field {
        components::focus_row(c, 10., BAR_Y, width, BAR_H);
    }
    let typed = m.navigation.filter.strip_prefix(FIND);
    if let Some(text) = typed {
        let found = ui.app_store.search(text).len();
        let note = components::count(found, "app", "apps");
        let caret = (focus == field).then(|| ui.accent());
        keyboard::field(c, (10., BAR_Y, width, BAR_H), text, &note, "", caret);
    } else {
        c.rrect(10., BAR_Y, width, BAR_H, 12., color::GLASS);
        let mid = BAR_Y + BAR_H / 2.;
        c.icon(Icon::Search, 29., mid, 18., color::MUTED);
        let ink = if focus == field {
            color::TEXT
        } else {
            color::MUTED
        };
        c.text_mid(48., mid, width - 50., "Search apps", Face::R15, ink);
    }
    let Some(kind) = kind else { return 1 };
    let (x, mid) = (10. + width + 8., BAR_Y + BAR_H / 2.);
    if focus == Some(kind) {
        components::focus_row(c, x, BAR_Y, KIND_W, BAR_H);
    }
    c.rrect(x, BAR_Y, KIND_W, BAR_H, 12., color::GLASS);
    let chosen = kind_label(kind_of(&m.navigation.filter).unwrap_or_default());
    c.text_mid(x + 14., mid, KIND_W - 42., chosen, Face::R15, color::TEXT);
    // Three lines growing shorter: a list opens here.
    for (i, w) in [12., 8., 4.].into_iter().enumerate() {
        let y = mid - 5. + i as f32 * 4.5;
        c.rect(x + KIND_W - 20. - w / 2., y, w, 1.5, color::MUTED);
    }
    2
}

/// The apps, each with its icon and what it does.
fn list(
    c: &mut Canvas,
    ui: &Ui,
    m: &AppModel,
    page: &Page,
    [focus, lead]: [usize; 2],
    interactive: bool,
) {
    let rows = &page.rows[lead.min(page.rows.len())..];
    let count = rows.len();
    let first = ui.group_window(m, focus.saturating_sub(lead), ROWS, count);
    let start = c.draw.len();
    for (slot, (index, row)) in rows.iter().enumerate().skip(first).take(ROWS).enumerate() {
        let y = TOP + slot as f32 * ROW;
        list_row(c, ui, m, row, y, interactive && index + lead == focus);
    }
    c.mark_moving(Moving::List {
        start,
        end: c.draw.len(),
        top: TOP,
        bottom: TOP + ROWS as f32 * ROW,
        row_h: ROW,
        first,
    });
    let height = ROWS as f32 * ROW - 8.;
    components::scroll_rail(c, TOP + 4., height, first, count, ROWS, ui.accent());
}

fn list_row(c: &mut Canvas, ui: &Ui, m: &AppModel, row: &Item, y: f32, focused: bool) {
    let mid = y + ROW / 2.;
    if focused {
        components::focus_row(c, 10., y + 1., WIDTH - 26., ROW - 2.);
    }
    let face = if focused { Face::S15 } else { Face::R15 };
    let app = row.key.strip_prefix(GET);
    let app = app.and_then(|id| ui.app_store.app(id));
    let right = WIDTH - 28.;
    let note = note(c, ui, &row.secondary, right, mid);
    let Some(app) = app else {
        let room = right - 28. - note - 14.;
        let ink = if row.enabled { color::TEXT } else { color::DIM };
        return c.text_mid(28., mid, room, &row.label, face, ink);
    };
    icon(c, ui, m, &app.id, [22., mid - 22., 44.]);
    let room = right - 78. - note - 14.;
    c.text_mid(78., mid - 10., room, &row.label, face, color::TEXT);
    let about = text::fit(Face::R11, &app.description, room);
    c.text_mid(78., mid + 11., room, &about, Face::R11, color::MUTED);
}

/// What stands at a row's end, "New" and "Update" as a mark; its width.
fn note(c: &mut Canvas, ui: &Ui, words: &str, right: f32, mid: f32) -> f32 {
    let mark = match words {
        UPDATE => Some((ui.accent(), color::ON_ACCENT)),
        NEW => Some((color::GLASS_STRONG, color::TEXT)),
        _ => None,
    };
    let Some((back, ink)) = mark else {
        let words = text::fit(Face::R11, words, 150.);
        c.text_mid_right(right, mid, &words, Face::R11, color::MUTED);
        return text::width(Face::R11, &words);
    };
    let width = text::width(Face::R11, words) + 18.;
    c.rrect(right - width, mid - 10., width, 20., 10., back);
    c.text_mid_center(right - width / 2., mid, words, Face::R11, ink);
    width
}

/// An app's icon: of the app on the player, of the store when it is here, or its letter.
pub(crate) fn icon(c: &mut Canvas, ui: &Ui, m: &AppModel, id: &str, place: [f32; 3]) {
    let Some(app) = ui.app_store.app(id) else {
        return;
    };
    let own = apps(m).and_then(|a| a.installed(id)?.icon.as_deref());
    let file = || ui.app_store.files.get(app.icon.as_ref()?)?.to_str();
    let tile = TileOf {
        icon: own.or_else(file),
        ..app.into()
    };
    app_drawer::picture(c, ui, &tile, place, 1.);
}

/// What an app is, and its first pictures in a line.
fn about(c: &mut Canvas, ui: &Ui, m: &AppModel, app: &StoreApp) {
    const LEFT: f32 = 116.;
    let width = WIDTH - 24. - LEFT;
    icon(c, ui, m, &app.id, [24., 42., 76.]);
    c.text_mid(LEFT, 53., width, &app.name, Face::S20, color::TEXT);
    let author = (!app.author.is_empty()).then(|| format!("by {}", app.author));
    let kind = app.category.map(|kind| kind.label().to_owned());
    let version = format!("Version {}", app.version);
    let parts: Vec<String> = [author, kind, Some(version)]
        .into_iter()
        .flatten()
        .collect();
    let line = text::fit(Face::R11, &parts.join(" · "), width);
    c.text_mid(LEFT, 75., width, &line, Face::R11, color::MUTED);
    // Without pictures their room is for words.
    let lines = if app.pictures.is_empty() { 5 } else { 2 };
    let words = text::wrap(Face::R13, &app.description, width, lines);
    for (i, line) in words.iter().enumerate() {
        let y = 95. + i as f32 * 18.;
        c.text_mid(LEFT, y, width, line, Face::R13, color::TEXT);
    }
    for (i, path) in app.pictures.iter().take(STRIP).enumerate() {
        let place = [24. + i as f32 * 104., 125., 100., 75.];
        let file = ui.app_store.files.get(path);
        if !file.is_some_and(|file| small_file(c, ui, file, place, true)) {
            let [x, y, w, h] = place;
            c.rrect(x, y, w, h, 6., color::GLASS_FAINT);
        }
    }
}

/// All about an app: every word of its description, and what else the store says.
fn more(c: &mut Canvas, page: &Page) {
    let Some(words) = &page.hero else { return };
    c.text_mid(24., 54., WIDTH - 48., &words.title, Face::S20, color::TEXT);
    let mut y = 80.;
    for line in text::wrap(Face::R13, &words.body, WIDTH - 48., 5) {
        c.text_mid(24., y, WIDTH - 48., &line, Face::R13, color::TEXT);
        y += 18.;
    }
    y += 10.;
    for (name, value) in &page.facts {
        c.text_mid(24., y, 130., name, Face::R13, color::MUTED);
        let value = text::fit(Face::R13, value, 290.);
        c.text_mid(160., y, 296., &value, Face::R13, color::TEXT);
        y += 24.;
    }
    hint(c, page);
}

/// The categories, hanging from their button over the dimmed list.
pub(crate) fn kind_menu(c: &mut Canvas, ui: &Ui, m: &AppModel, rows: &[Item], focus: usize) {
    const LINE: f32 = 44.;
    let scrim = c.draw.len();
    components::scrim(c, true);
    let start = c.draw.len();
    let (w, h) = (232., rows.len() as f32 * LINE + 16.);
    let (x, y) = (WIDTH - 14. - w, BAR_Y);
    c.rrect(x, y, w, h, 16., color::SHEET);
    c.rrect_outline(x, y, w, h, 16., 1., color::GLASS);
    let chosen = kind_label(kind_of(&m.navigation.filter).unwrap_or_default());
    for (i, row) in rows.iter().enumerate() {
        let top = y + 8. + i as f32 * LINE;
        let mid = top + LINE / 2.;
        let face = if i == focus { Face::S15 } else { Face::R15 };
        if i == focus {
            components::focus_row_on(c, x + 8., top + 1., w - 16., LINE - 2., 1);
        }
        c.text_mid(x + 22., mid, w - 90., &row.label, face, color::TEXT);
        if row.label == chosen {
            components::check(c, x + w - 54., mid, ui.accent());
        }
        c.text_mid_right(x + w - 22., mid, &row.secondary, Face::R11, color::MUTED);
    }
    let end = c.draw.len();
    c.mark_moving(Moving::Dialog { scrim, start, end });
}
