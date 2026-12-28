//! Turns the samples being played into bars and a waveform, 25 times a second of sound.
use reborn_core::{Spectrum, BANDS, POINTS};
use std::f32::consts::{PI, TAU};

const SIZE: usize = 1024;
/// Samples averaged into one point of the waveform.
const PER_POINT: usize = 8;
const LOWEST_HZ: f32 = 50.;
const HIGHEST_HZ: f32 = 16_000.;
/// Quieter than this is an empty bar (dB below full scale).
const FLOOR_DB: f32 = 54.;
/// Music holds less energy towards the highs: each bar up is helped by this much.
const TILT_DB: f32 = 1.3;

pub(crate) struct Analyser {
    rate: u32,
    /// Frames averaged into one sample, so that 96 and 192 kHz cost the same.
    step: usize,
    sum: f32,
    summed: usize,
    ring: Vec<f32>,
    at: usize,
    fresh: usize,
}

impl Analyser {
    pub(crate) fn new() -> Self {
        Self {
            rate: 0,
            step: 1,
            sum: 0.,
            summed: 0,
            ring: vec![0.; SIZE],
            at: 0,
            fresh: 0,
        }
    }

    pub(crate) fn start(&mut self, rate: u32) {
        if self.rate != rate {
            self.quiet();
            self.rate = rate;
            self.step = (rate as usize / 44_100).max(1);
        }
    }

    pub(crate) fn quiet(&mut self) {
        self.ring.fill(0.);
        (self.sum, self.summed, self.at, self.fresh) = (0., 0, 0, 0);
    }

    pub(crate) fn push(&mut self, sample: f32) {
        self.sum += sample;
        self.summed += 1;
        if self.summed == self.step {
            self.ring[self.at] = self.sum / self.step as f32;
            self.at = (self.at + 1) % SIZE;
            self.fresh += 1;
            (self.sum, self.summed) = (0., 0);
        }
    }

    /// The picture of the newest samples, when a twenty-fifth of a second is new.
    pub(crate) fn take(&mut self) -> Option<Spectrum> {
        let rate = self.rate as usize / self.step;
        if self.fresh < rate / 25 {
            return None;
        }
        self.fresh = 0;
        let sample = |i: usize| self.ring[(self.at + i) % SIZE];
        let mut wave = [0.; POINTS];
        let from = SIZE - POINTS * PER_POINT;
        for (i, point) in wave.iter_mut().enumerate() {
            let sum: f32 = (0..PER_POINT)
                .map(|j| sample(from + i * PER_POINT + j))
                .sum();
            *point = (sum / PER_POINT as f32).clamp(-1., 1.);
        }
        let mut re: Vec<f32> = (0..SIZE)
            .map(|i| sample(i) * (0.5 - 0.5 * (TAU * i as f32 / SIZE as f32).cos()))
            .collect();
        let mut im = vec![0.; SIZE];
        fft(&mut re, &mut im);
        let bin = |hz: f32| (hz * SIZE as f32 / rate as f32).round() as usize;
        let edge = |i: usize| {
            bin(LOWEST_HZ * (HIGHEST_HZ / LOWEST_HZ).powf(i as f32 / BANDS as f32))
                .clamp(1, SIZE / 2 - 1)
        };
        let mut bands = [0.; BANDS];
        for (i, band) in bands.iter_mut().enumerate() {
            let power = (edge(i)..edge(i + 1).max(edge(i) + 1))
                .map(|k| re[k] * re[k] + im[k] * im[k])
                .fold(0., f32::max);
            // A full-scale tone reads 0 dB: half the samples, halved again by the window.
            let db = 20. * (power.sqrt() * 4. / SIZE as f32).max(1e-6).log10();
            *band = ((db + TILT_DB * i as f32 + FLOOR_DB) / FLOOR_DB).clamp(0., 1.);
        }
        Some(Spectrum { bands, wave })
    }
}

/// In place, radix 2; the length is a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        let (sin, cos) = (-PI / half as f32).sin_cos();
        for start in (0..n).step_by(half * 2) {
            let (mut wr, mut wi) = (1f32, 0f32);
            for a in start..start + half {
                let b = a + half;
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                (re[a], im[a]) = (re[a] + tr, im[a] + ti);
                (wr, wi) = (wr * cos - wi * sin, wr * sin + wi * cos);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(rate: u32, hz: f32, amp: f32) -> Spectrum {
        let mut a = Analyser::new();
        a.start(rate);
        for i in 0..rate / 5 {
            a.push(amp * (TAU * hz * i as f32 / rate as f32).sin());
        }
        a.take().expect("a fifth of a second is enough")
    }

    fn loudest(s: &Spectrum) -> usize {
        (0..BANDS)
            .max_by(|a, b| s.bands[*a].total_cmp(&s.bands[*b]))
            .unwrap()
    }

    #[test]
    fn a_tone_stands_at_its_place_at_every_rate() {
        for rate in [44_100, 48_000, 96_000, 192_000] {
            let places = [100., 400., 1600., 6400.].map(|hz| loudest(&heard(rate, hz, 0.1)));
            assert!(places.windows(2).all(|p| p[0] < p[1]), "{rate}: {places:?}");
            let octaves = |hz: f32| (hz / LOWEST_HZ).ln() / (HIGHEST_HZ / LOWEST_HZ).ln();
            let want = (octaves(1600.) * BANDS as f32) as usize;
            assert!(places[2].abs_diff(want) <= 1, "{rate}: {places:?} {want}");
        }
    }

    #[test]
    fn louder_stands_higher_and_silence_is_empty() {
        let at = |amp| heard(44_100, 1000., amp).bands[loudest(&heard(44_100, 1000., 0.1))];
        assert!(at(0.5) > at(0.05) && at(0.05) > at(0.005));
        assert_eq!(heard(44_100, 1000., 0.), Spectrum::default());
    }

    #[test]
    fn the_waveform_is_the_newest_sound() {
        let s = heard(44_100, 200., 0.5);
        let top = s.wave.iter().copied().fold(0., f32::max);
        let low = s.wave.iter().copied().fold(0., f32::min);
        assert!((0.45..=0.5).contains(&top) && (-0.5..=-0.45).contains(&low));
    }

    #[test]
    fn nothing_new_gives_no_picture() {
        let mut a = Analyser::new();
        a.start(44_100);
        (0..1000).for_each(|_| a.push(0.1));
        assert!(a.take().is_none(), "less than a twenty-fifth of a second");
        (0..1000).for_each(|_| a.push(0.1));
        assert!(a.take().is_some());
        assert!(a.take().is_none());
    }
}
