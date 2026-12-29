//! More patterns of the full-screen visualizer, after the players of the late nineties: blocks, an
//! oscilloscope, a fire, a tunnel and a flight through stars. All are drawn from plain shapes.
use crate::{
    canvas::Canvas,
    theme::{color, fade, mix, HEIGHT, WIDTH},
    visual::Visual,
    visualizer::{shape, tinted, turned, BLACK, CENTRE},
    Ui,
};
use reborn_core::{BANDS, POINTS};
use std::{f32::consts::TAU, time::Instant};

const BLOCK: f32 = 25.;
const BLOCK_GAP: f32 = 4.;
pub(crate) const STACK: usize = 14;

/// One column for each band; the same bars and caps as a skin's small spectrum, in squares.
pub(crate) fn blocks(c: &mut Canvas, ui: &Ui, v: &Visual, accent: u32) {
    let own = || {
        let (low, high) = (turned(accent, -0.9), turned(accent, 0.6));
        ([low, accent, high], color::TEXT)
    };
    let look = ui.skin.as_ref().and_then(|s| s.spectrum_colors(accent));
    let ([low, middle, high], cap) = look.unwrap_or_else(own);
    let size = BLOCK - BLOCK_GAP;
    let left = ((WIDTH - BLOCK * BANDS as f32 + BLOCK_GAP) / 2.).round();
    let foot = ((HEIGHT + BLOCK * STACK as f32 - BLOCK_GAP) / 2.).round() - size;
    let hues: [u32; STACK] = std::array::from_fn(|step| {
        let up = step as f32 / (STACK - 1) as f32;
        match up < 0.5 {
            true => mix(low, middle, up * 2.),
            false => mix(middle, high, up * 2. - 1.),
        }
    });
    let steps = |level: f32| (level * STACK as f32).round() as usize;
    let full = v.bars.iter().map(|bar| steps(*bar)).min().unwrap_or(0);
    let (x, y) = (
        |band| left + BLOCK * band as f32,
        |step| foot - BLOCK * step as f32,
    );
    // The dark blocks: a strip for each row that has any, cut by the gaps between the columns.
    let wide = BLOCK * BANDS as f32 - BLOCK_GAP;
    for (step, hue) in hues.into_iter().enumerate().skip(full) {
        c.rect(left, y(step), wide, size, mix(BLACK, hue, 0.1));
    }
    let tall = BLOCK * STACK as f32;
    for band in 1..BANDS {
        c.rect(x(band) - BLOCK_GAP, y(STACK - 1), BLOCK_GAP, tall, BLACK);
    }
    for (band, (bar, peak)) in v.bars.iter().zip(v.caps).enumerate() {
        let (lit, top) = (steps(*bar), steps(peak));
        for (step, hue) in hues.into_iter().enumerate().take(lit) {
            c.rect(x(band), y(step), size, size, hue);
        }
        if top > lit {
            c.rect(x(band), y(top - 1), size, size, cap);
        }
    }
}

/// The waveform across the screen, the last ones fading behind it.
pub(crate) fn scope(c: &mut Canvas, v: &Visual, accent: u32) {
    let (cool, warm) = (turned(accent, -0.9), turned(accent, 0.6));
    let faint = mix(BLACK, accent, 0.16);
    for i in 1..8 {
        c.rect(WIDTH / 8. * i as f32, 0., 1., HEIGHT, faint);
    }
    for i in 1..6 {
        c.rect(0., HEIGHT / 6. * i as f32, WIDTH, 1., faint);
    }
    let step = WIDTH / (POINTS - 1) as f32;
    let y = |value: f32| CENTRE[1] - value.clamp(-1., 1.) * (HEIGHT / 2. - 12.);
    let waves = v
        .waves
        .iter()
        .rev()
        .chain([&v.wave()])
        .copied()
        .collect::<Vec<_>>();
    let newest = waves.len() - 1;
    for (age, wave) in waves.iter().enumerate() {
        let (now, shade) = (age == newest, 0.12 + 0.13 * age as f32);
        let half = if now { 2.2 } else { 1.5 };
        // Both edges of the line at each point, square to its direction there.
        let edges: [[[f32; 2]; 2]; POINTS] = std::array::from_fn(|i| {
            let (last, next) = (i.saturating_sub(1), (i + 1).min(POINTS - 1));
            let (dx, dy) = (step * (next - last) as f32, y(wave[next]) - y(wave[last]));
            let long = dx.hypot(dy);
            let (sx, sy) = (half * dy / long, half * dx / long);
            let (x, y) = (step * i as f32, y(wave[i]));
            [[x + sx, y - sy], [x - sx, y + sy]]
        });
        for i in 0..POINTS - 1 {
            let hue = mix(cool, warm, i as f32 / POINTS as f32);
            let loud = (wave[i].abs() + wave[i + 1].abs()).min(1.);
            let tint = match now {
                true => mix(hue, color::TEXT, 0.25 + 0.5 * loud),
                false => mix(BLACK, hue, shade),
            };
            let (from, to) = (edges[i], edges[i + 1]);
            let mut corners = [from[0], to[0], to[1], from[1]];
            if !convex(&corners) {
                // A turn sharper than the line is wide: this part keeps its own direction.
                let (x, a, b) = (step * i as f32, y(wave[i]), y(wave[i + 1]));
                let long = step.hypot(b - a);
                let (sx, sy) = (half * (b - a) / long, half * step / long);
                let end = x + step;
                corners = [
                    [x + sx, a - sy],
                    [end + sx, b - sy],
                    [end - sx, b + sy],
                    [x - sx, a + sy],
                ];
            }
            shape(c, corners, tint);
        }
    }
}

