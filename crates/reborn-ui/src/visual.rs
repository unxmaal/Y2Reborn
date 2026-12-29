//! The bars and the waveform of a skin's `visual` element: how they move between two frames.
use crate::Ui;
use reborn_core::{AppModel, Spectrum, BANDS, POINTS};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

/// A bar falls its whole height in this many seconds.
const FALL: f32 = 0.6;
/// A cap rests this long where the bar left it, then falls ever faster.
const CAP_RESTS: f32 = 0.35;
const CAP_PULL: f32 = 2.5;
const WAVES: usize = 3;
const BEATS: usize = 24;
const BEAT: f32 = 0.05;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Visual {
    heard: Option<Spectrum>,
    pub bars: [f32; BANDS],
    pub caps: [f32; BANDS],
    /// Seconds since a bar last pushed its cap up.
    left: [f32; BANDS],
    at: Option<Instant>,
    /// How far the visualizer's spectrum and its three rings have turned.
    pub turns: [f32; 4],
    /// The bass, up at once and back slowly: it pushes the rings out.
    pub push: f32,
    /// The newest beats, one each `BEAT` seconds, for what runs across the screen.
    beats: [f32; BEATS],
    since: f32,
    /// The last waveforms, newest first, one each `BEAT` seconds.
    pub waves: [[f32; POINTS]; WAVES],
    /// How far a flight has come, 0 to 1 and again; the beat gives it speed.
    pub travel: f32,
    /// The song the visualizer last showed, and how many came since it was opened.
    song: Option<u64>,
    songs: usize,
}

impl Default for Visual {
    fn default() -> Self {
        Self {
            heard: None,
            bars: [0.; BANDS],
            caps: [0.; BANDS],
            left: [0.; BANDS],
            at: None,
            turns: [0.; 4],
            push: 0.,
            beats: [0.; BEATS],
            since: 0.,
            waves: [[0.; POINTS]; WAVES],
            travel: 0.,
            song: None,
            songs: 0,
        }
    }
}

impl Visual {
    pub(crate) fn wave(&self) -> [f32; POINTS] {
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

    fn spin(&mut self, seconds: f32) {
        let bass = self.level(0..4);
        self.push = bass.max(self.push - seconds / FALL);
        let (mids, highs) = (self.level(5..12), self.level(13..BANDS));
        let speeds = [
            0.12,
            0.3 + 0.9 * mids,
            -0.25 - 0.8 * bass,
            0.2 + 2.2 * highs,
        ];
        for (turn, speed) in self.turns.iter_mut().zip(speeds) {
            *turn = (*turn + speed * seconds) % std::f32::consts::TAU;
        }
        self.travel = (self.travel + (0.06 + 0.5 * self.push) * seconds).fract();
        self.since += seconds;
        while self.since >= BEAT {
            self.since -= BEAT;
            self.beats.rotate_right(1);
            self.beats[0] = self.push;
            self.waves.rotate_right(1);
            self.waves[0] = self.wave();
        }
    }

    /// How many songs came since `opened`, this one left out. None at all changes nothing.
    fn songs(&mut self, song: Option<u64>) -> usize {
        if song.is_some() && song != self.song {
            self.songs += usize::from(self.song.is_some());
            self.song = song;
        }
        self.songs
    }

    /// The mean of some bars.
    pub(crate) fn level(&self, bands: std::ops::Range<usize>) -> f32 {
        let bars = &self.bars[bands];
        bars.iter().sum::<f32>() / bars.len().max(1) as f32
    }

    /// The beat as it was a while ago: 0 is now, 1 the oldest kept.
    pub(crate) fn past(&self, age: f32) -> f32 {
        self.beats[((age * (BEATS - 1) as f32) as usize).min(BEATS - 1)]
    }

    pub(crate) fn moves(&self) -> bool {
        self.heard.is_some() || self.caps.iter().chain(&self.beats).any(|v| *v > 0.)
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

    /// The visualizer counts songs from here.
    pub(crate) fn visual_opened(&mut self) {
        let visual = self.visual.get_mut();
        (visual.song, visual.songs) = (None, 0);
    }

    pub(crate) fn visual_songs(&self, m: &AppModel) -> usize {
        let song = m.current().map(|track| {
            let mut hasher = DefaultHasher::new();
            track.path.hash(&mut hasher);
            hasher.finish()
        });
        self.visual.borrow_mut().songs(song)
    }

    pub(crate) fn visual_now(&self) -> Visual {
        let mut visual = self.visual.borrow_mut();
        let now = crate::titles::now();
        let last = visual.at.replace(now).unwrap_or(now);
        let seconds = now.duration_since(last).as_secs_f32().min(0.25);
        visual.step(seconds);
        if visual.moves() {
            visual.spin(seconds);
        }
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
