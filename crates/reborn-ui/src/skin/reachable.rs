//! Whether a skin's own layout shows the rows of a menu and which one is highlighted. Reborn draws
//! the menus on the way to the skin picker itself where it does not, so a skin can be left again.
use super::Skin;
use crate::{
    canvas::{Canvas, RowMark},
    theme::{HEIGHT, WIDTH},
};
use reborn_core::Screen;
use reborn_graphics::{Quad, Tex};

/// Home, Settings, Display & Skin and the skin picker.
pub(crate) fn leads_to_the_picker(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Home | Screen::Settings | Screen::SettingsDisplay | Screen::Theme
    )
}

/// How far a colour must be from what is under it, of 255, to be read or only to be noticed.
const READ: f32 = 40.;
const NOTICED: f32 = 12.;
/// Points looked at along each edge of a quad.
const POINTS: usize = 5;

/// `draw` makes the layout with the given row focused, scrolled to the top.
pub(crate) fn shows_rows(skin: &Skin, count: usize, draw: impl Fn(&mut Canvas, usize)) -> bool {
    if count == 0 {
        return true;
    }
    let view = |focus| {
        let mut c = Canvas::new();
        c.rect(0., 0., WIDTH, HEIGHT, skin.bg());
        draw(&mut c, focus);
        c
    };
    let first = view(0);
    if first.rows.is_empty() {
        // Reborn's own screen inside the layout marks its focus too.
        return first.draw.iter().any(|q| q.focus_target);
    }
    let Some(focused) = first.rows.iter().find(|r| r.focused) else {
        return false;
    };
    let letters = focused.label.clone();
    let read = letters
        .clone()
        .filter(|&i| visible(skin, &first.draw, i, READ))
        .count();
    if read * 2 < letters.len().max(1) {
        return false;
    }
    if count == 1 {
        return true;
    }
    let second = view(1);
    // A list of one row shows the focused one by itself.
    let Some(plain) = second.rows.iter().find(|r| r.index == 0 && !r.focused) else {
        return true;
    };
    looks(skin, &first, focused) != looks(skin, &second, plain)
}

/// What can be seen of a row.
fn looks(skin: &Skin, c: &Canvas, row: &RowMark) -> Vec<Quad> {
    row.all
        .clone()
        .filter(|&i| visible(skin, &c.draw, i, NOTICED))
        .filter_map(|i| c.draw.get(i))
        .map(|q| Quad {
            focus_target: false,
            ..q.clone()
        })
        .collect()
}

fn letter(q: &Quad) -> bool {
    matches!(q.tex, Tex::Font(_) | Tex::Glyphs)
}

/// The colour of `q` at a point, 0 to 255 with its opacity 0 to 1; `None` when it is not known.
fn colour(skin: &Skin, q: &Quad, x: f32, y: f32) -> Option<([f32; 3], f32)> {
    let [r, g, b, a] = q.color.to_be_bytes().map(f32::from);
    match q.tex {
        _ if q.warp.is_some() => None,
        Tex::Solid => Some(([r, g, b], a / 255.)),
        Tex::Skin => {
            let along = |at: f32, size: f32, from: u16, texels: u16| {
                let texels = usize::from(texels);
                let step = (at / size * texels as f32) as usize;
                usize::from(from) + step.min(texels.saturating_sub(1))
            };
            let tx = along(x - q.x, q.w, q.src[0], q.src[2]);
            let ty = along(y - q.y, q.h, q.src[1], q.src[3]);
            let at = (ty * skin.atlas_width + tx) * 4;
            let texel = skin.atlas.get(at..at + 4)?;
            let part = |i: usize, tint: f32| f32::from(texel[i]) * tint / 255.;
            Some(([part(0, r), part(1, g), part(2, b)], part(3, a) / 255.))
        }
        _ => None,
    }
}

/// Whether quad `at` stands out by `least` from what is under it, on screen and not covered.
fn visible(skin: &Skin, quads: &[Quad], at: usize, least: f32) -> bool {
    let Some(q) = quads.get(at) else {
        return false;
    };
    let step = |i: usize| (i as f32 + 0.5) / POINTS as f32;
    (0..POINTS * POINTS).any(|i| {
        let (x, y) = (q.x + q.w * step(i % POINTS), q.y + q.h * step(i / POINTS));
        if !(0. ..WIDTH).contains(&x) || !(0. ..HEIGHT).contains(&y) {
            return false;
        }
        let covers =
            |o: &&Quad| !letter(o) && x >= o.x && x < o.x + o.w && y >= o.y && y < o.y + o.h;
        let hidden = quads[at + 1..]
            .iter()
            .filter(covers)
            .any(|o| colour(skin, o, x, y).is_some_and(|(_, a)| a > 0.95));
        if hidden {
            return false;
        }
        let own = if letter(q) {
            let [r, g, b, a] = q.color.to_be_bytes().map(f32::from);
            Some(([r, g, b], a / 255.))
        } else {
            colour(skin, q, x, y)
        };
        let Some((own, opacity)) = own else {
            return true;
        };
        let mut under = [0f32; 3];
        for o in quads[..at].iter().filter(covers) {
            let Some((c, a)) = colour(skin, o, x, y) else {
                // A cover or a soft shape: what is on it is taken to stand out.
                return opacity > 0.2;
            };
            (0..3).for_each(|i| under[i] += (c[i] - under[i]) * a);
        }
        (0..3).any(|i| (own[i] - under[i]).abs() * opacity >= least)
    })
}
