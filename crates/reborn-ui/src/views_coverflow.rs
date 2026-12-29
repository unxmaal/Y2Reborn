//! Cover Flow: the album covers stand in a row, the focused one faces the
//! listener and the others turn toward it. The wheel glides the row; Select
//! turns the centre cover over to its songs, or flies it into the album page.
use crate::{
    canvas::Canvas,
    components::{self, art_key},
    cover_turn,
    flow::{self, TransitionKind},
    screens::{screen_title, title_for},
    text::{self, Face},
    theme::{alpha, color, fade, mix, HEIGHT, WIDTH},
    views_library::row_sign,
    Item, Ui,
};
use reborn_core::{AppModel, Screen, Track};
use reborn_graphics::{Quad, Tex, Warp};

/// Covers drawn on each side of the centre.
pub(crate) const SIDE: usize = 5;
/// The album page's cover box, where the centre cover flies to.
pub const PAGE_COVER: (f32, f32, f32) = (24., 44., 104.);

fn gray(level: f32, a: u8) -> u32 {
    let v = (level.clamp(0., 1.) * 255.).round() as u32;
    v << 24 | v << 16 | v << 8 | u32::from(a)
}

fn box_corners(x: f32, y: f32, s: f32) -> [[f32; 2]; 4] {
    [[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
}

fn lerp_corners(a: [[f32; 2]; 4], b: [[f32; 2]; 4], t: f32) -> [[f32; 2]; 4] {
    let mut out = a;
    for i in 0..4 {
        for k in 0..2 {
            out[i][k] = a[i][k] + (b[i][k] - a[i][k]) * t;
        }
    }
    out
}

fn warp(tex: Tex, src: [u16; 4], corners: [[f32; 2]; 4], colors: [u32; 4]) -> Quad {
    Quad {
        tex,
        src,
        warp: Some(Warp { corners, colors }),
        ..Quad::rect(0., 0., 1., 1., colors[0])
    }
}

/// The covers in a row: `rows` from the list's `first` on, `pos` in the middle.
struct Row<'a> {
    rows: &'a [Item],
    first: usize,
    pos: f32,
    focus: usize,
}

/// How the focused cover stands.
#[derive(Clone, Copy)]
enum Centre {
    Face,
    /// Flying in from the album page.
    Landing(f32),
    /// So far over (0 its face, 1 its back); the others step back.
    Turned(f32),
}

/// The focused cover at rest.
const COVER: [f32; 4] = [
    flow::CENTRE_X - flow::SIZE / 2.,
    flow::CENTRE_Y - flow::SIZE / 2.,
    flow::SIZE,
    flow::SIZE,
];

/// The covers and their reflections; where the focused one begins, unless its back is seen.
fn covers(c: &mut Canvas, ui: &Ui, tracks: &[Track], row: &Row, centre: Centre) -> Option<usize> {
    let mut order: Vec<usize> = (0..row.rows.len()).collect();
    let offset = |i: usize| (row.first + i) as f32 - row.pos;
    // Far covers first, the centre last.
    order.sort_by(|a, b| offset(*b).abs().total_cmp(&offset(*a).abs()));
    let mut focus_quad = None;
    for i in order {
        let item = &row.rows[i];
        let index = row.first + i;
        let d = offset(i);
        let mut corners = flow::cover_corners(d);
        let mut fade = 1.;
        let mut level = 1. - 0.16 * d.abs().min(3.);
        match centre {
            Centre::Face => {}
            Centre::Landing(t) if index == row.focus => {
                let (x, y, s) = PAGE_COVER;
                corners = lerp_corners(box_corners(x, y, s), corners, t);
            }
            Centre::Landing(t) => fade = t,
            Centre::Turned(t) if index == row.focus => {
                if t >= 0.5 {
                    continue;
                }
                corners = cover_turn::face(COVER, t);
            }
            Centre::Turned(t) => level *= 1. - 0.6 * t,
        }
        let a = (255. * fade).round() as u8;
        let art = item.art.and_then(|a| tracks.get(a).map(|t| (a, t)));
        let key = art.map(|(_, t)| art_key(t));
        let tex = match (art, key) {
            (Some(_), Some(k)) if index == row.focus && ui.collection_art.get() == Some(k) => {
                Some(Tex::CollectionArt)
            }
            (Some(_), Some(k)) if ui.thumb_resident(k) => Some(Tex::Thumb(k)),
            (Some((at, _)), Some(k)) => {
                ui.want_thumb(k, at);
                None
            }
            _ => None,
        };
        // The skin's pictures for Play All, Shuffle All (Y2Reborn #290) and a missing cover
        // (Y2Reborn #289), turned and dimmed like a cover.
        let skin = match tex {
            Some(_) => None,
            None => ui.skin_header_picture(&item.key).or_else(|| match art {
                Some(_) => ui.skin_no_cover(key),
                None if item.key.starts_with("album:") => ui.skin_no_cover(None),
                None => None,
            }),
        };
        let (tex, src, tint) = match (tex, skin) {
            (Some(tex), _) => (tex, [0; 4], gray(level, a)),
            (None, Some(src)) => (Tex::Skin, src, gray(level, a)),
            // Loading or no cover: the calm placeholder tint, dimmed the same way.
            (None, None) => {
                let base = components::placeholder_color(key.unwrap_or(index as u64 * 977));
                (
                    Tex::Solid,
                    [0; 4],
                    mix(base & !0xff | u32::from(a), color::BG, 1. - level),
                )
            }
        };
        // Reflection first: the cover's own bottom edge sits on it.
        let r = flow::reflection_corners(corners);
        let shine = match centre {
            Centre::Turned(t) if index == row.focus => fade * (1. - 2. * t),
            _ => fade,
        };
        let top = alpha(tint, (0x50 as f32 * shine) as u8);
        c.draw
            .push(warp(tex, src, r, [tint & !0xff, tint & !0xff, top, top]));
        let at = c.draw.len();
        c.draw.push(warp(tex, src, corners, [tint; 4]));
        if let (Tex::Solid, Some(icon)) = (tex, row_sign(&item.key)) {
            let ink = mix(ui.accent() & !0xff | u32::from(a), color::BG, 1. - level);
            sign_on(c, icon, corners, ink);
        }
        if index == row.focus {
            focus_quad = Some(at);
        }
    }
    // The reflections melt into the background above the titles.
    let floor = flow::CENTRE_Y + flow::SIZE / 2.;
    let clear = color::BG & !0xff;
    c.draw.push(warp(
        Tex::Solid,
        [0; 4],
        [
            [0., floor + 4.],
            [WIDTH, floor + 4.],
            [WIDTH, floor + 52.],
            [0., floor + 52.],
        ],
        [clear, clear, color::BG, color::BG],
    ));
    c.rect(0., floor + 52., WIDTH, HEIGHT - floor - 52., color::BG);
    // A turning cover grows over the floor.
    if let (Centre::Turned(t), Some(at)) = (centre, focus_quad) {
        if t > 0. {
            let face = c.draw.remove(at);
            focus_quad = Some(c.draw.len());
            c.draw.push(face);
        }
    }
    focus_quad
}

/// A sign in the middle of a cover's place, turned as the cover is.
fn sign_on(c: &mut Canvas, icon: crate::canvas::Icon, corners: [[f32; 2]; 4], ink: u32) {
    const SIGN: f32 = 0.36;
    let from = c.draw.len();
    c.icon(icon, 0., 0., SIGN * flow::SIZE, ink);
    let at = |u: f32, v: f32| {
        let [a, b, c, d] = corners;
        [0, 1].map(|i| (a[i] * (1. - u) + b[i] * u) * (1. - v) + (d[i] * (1. - u) + c[i] * u) * v)
    };
    let (near, far) = (0.5 - SIGN / 2., 0.5 + SIGN / 2.);
    for q in &mut c.draw[from..] {
        *q = warp(
            q.tex,
            q.src,
            [at(near, near), at(far, near), at(far, far), at(near, far)],
            [ink; 4],
        );
    }
}

/// The songs on a cover's back, in place at 1, on their way before; unseen before half way.
fn turning_back(c: &mut Canvas, card: Vec<Quad>, t: f32) {
    if t >= 1. {
        c.draw.extend(card);
    } else if t >= 0.5 {
        c.draw.extend(cover_turn::back(card, COVER, t));
    }
}

/// An album's cover turned over in its place in Cover Flow, its songs on the back.
pub fn turned(c: &mut Canvas, ui: &Ui, m: &AppModel, tracks: &[Track], interactive: bool) {
    let Some(place) = cover_turn::turned(m) else {
        return;
    };
    let t = ui
        .transition_progress()
        .filter(|(kind, _)| *kind == TransitionKind::Open)
        .map_or(1., |(_, t)| t);
    ui.keep_around(m, tracks, place);
    let around = ui.around.borrow();
    let focus = place.focus.min(around.count.saturating_sub(1));
    let (title, count) = match ui.selecting(m) {
        Some(_) => (ui.list_title(m), String::new()),
        None => (
            title_for(m, Screen::Albums, &place.filter),
            format!(" · {} of {}", focus + 1, around.count),
        ),
    };
    components::counted_bar(c, ui, m, &title, &count, true);
    let pos = ui.flow_place((Screen::Albums, place.filter.clone()), focus);
    let row = Row {
        rows: &around.rows,
        first: around.first,
        pos: pos.clamp(0., around.count.saturating_sub(1) as f32),
        focus,
    };
    covers(c, ui, tracks, &row, Centre::Turned(t));
    // A skin's captions name the album too: its back does so now.
    c.flow_caption = Some((0., 0.));
    let (start, marks) = (c.draw.len(), c.moving.len());
    cover_turn::card(c, ui, m, tracks, interactive);
    {
        let mut kept = ui.turned_card.borrow_mut();
        kept.clear();
        kept.extend_from_slice(&c.draw[start..]);
    }
    if t < 1. {
        c.moving.truncate(marks);
        let card = c.draw.split_off(start);
        turning_back(c, card, t);
    }
}

pub fn albums(c: &mut Canvas, ui: &Ui, m: &AppModel, tracks: &[Track], interactive: bool) {
    let count = ui.row_count(m, tracks);
    let focus = m.navigation.focus.min(count.saturating_sub(1));
    // Where you are goes up with the screen's name (Y2Reborn #70), so the album below has room.
    let at = match count {
        0 => String::new(),
        _ => format!(" · {} of {count}", focus + 1),
    };
    components::counted_bar(c, ui, m, &screen_title(m), &at, true);
    // The glide is stamped by screen and filter only, so a list that shrank (a card pulled,
    // a rescan) can leave it past the new end: keep it inside the list.
    let pos = ui
        .flow_position(m, focus)
        .clamp(0., count.saturating_sub(1) as f32);
    // Back from the album page: the cover lands and the row fades in.
    let closing = ui
        .transition_progress()
        .filter(|(kind, _)| *kind == TransitionKind::Close)
        .map(|(_, t)| t);
    // A cover turned over turns back where it stands; else it flies in from the page.
    let centre = match closing {
        Some(t) if cover_turn::turns(m) => Centre::Turned(1. - t),
        Some(t) => Centre::Landing(t),
        None => Centre::Face,
    };
    let first = (pos.floor() as usize).saturating_sub(SIDE);
    let last = ((pos.ceil() as usize) + SIDE).min(count.saturating_sub(1));
    let rows = ui.visible_rows(m, tracks, first, last + 1 - first);
    let shown = Row {
        rows: &rows,
        first,
        pos,
        focus,
    };
    let focus_quad = covers(c, ui, tracks, &shown, centre);
    if let Centre::Turned(t) = centre {
        turning_back(c, ui.turned_card.borrow().clone(), t);
    }
    if m.screen == Screen::Albums && cover_turn::turns(m) {
        *ui.around.borrow_mut() = cover_turn::Around {
            key: Some((
                crate::library_stamp(tracks),
                m.navigation.filter.clone(),
                focus,
            )),
            count,
            first,
            rows,
        };
    }
    if interactive {
        if let Some(at) = focus_quad {
            c.mark_focus(at);
        }
    }
    // The album's text rides under its cover while the row glides, fading as it travels
    // (Y2Reborn #71); at rest it stands in the middle.
    let d = focus as f32 - pos;
    let (x, mut shown) = (flow::centre_x(d), 1. - d.abs().min(1.) * 0.6);
    if let Centre::Turned(t) = centre {
        shown *= 1. - t;
    }
    // A skin may draw the captions in its own fonts (`{flow_title}`…, Y2Reborn #100); they
    // ride and fade the same way (Y2Reborn #112).
    if c.skin_captions {
        c.flow_caption = Some((x - flow::centre_x(0.), shown));
    }
    if let Some([title, artist, detail]) = captions(ui, m, tracks).filter(|_| !c.skin_captions) {
        for (y, line, face, colour) in [
            (270., title, Face::S20, color::TEXT),
            (298., artist, Face::R15, color::MUTED),
            (324., detail, Face::R13, color::DIM),
        ] {
            let line = text::fit(face, &line, 440.);
            c.text_center(x, y + face.mid_offset(), &line, face, fade(colour, shown));
        }
    }
    // Once the row rests, ask for the centre cover at full resolution.
    if let Some((at, t)) = ui
        .row_at(m, tracks, focus)
        .and_then(|r| r.art)
        .and_then(|a| tracks.get(a).map(|t| (a, t)))
    {
        ui.request_cover(art_key(t), at);
    }
    // Scrolling fast through Albums: the letter, as in the lists (#30).
    if m.screen == Screen::Albums {
        crate::views_library::letter_bubble(c, ui, m, tracks, focus);
    }
}

/// What Cover Flow says under its centre cover: the title, an album's artist alone (its year is
/// in the line below, #73) or a book's line, and an album's songs and length (empty for a book,
/// whose progress is its second line). Also a skin's `{flow_title}`, `{flow_artist}` and
/// `{flow_detail}` (Y2Reborn #100).
pub(crate) fn captions(ui: &Ui, m: &AppModel, tracks: &[Track]) -> Option<[String; 3]> {
    let focus = m
        .navigation
        .focus
        .min(ui.row_count(m, tracks).saturating_sub(1));
    let row = ui.row_at(m, tracks, focus)?;
    let album = row.key.starts_with("album:");
    let artist = match row.art.and_then(|i| tracks.get(i)) {
        Some(t) if album => crate::catalog::album_artist(t).to_string(),
        _ => row.secondary.clone(),
    };
    let detail = if album {
        ui.album_detail(m, tracks, &row.key)
    } else {
        String::new()
    };
    Some([row.label, artist, detail])
}