/// Whether the corners go round in one direction: another shape cannot be drawn in one piece.
pub(crate) fn convex(p: &[[f32; 2]; 4]) -> bool {
    let turn = |i: usize| {
        let (a, b, c) = (p[i], p[(i + 1) % 4], p[(i + 2) % 4]);
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
    };
    (0..4).all(|i| turn(i) > 0.) || (0..4).all(|i| turn(i) < 0.)
}

const WIDE: usize = 24;
const TALL: usize = 12;
/// The fire moves on this often a second.
const FLICKER: f32 = 1. / 30.;

/// Heat that rises from the bottom row and cools; the bands feed it from left to right.
#[derive(Default)]
pub(crate) struct Fire {
    heat: [[f32; WIDE + 1]; TALL + 1],
    at: Option<Instant>,
    owed: f32,
    chance: u32,
}
impl Fire {
    pub(crate) fn burns(&self) -> bool {
        self.heat.iter().flatten().any(|h| *h > 0.)
    }
    /// 0 to 1, the same after every start.
    fn chance(&mut self) -> f32 {
        self.chance = self
            .chance
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.chance >> 8) as f32 / (1 << 24) as f32
    }
    fn step(&mut self, bars: &[f32; BANDS]) {
        for row in 0..TALL {
            for x in 0..=WIDE {
                // Each part licks to one side or the other, and one cools sooner than its neighbour.
                let lean = (self.chance() * 3.) as usize;
                let from = (x + lean).saturating_sub(1).min(WIDE);
                let cool = 0.012 + 0.09 * self.chance();
                let below = &self.heat[row + 1];
                let sides = below[from.saturating_sub(1)] + below[(from + 1).min(WIDE)];
                self.heat[row][x] = ((sides + 2. * below[from]) / 4. - cool).max(0.);
            }
        }
        for x in 0..=WIDE {
            let level = bars[x * (BANDS - 1) / WIDE];
            let want = level * (0.7 + 0.9 * self.chance());
            let fuel = &mut self.heat[TALL][x];
            *fuel += (want - *fuel) * 0.45;
            if *fuel < 0.01 {
                *fuel = 0.;
            }
        }
    }
    fn pass(&mut self, bars: &[f32; BANDS]) {
        let now = crate::titles::now();
        let last = self.at.replace(now).unwrap_or(now);
        self.owed += now.duration_since(last).as_secs_f32().min(0.25);
        while self.owed >= FLICKER {
            self.owed -= FLICKER;
            self.step(bars);
        }
    }
}

pub(crate) fn fire(c: &mut Canvas, fire: &mut Fire, v: &Visual) {
    fire.pass(&v.bars);
    // The row that feeds it lies below the screen.
    let (w, h) = (WIDTH / WIDE as f32, HEIGHT / (TALL as f32 - 0.8));
    let glow = |heat: f32| {
        let steps = [BLACK, 0x7A12_08FF, 0xE850_10FF, 0xFFC0_38FF, 0xFFF6_D8FF];
        let at = (heat * 4.).clamp(0., 3.999);
        mix(steps[at as usize], steps[at as usize + 1], at.fract())
    };
    for row in 0..TALL {
        for x in 0..WIDE {
            let (above, below) = (&fire.heat[row], &fire.heat[row + 1]);
            let heat = [above[x], above[x + 1], below[x + 1], below[x]];
            if heat.iter().all(|h| *h <= 0.) {
                continue;
            }
            let (l, t) = (w * x as f32, h * row as f32);
            let corners = [[l, t], [l + w, t], [l + w, t + h], [l, t + h]];
            tinted(c, corners, heat.map(glow));
        }
    }
}

const SIDES: usize = 20;
const RINGS: i32 = 9;
/// A colour comes again after as many rings.
const REPEAT: i32 = 4;

