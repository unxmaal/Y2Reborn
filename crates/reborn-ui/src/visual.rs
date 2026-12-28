//! The bars and the waveform of a skin's `visual` element: how they move between two frames.
use crate::Ui;
use reborn_core::{Spectrum, BANDS};
use std::time::Instant;

/// A bar falls its whole height in this many seconds.
const FALL: f32 = 0.6;
/// A cap rests this long where the bar left it, then falls ever faster.
const CAP_RESTS: f32 = 0.35;
const CAP_PULL: f32 = 2.5;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Visual {
    heard: Option<Spectrum>,
    pub bars: [f32; BANDS],
    pub caps: [f32; BANDS],
    /// Seconds since a bar last pushed its cap up.
    left: [f32; BANDS],
    at: Option<Instant>,
}

impl Visual {
    pub(crate) fn wave(&self) -> [f32; reborn_core::POINTS] {
        self.heard.unwrap_or_default().wave
    }

    fn step(&mut self, seconds: f32) {
        let target = self.heard.unwrap_or_default().bands;
        for (i, want) in target.into_iter().enumerate() {
            self.bars[i] = want.max(self.bars[i] - seconds / FALL).clamp(0., 1.);
            if self.bars[i] >= self.caps[i] {
                (self.caps[i], self.left[i]) = (self.bars[i], 0.);
            } else {
                self.left[i] += seconds;
                let falling = (self.left[i] - CAP_RESTS).max(0.);
                self.caps[i] = (self.caps[i] - CAP_PULL * falling * seconds).max(self.bars[i]);
            }
        }
    }

    pub(crate) fn moves(&self) -> bool {
        self.heard.is_some() || self.caps.iter().any(|cap| *cap > 0.)
    }
}

impl Ui {
    /// The music's spectrum as heard now (none while nothing plays).
    pub fn set_spectrum(&mut self, spectrum: Option<Spectrum>) {
        self.visual.get_mut().heard = spectrum;
    }

    /// Whether the last frame showed it: only then is it worth measuring.
    pub fn shows_spectrum(&self) -> bool {
        self.skin_visual.get()
    }

    pub(crate) fn visual_now(&self) -> Visual {
        let mut visual = self.visual.borrow_mut();
        let now = Instant::now();
        let last = visual.at.replace(now).unwrap_or(now);
        visual.step(now.duration_since(last).as_secs_f32().min(0.25));
        *visual
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_rise_at_once_and_fall_and_their_caps_follow_later() {
        let mut v = Visual::default();
        let mut loud = Spectrum::default();
        loud.bands[3] = 0.9;
        v.heard = Some(loud);
        v.step(0.01);
        assert_eq!((v.bars[3], v.caps[3], v.bars[4]), (0.9, 0.9, 0.));
        v.heard = None;
        v.step(0.1);
        assert!(v.bars[3] < 0.8 && v.caps[3] == 0.9, "{v:?}");
        assert!(v.moves());
        let steps = (0..100).take_while(|_| {
            v.step(0.06);
            v.moves()
        });
        assert!(steps.count() < 30, "at rest within two seconds: {v:?}");
        assert_eq!((v.bars, v.caps), ([0.; BANDS], [0.; BANDS]));
    }
}
