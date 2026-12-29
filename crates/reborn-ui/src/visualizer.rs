//! The full-screen visualizers, after the patterns of HYPE (Joshua Davis): shapes on orbits round
//! the cover, and a grid of hexagons through which the music spreads.
use crate::{
    canvas::Canvas,
    components, maskdata as mask,
    theme::{color, mix, HEIGHT, WIDTH},
    visual::Visual,
    visual_patterns as patterns, Ui,
};
use reborn_core::{Action, AppModel, Effect, Screen, BANDS};
use reborn_graphics::{Quad, Tex, Warp};
use std::f32::consts::{PI, TAU};

/// In the order in which songs bring them and Select goes through them.
const PATTERNS: [(&str, Pattern); 7] = [
    ("blocks", Pattern::Blocks),
    ("orbits", Pattern::Orbits),
    ("scope", Pattern::Scope),
    ("hexagons", Pattern::Hexagons),
    ("fire", Pattern::Fire),
    ("tunnel", Pattern::Tunnel),
    ("stars", Pattern::Stars),
];
/// The patterns' names, for previews.
pub fn visualizer_names() -> impl Iterator<Item = &'static str> {
    PATTERNS.iter().map(|(name, _)| *name)
}
#[derive(Clone, Copy)]
enum Pattern {
    Blocks,
    Orbits,
    Scope,
    Hexagons,
    Fire,
    Tunnel,
    Stars,
}
pub(crate) const BLACK: u32 = 0x0000_00FF;
pub(crate) const CENTRE: [f32; 2] = [WIDTH / 2., HEIGHT / 2.];
/// The round cover's radius.
const COVER: f32 = 62.;
/// A hexagon's radius, and the gap between two.
const CELL: f32 = 24.;
const GAP: f32 = 3.;

impl Ui {
    pub(crate) fn visualizer_menu(&mut self, m: &mut AppModel, key: &str) -> Option<Effect> {
        if key != "visualizer" || m.screen != Screen::NowPlaying {
            return None;
        }
        self.visual_opened();
        Self::go(m, Screen::Visualizer, "");
        Some(Effect::None)
    }

    /// The chosen pattern; none chosen: each song brings the next one.
    fn pattern(&self, m: &AppModel) -> usize {
        let chosen = |(name, _): &(&str, Pattern)| *name == m.navigation.filter;
        let at = PATTERNS.iter().position(chosen);
        at.unwrap_or_else(|| self.visual_songs(m) % PATTERNS.len())
    }

    /// Select shows the next one, and that stays.
    pub(crate) fn visualizer_action(&mut self, m: &mut AppModel, action: Action) -> Option<Effect> {
        if m.screen != Screen::Visualizer || !self.page_takes_keys(m) {
            return None;
        }
        if action != Action::Select {
            return None;
        }
        let next = (self.pattern(m) + 1) % PATTERNS.len();
        m.navigation.filter = PATTERNS[next].0.into();
        Some(Effect::None)
    }
}

pub(crate) fn draw(c: &mut Canvas, ui: &Ui, m: &AppModel, has_art: bool) {
    let v = ui.visual_now();
    c.visual = true;
    c.animated |= ui.wave_levels().is_some() || v.moves();
    c.rect(0., 0., WIDTH, HEIGHT, BLACK);
    let accent = ui.cover_accent();
    match PATTERNS[ui.pattern(m)].1 {
        Pattern::Blocks => patterns::blocks(c, ui, &v, accent),
        Pattern::Orbits => orbits(c, m, &v, accent, has_art),
        Pattern::Scope => patterns::scope(c, &v, accent),
        Pattern::Hexagons => hexagons(c, &v, accent),
        Pattern::Fire => {
            let mut fire = ui.fire.borrow_mut();
            patterns::fire(c, &mut fire, &v);
            c.animated |= fire.burns();
        }
        Pattern::Tunnel => patterns::tunnel(c, &v, accent),
        Pattern::Stars => patterns::stars(c, &v, accent),
    }
}

fn orbits(c: &mut Canvas, m: &AppModel, v: &Visual, accent: u32, has_art: bool) {
    let [cx, cy] = CENTRE;
    let (warm, cool) = (turned(accent, 0.6), turned(accent, -0.9));
    let (bass, highs) = (v.push, v.level(13..BANDS));
    let reach = 190. + 50. * bass;
    c.glow(cx, cy, reach, reach, mix(BLACK, accent, 0.18 + 0.3 * bass));
    // The spectrum stands round the cover, mirrored, so that it closes.
    let foot = COVER + 8. + 8. * bass;
    let count = BANDS * 2;
    for i in 0..count {
        let band = i.min(count - 1 - i);
        let angle = v.turns[0] + TAU * (i as f32 + 0.5) / count as f32;
        let long = 3. + 46. * v.bars[band];
        let tint = mix(warm, accent, band as f32 / BANDS as f32);
        ray(c, angle, foot, foot + long, 5., tint);
    }
    // Three rings of discs run against each other; the outermost draws a tail.
    let rings = [
        (9, 126., 30., 7., 3..9, cool),
        (6, 158., 44., 11., 0..4, warm),
        (14, 204., 60., 4., 11..BANDS, accent),
    ];
    for (ring, (n, radius, push, size, bands, tint)) in rings.into_iter().enumerate() {
        let level = v.level(bands);
        let r = radius + push * bass;
        for i in 0..n {
            let angle = v.turns[ring + 1] + TAU * i as f32 / n as f32;
            let back = if ring % 2 == 0 { 0.06 } else { -0.06 };
            let tail = if ring == 2 { 5 } else { 1 };
            for step in (0..tail).rev() {
                let (sin, cos) = (angle + back * step as f32).sin_cos();
                let shade = mix(tint, BLACK, 0.2 * step as f32 + 0.35 * (1. - level));
                let size = size * (0.6 + 0.9 * level) * (1. - 0.12 * step as f32);
                dot(c, cx + r * cos, cy + r * sin, size, shade);
            }
        }
    }
    let r = COVER * (1. + 0.05 * bass);
    dot(c, cx, cy, r + 3., mix(accent, color::TEXT, highs));
    let square = r * 2.;
    if has_art {
        // The cover's corners go: only the circle inside it is drawn.
        round_cover(c, r);
    } else {
        let track = m.current();
        components::placeholder_of(c, cx - r, cy - r, square, r, 0, track);
    }
}

