//! Cover Flow's cover turned over: its back is the album's song list, in place (y2r-qnwh.6).
//! The screen is the album's own, so its rows, menus and Back are those of the album page.
use crate::{
    canvas::{Canvas, Icon, Moving},
    components::{self, cover_rounded},
    play_options::{header_choice, Choice},
    screens::{is_current, row_track},
    text::Face,
    theme::{alpha, color},
    Item, Ui,
};
use reborn_core::{AppModel, NavigationFrame, Screen, Track};
use reborn_graphics::{Quad, Warp};

/// The turned cover: x, y, width, height.
pub(crate) const CARD: [f32; 4] = [62., 50., 356., 288.];
const HEAD: f32 = 54.;
const ROW: f32 = 46.;
const ROWS: usize = 5;
/// The eye's distance: a wide card turned past a near one would leave the screen.
const EYE: f32 = 700.;

/// The covers a turned one stands among, kept so that turning one song further does not list the
/// albums again.
#[derive(Default)]
pub(crate) struct Around {
    pub key: Option<(crate::LibraryStamp, String, usize)>,
    pub count: usize,
    pub first: usize,
    pub rows: Vec<Item>,
}

/// Cover Flow's place, when the album on screen is one of its covers turned over.
pub(crate) fn turned(m: &AppModel) -> Option<&NavigationFrame> {
    (m.screen == Screen::Album && turns(m))
        .then(|| m.navigation.history.last())
        .flatten()
        .filter(|f| f.screen == Screen::Albums && m.navigation.filter.starts_with("album:"))
}

/// Select turns a cover over where it stands, in place of opening the album's page.
pub(crate) fn turns(m: &AppModel) -> bool {
    m.settings.album_view == reborn_core::AlbumView::CoverFlow
}

/// `quad` (x, y, w, h) turned `t` of half a round about its upright middle: 0 the cover's face, 1
/// its back, facing the listener.
fn turn([x, y, w, h]: [f32; 4], t: f32) -> impl Fn(f32, f32) -> [f32; 2] {
    let half = if t < 0.5 { t } else { t - 1. };
    let (sin, cos) = (half * std::f32::consts::PI).sin_cos();
    let (cx, cy) = (x + w / 2., y + h / 2.);
    move |px, py| {
        let near = EYE / (EYE + (px - cx) * sin);
        [cx + (px - cx) * cos * near, cy + (py - cy) * near]
    }
}