/// Rings that come towards the eye, each larger than the one behind it.
pub(crate) fn tunnel(c: &mut Canvas, v: &Visual, accent: u32) {
    let (cool, warm) = (turned(accent, -1.), turned(accent, 0.25));
    let along = v.travel * REPEAT as f32;
    let (passed, part) = (along.floor() as i32, along.fract());
    let bend = 0.22 * v.turns[0].sin();
    let radius = |ring: i32| 9. * 1.52f32.powf(ring as f32 + part);
    let edge = |ring: i32, side: usize| {
        let (depth, r) = (ring as f32 + part, radius(ring));
        let angle = TAU * side as f32 / SIDES as f32 + bend * depth;
        let (sin, cos) = angle.sin_cos();
        [CENTRE[0] + r * cos, CENTRE[1] + r * sin]
    };
    let light = |ring: i32, side: usize| {
        let angle = TAU * (side % SIDES) as f32 / SIDES as f32;
        let own = TAU * (ring - passed).rem_euclid(REPEAT) as f32 / REPEAT as f32;
        let waves = (own + 2. * angle).sin() + (2. * own - 3. * angle + v.turns[1]).sin();
        let value = (0.5 + 0.35 * waves).clamp(0., 1.);
        let near = ((ring as f32 + part) / RINGS as f32).clamp(0., 1.);
        let band = side % SIDES * (BANDS - 1) / SIDES;
        let level = v.past(near).max(v.bars[band] * 0.8);
        let hue = match value < 0.5 {
            true => mix(cool, accent, value * 2.),
            false => mix(accent, warm, value * 2. - 1.),
        };
        mix(
            BLACK,
            hue,
            near.sqrt() * (0.25 + 1.1 * level).min(1.) * (0.15 + 0.85 * value),
        )
    };
    let corner = CENTRE[0].hypot(CENTRE[1]);
    for ring in 0..RINGS {
        // A side of a ring comes nearer to the middle than its ends.
        if radius(ring) * (TAU / SIDES as f32 / 2.).cos() > corner {
            break;
        }
        for side in 0..SIDES {
            let places = [
                (ring, side),
                (ring, side + 1),
                (ring + 1, side + 1),
                (ring + 1, side),
            ];
            let corners = places.map(|(r, s)| edge(r, s));
            tinted(c, corners, places.map(|(r, s)| light(r, s)));
        }
    }
}

const STARS: usize = 150;

/// A flight through stars; the beat gives it speed, and each star listens to a band.
pub(crate) fn stars(c: &mut Canvas, v: &Visual, accent: u32) {
    let [cx, cy] = CENTRE;
    let (cool, warm) = (turned(accent, -0.9), turned(accent, 0.6));
    c.glow(cx, cy, 120., 90., mix(BLACK, accent, 0.05 + 0.25 * v.push));
    for i in 0..STARS {
        let part = |salt: u32| {
            let mut n = (i as u32 + 1).wrapping_mul(0x9E37_79B1) ^ salt.wrapping_mul(0x85EB_CA77);
            n = (n ^ n >> 15).wrapping_mul(0x2C1B_3C6D);
            n = (n ^ n >> 12).wrapping_mul(0x297A_2D39);
            ((n ^ n >> 15) >> 8) as f32 / (1 << 24) as f32
        };
        let (angle, off) = (TAU * part(1), 0.1 + 0.9 * part(2));
        let far = (part(3) + 1. - v.travel).fract();
        let (sin, cos) = angle.sin_cos();
        let at = |far: f32| 70. * off / far.max(0.01);
        let head = at(far);
        let (x, y) = (cx + head * cos, cy + head * sin);
        if !(-20. ..WIDTH + 20.).contains(&x) || !(-20. ..HEIGHT + 20.).contains(&y) {
            continue;
        }
        let near = 1. - far;
        let level = v.bars[i % BANDS];
        let hue = mix(mix(cool, warm, part(4)), color::TEXT, 0.35 + 0.65 * level);
        let half = 0.7 + 2.2 * near * near;
        let tail = at(far + 0.01 + 0.06 * v.push).min(head - 2. * half);
        let (tx, ty) = (cx + tail * cos, cy + tail * sin);
        let (sx, sy) = (half * sin, half * cos);
        let corners = [
            [x + sx, y - sy],
            [x - sx, y + sy],
            [tx - sx * 0.4, ty + sy * 0.4],
            [tx + sx * 0.4, ty - sy * 0.4],
        ];
        // It comes out of the dark, and its tail goes back into it.
        let light = (near * 1.6).min(1.) * (0.4 + 0.6 * level);
        let [front, back] = [light, light * 0.15].map(|a| fade(hue, a));
        tinted(c, corners, [front, front, back, back]);
    }
}
