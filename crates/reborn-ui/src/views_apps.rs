//! The drawer's pages in the drawer's own look: an app with its icon, the rest as plain rows, the
//! store's in `views_app_store`. Reborn draws them in every skin's colours (`apps_page` says what stands on them).
use crate::{
    app_drawer::{picture, TileOf},
    app_store_page,
    apps_page::{self, DRAWER, INSTALLED, OFFERED},
    canvas::Canvas,
    components,
    screens::screen_title,
    text::{self, Face},
    theme::{color, WIDTH},
    views_app_store,
    views_settings::{group_page, group_rows, hint},
    Item, Ui,
};
use reborn_core::AppModel;

pub(crate) fn screen(c: &mut Canvas, ui: &Ui, m: &AppModel, interactive: bool) {
    let filter = m.navigation.filter.as_str();
    if filter == DRAWER {
        return crate::app_drawer::screen(c, ui, m, interactive);
    }
    let page = apps_page::page(ui, m);
    components::status_bar(c, ui, m, &screen_title(m), true);
    let focus = m.navigation.focus.min(page.rows.len().saturating_sub(1));
    if app_store_page::is_page(filter) {
        return views_app_store::screen(c, ui, m, &page, focus, interactive);
    }
    let Some((app, line)) = subject(m, filter) else {
        return group_page(c, ui, m, &page, focus, interactive, 38.);
    };
    about(c, ui, &app, &line);
    group_rows(c, ui, m, &page, focus, interactive, 146.);
    hint(c, &page);
}

/// The app a page is about, and what it does.
fn subject<'a>(m: &'a AppModel, filter: &str) -> Option<(TileOf<'a>, [String; 2])> {
    if !filter.starts_with(INSTALLED) && !filter.starts_with(OFFERED) {
        return None;
    }
    let app = apps_page::of(m, filter)?;
    let from = format!("Version {}", app.version);
    Some((app.into(), [from, app.description.clone()]))
}

fn about(c: &mut Canvas, ui: &Ui, app: &TileOf, [from, about]: &[String; 2]) {
    const ICON: f32 = 88.;
    const LEFT: f32 = 128.;
    let width = WIDTH - 24. - LEFT;
    picture(c, ui, app, [24., 48., ICON], 1.);
    c.text_mid(LEFT, 60., width, app.name, Face::S20, color::TEXT);
    c.text_mid(LEFT, 82., width, from, Face::R11, color::MUTED);
    for (i, line) in text::wrap(Face::R13, about, width, 2).iter().enumerate() {
        let y = 104. + i as f32 * 18.;
        c.text_mid(LEFT, y, width, line, Face::R13, color::TEXT);
    }
}

/// The menu of an app in the drawer, or the categories of Get Apps.
pub(crate) fn menu(c: &mut Canvas, ui: &Ui, m: &AppModel, rows: &[Item], focus: usize) {
    if ui.on_kind_menu(m) {
        views_app_store::kind_menu(c, ui, m, rows, focus);
    } else {
        crate::app_drawer::draw_menu(c, ui, m, rows, focus);
    }
}