fn between(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// The face's corners while it turns away from `cover`.
pub(crate) fn face(cover: [f32; 4], t: f32) -> [[f32; 2]; 4] {
    let [x, y, w, h] = between(cover, CARD, t);
    let at = turn([x, y, w, h], t);
    [at(x, y), at(x + w, y), at(x + w, y + h), at(x, y + h)]
}

/// The back while it turns toward the listener, from `cover`'s size to the card's.
pub(crate) fn back(card: Vec<Quad>, cover: [f32; 4], t: f32) -> impl Iterator<Item = Quad> {
    let [cx, cy, cw, ch] = CARD;
    let [x, y, w, h] = between(cover, CARD, t);
    let at = turn([x, y, w, h], t);
    let place = move |px: f32, py: f32| at(x + (px - cx) / cw * w, y + (py - cy) / ch * h);
    card.into_iter().map(move |mut q| {
        let (l, r, top, bottom) = (q.x, q.x + q.w, q.y, q.y + q.h);
        q.warp = Some(Warp {
            corners: [
                place(l, top),
                place(r, top),
                place(r, bottom),
                place(l, bottom),
            ],
            colors: [q.color; 4],
        });
        q
    })
}

/// The album's songs on the back of its cover.
pub(crate) fn card(c: &mut Canvas, ui: &Ui, m: &AppModel, tracks: &[Track], interactive: bool) {
    let [x, y, w, h] = CARD;
    let accent = ui.accent();
    c.rrect(x, y, w, h, 14., color::SHEET | 0xFF);
    c.rrect_outline(x, y, w, h, 14., 1., color::GLASS_STRONG);
    let count = ui.row_count(m, tracks);
    let head = ui.row_at(m, tracks, 0).map(|r| r.secondary);
    if let Some(t) = ui.collection_track(m, tracks) {
        let at = tracks.iter().position(|x| std::ptr::eq(x, t)).unwrap_or(0);
        cover_rounded(c, ui, Some((at, t)), x + 10., y + 8., 38., 6.);
        let (title, below) = if ui.selecting(m).is_some() {
            (ui.list_title(m), String::new())
        } else {
            let artist = crate::catalog::album_artist(t);
            let facts = head.unwrap_or_default();
            (crate::source_label(m), format!("{artist} · {facts}"))
        };
        c.text_mid(x + 58., y + 19., w - 72., &title, Face::S15, color::TEXT);
        c.text_mid(x + 58., y + 37., w - 72., &below, Face::R11, color::MUTED);
    }
    c.rect(x + 10., y + HEAD - 2., w - 20., 1., color::RULE);
    let top = y + HEAD;
    let focus = m.navigation.focus.min(count.saturating_sub(1));
    let first = components::list_window(m, focus, ROWS);
    // One row more slides in on each side; a skin keeps none of Reborn's marks to hide it with.
    let (from, shown) = if ui.skin.is_some() {
        (first, ROWS.min(count - first))
    } else {
        components::scroll_rows(ui, first, ROWS, count)
    };
    let start = c.draw.len();
    for (n, row) in ui.visible_rows(m, tracks, from, shown).iter().enumerate() {
        let index = from + n;
        let mid = top + (index as f32 - first as f32) * ROW + ROW / 2.;
        let selected = interactive && index == focus;
        if selected {
            components::focus_row(c, x + 6., mid - 22., w - 20., 44.);
        }
        let face = if selected { Face::S15 } else { Face::R15 };
        let quiet = if selected { color::TEXT } else { color::DIM };
        let song = row_track(row, tracks).map(|(_, t)| t);
        if let Some(choice) = header_choice(&row.key) {
            let icon = match choice {
                Choice::Play => Icon::Play,
                _ => Icon::Shuffle,
            };
            c.icon(icon, x + 26., mid, 16., quiet);
        } else if let Some(t) = song.filter(|t| t.track > 0) {
            c.text_mid_center(x + 26., mid, &t.track.to_string(), Face::R11, quiet);
        }
        let tail = song.map_or(0., |t| crate::ratings::row_end_width(m, t) + 14.);
        let tint = match song {
            Some(t) if is_current(m, t) => accent,
            _ => color::TEXT,
        };
        c.text_mid(x + 46., mid, w - 72. - tail, &row.label, face, tint);
        if let Some(on) = ui.selection_mark(m, &row.key) {
            components::select_mark(c, x + w - 34., mid, on, accent);
        } else if let Some(t) = song {
            crate::ratings::row_end(c, m, t, x + w - 24., mid, quiet);
        }
    }
    c.mark_moving(Moving::Rows {
        start,
        end: c.draw.len(),
        top,
        bottom: top + ROWS as f32 * ROW,
        row_h: ROW,
        first,
        layer: 0,
    });
    if count > ROWS {
        let all = ROWS as f32 * ROW - 8.;
        let long = (all * ROWS as f32 / count as f32).max(16.);
        let down = (all - long) * first as f32 / (count - ROWS) as f32;
        c.rect(x + w - 8., top + 4., 3., all, color::RULE);
        c.rect(x + w - 8., top + 4. + down, 3., long, alpha(accent, 0xC0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{app, drawn_text, radios};
    use reborn_core::{Action, AlbumView, Effect};
    use std::time::Duration;

    fn flow() -> (Ui, AppModel, Vec<Track>) {
        let mut ui = radios();
        ui.ui_motion = true;
        let mut m = app(Screen::Albums);
        let tracks = m.library.tracks.clone();
        m.navigation.focus = 1;
        ui.draw(&m, &tracks, false);
        (ui, m, tracks)
    }
    fn text(ui: &Ui, m: &AppModel, tracks: &[Track]) -> String {
        drawn_text(&ui.draw(m, tracks, false))
    }
    fn covers(quads: &[Quad]) -> usize {
        quads.iter().filter(|q| q.warp.is_some()).count()
    }
    fn rest(ui: &Ui, m: &AppModel, tracks: &[Track]) {
        std::thread::sleep(Duration::from_millis(320));
        for _ in 0..2 {
            ui.draw(m, tracks, false);
        }
    }

    #[test]
    fn select_turns_the_cover_over_and_back_turns_it_again() {
        let (mut ui, mut m, tracks) = flow();
        let count = ui.row_count(&m, &tracks);
        let standing = covers(&ui.draw(&m, &tracks, false));
        ui.action(&mut m, &tracks, Action::Select);
        assert_eq!(m.screen, Screen::Album);
        assert!(ui.animating(), "it turns");
        assert!(covers(&ui.draw(&m, &tracks, false)) >= standing - 2);
        std::thread::sleep(Duration::from_millis(80));
        let half = covers(&ui.draw(&m, &tracks, false));
        assert!(
            half > standing,
            "its songs turn with it: {half} of {standing}"
        );
        rest(&ui, &m, &tracks);
        let shown = text(&ui, &m, &tracks);
        for part in ["Albums · 2 of", "Play All", "Shuffle All", "Album 1"] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert!(shown.contains(&format!("2 of {count}")));
        // The wheel moves in its songs, the covers stay.
        ui.action(&mut m, &tracks, Action::WheelClockwise(1));
        assert_eq!((m.screen, m.navigation.focus), (Screen::Album, 1));
        assert!(text(&ui, &m, &tracks).contains("Albums · 2 of"));
        ui.action(&mut m, &tracks, Action::Back);
        assert_eq!((m.screen, m.navigation.focus), (Screen::Albums, 1));
        assert!(ui.animating(), "it turns back");
        rest(&ui, &m, &tracks);
        assert_eq!(covers(&ui.draw(&m, &tracks, false)), standing);
        assert!(!text(&ui, &m, &tracks).contains("Shuffle All"));
    }

    #[test]
    fn a_song_plays_from_the_back_of_its_cover_and_back_returns_there() {
        let (mut ui, mut m, tracks) = flow();
        ui.action(&mut m, &tracks, Action::Select);
        rest(&ui, &m, &tracks);
        m.navigation.focus = 3;
        let effect = ui.action(&mut m, &tracks, Action::Select);
        assert!(!matches!(effect, Effect::None), "it plays");
        assert_eq!(m.screen, Screen::NowPlaying);
        ui.action(&mut m, &tracks, Action::Back);
        assert!(turned(&m).is_some());
        assert_eq!(m.navigation.focus, 3);
    }

    #[test]
    fn a_turned_cover_at_rest_asks_for_no_frames() {
        let (mut ui, mut m, tracks) = flow();
        ui.action(&mut m, &tracks, Action::Select);
        ui.draw(&m, &tracks, false);
        assert!(ui.animating());
        rest(&ui, &m, &tracks);
        assert!(!ui.animating() && !ui.gliding() && !ui.responding());
        // Nobody draws it (an app, a dark screen) while it turns: its time ends all the same.
        ui.action(&mut m, &tracks, Action::Back);
        assert!(ui.animating());
        m.screen = Screen::Settings;
        std::thread::sleep(Duration::from_millis(320));
        ui.draw(&m, &tracks, false);
        std::thread::sleep(Duration::from_millis(320));
        ui.draw(&m, &tracks, false);
        assert!(!ui.animating(), "nothing left standing");
    }

    #[test]
    fn without_motion_the_songs_are_there_at_once() {
        for (motion, smooth) in [(false, true), (true, false)] {
            let (mut ui, mut m, tracks) = flow();
            ui.ui_motion = motion;
            m.settings.smooth_scrolling = smooth;
            rest(&ui, &m, &tracks);
            for (action, shown) in [(Action::Select, true), (Action::Back, false)] {
                ui.action(&mut m, &tracks, action);
                let text = text(&ui, &m, &tracks);
                assert_eq!(
                    text.contains("Shuffle All"),
                    shown,
                    "{motion} {smooth}: {text}"
                );
                assert!(!ui.gliding(), "{motion} {smooth}: nothing moves");
            }
        }
    }

    #[test]
    fn the_albums_page_opens_where_it_is_chosen_or_not_come_from_cover_flow() {
        let (mut ui, mut m, tracks) = flow();
        m.settings.album_view = AlbumView::CoverFlowPages;
        ui.action(&mut m, &tracks, Action::Select);
        assert!(turned(&m).is_none());
        ui.draw(&m, &tracks, false);
        rest(&ui, &m, &tracks);
        assert!(!text(&ui, &m, &tracks).contains("Albums · 2 of"));
        m.settings.album_view = AlbumView::CoverFlow;
        assert!(turned(&m).is_some(), "the same place, now a cover");
        m.navigation.history.last_mut().unwrap().screen = Screen::Artist;
        assert!(turned(&m).is_none(), "from an artist or a menu");
    }

    #[test]
    fn a_library_read_anew_lists_the_covers_around_it_again() {
        let (mut ui, mut m, tracks) = flow();
        ui.action(&mut m, &tracks, Action::Select);
        rest(&ui, &m, &tracks);
        // As after a restart, and with fewer albums than the place it had.
        let fewer: Vec<Track> = tracks[3..6].to_vec();
        m.library.tracks = fewer.clone();
        *ui.around.borrow_mut() = Around::default();
        let quads = ui.draw(&m, &fewer, false);
        assert!(drawn_text(&quads).contains("Albums · 1 of 1"));
        assert_eq!(ui.around.borrow().rows.len(), 1);
        *ui.around.borrow_mut() = Around::default();
        let quads = ui.draw(&m, &tracks, false);
        assert!(drawn_text(&quads).contains("Albums · 2 of 3"));
        assert!(
            covers(&quads) >= 5,
            "the two others, their shine, the floor"
        );
    }

    #[test]
    fn the_turn_begins_at_the_cover_and_ends_at_the_card() {
        let cover = [165., 57., 150., 150.];
        assert_eq!(
            face(cover, 0.),
            [[165., 57.], [315., 57.], [315., 207.], [165., 207.]]
        );
        let quad = Quad::rect(CARD[0], CARD[1], CARD[2], CARD[3], 0xFF);
        let at = |t| {
            back(vec![quad.clone()], cover, t)
                .next()
                .unwrap()
                .warp
                .unwrap()
                .corners
        };
        let [x, y, w, h] = CARD;
        for (got, want) in at(1.)
            .iter()
            .flatten()
            .zip([x, y, x + w, y, x + w, y + h, x, y + h])
        {
            assert!((got - want).abs() < 0.01);
        }
        // Never seen from behind, never past the screen's edges.
        for step in 0..=20 {
            let t = step as f32 / 20.;
            let c = if t < 0.5 { face(cover, t) } else { at(t) };
            assert!(c[1][0] >= c[0][0] - 0.01, "{t}: {c:?}");
            assert!(c
                .iter()
                .all(|p| (0.0..=480.).contains(&p[0]) && (0.0..=360.).contains(&p[1])));
        }
    }
}