/// The cover as a circle: strips two pixels tall, each as wide as the circle there.
fn round_cover(c: &mut Canvas, r: f32) {
    const TALL: f32 = 2.;
    let [cx, cy] = CENTRE;
    let part = |pixels: f32| (pixels / (2. * r) * reborn_graphics::CROP_UNIT).round() as u16;
    let (r, half_strips) = (r.round(), (r.round() / TALL) as i32);
    for i in -half_strips..half_strips {
        let y = i as f32 * TALL;
        let off = y + TALL / 2.;
        let half = (r * r - off * off).max(1.).sqrt().round();
        c.draw.push(Quad {
            tex: Tex::Art,
            src: [part(r - half), part(r + y), part(2. * half), part(TALL)],
            ..Quad::rect(cx - half, cy + y, 2. * half, TALL, color::TEXT)
        });
    }
}

fn hexagons(c: &mut Canvas, v: &Visual, accent: u32) {
    let (near, cool) = (turned(accent, 0.25), turned(accent, -1.1));
    let (across, down) = (CELL * 1.5, CELL * 3f32.sqrt());
    let far = (WIDTH / 2.).hypot(HEIGHT / 2.);
    for column in -7i32..=7 {
        let shift = if column % 2 == 0 { 0. } else { down / 2. };
        for row in -5i32..=5 {
            let (dx, dy) = (column as f32 * across, row as f32 * down + shift);
            if dy.abs() > HEIGHT / 2. + CELL {
                continue;
            }
            let away = dx.hypot(dy) / far;
            // The beat runs outwards; round the middle each direction has its own band.
            let beat = v.past(away);
            let side = (dy.atan2(dx).abs() / PI * (BANDS - 1) as f32) as usize;
            let level = (beat * (1. - 0.4 * away)).max(v.bars[side] * 0.75);
            let hue = mix(mix(near, accent, away * 3.), cool, away * 1.6 - 0.6);
            let lit = mix(hue, color::TEXT, (level - 0.75).max(0.) * 1.6);
            let shade = mix(BLACK, lit, 0.1 + 0.9 * level);
            let size = (CELL - GAP) * (0.72 + 0.28 * level);
            hexagon(c, CENTRE[0] + dx, CENTRE[1] + dy, size, shade);
        }
    }
}

/// Flat on top, in two halves.
fn hexagon(c: &mut Canvas, x: f32, y: f32, r: f32, tint: u32) {
    let (h, w) = (r * 3f32.sqrt() / 2., r / 2.);
    let (left, right) = ([x - r, y], [x + r, y]);
    shape(c, [[x - w, y - h], [x + w, y - h], right, left], tint);
    shape(c, [left, right, [x + w, y + h], [x - w, y + h]], tint);
}

/// A bar that points away from the middle of the screen.
fn ray(c: &mut Canvas, angle: f32, from: f32, to: f32, wide: f32, tint: u32) {
    let (sin, cos) = angle.sin_cos();
    let at = |along: f32, side: f32| {
        [
            CENTRE[0] + along * cos - side * sin,
            CENTRE[1] + along * sin + side * cos,
        ]
    };
    let w = wide / 2.;
    shape(c, [at(from, -w), at(to, -w), at(to, w), at(from, w)], tint);
}

pub(crate) fn shape(c: &mut Canvas, corners: [[f32; 2]; 4], tint: u32) {
    tinted(c, corners, [tint; 4]);
}

/// A colour for each corner, and what lies between them.
pub(crate) fn tinted(c: &mut Canvas, corners: [[f32; 2]; 4], colors: [u32; 4]) {
    let least = |i: usize| corners.iter().map(|p| p[i]).fold(f32::MAX, f32::min);
    let most = |i: usize| corners.iter().map(|p| p[i]).fold(f32::MIN, f32::max);
    let (x, y) = (least(0), least(1));
    c.draw.push(Quad {
        warp: Some(Warp { corners, colors }),
        ..Quad::rect(x, y, most(0) - x, most(1) - y, colors[0])
    });
}

fn dot(c: &mut Canvas, x: f32, y: f32, r: f32, tint: u32) {
    c.masked(mask::DISC, x - r, y - r, 2. * r, 2. * r, tint);
}

/// `color` with its hue turned by `angle` (radians); greys stay grey.
pub(crate) fn turned(color: u32, angle: f32) -> u32 {
    let (sin, cos) = angle.sin_cos();
    let rgb = [24, 16, 8].map(|shift| (color >> shift & 0xFF) as f32);
    let (a, b) = ((1. - cos) / 3., sin / 3f32.sqrt());
    let part = |i: usize| {
        let (one, two) = (rgb[(i + 1) % 3], rgb[(i + 2) % 3]);
        let v = rgb[i] * (cos + a) + one * (a - b) + two * (a + b);
        v.round().clamp(0., 255.) as u32
    };
    part(0) << 24 | part(1) << 16 | part(2) << 8 | (color & 0xFF)
}

#[cfg(test)]
#[path = "visualizer_tests.rs"]
mod tests;
