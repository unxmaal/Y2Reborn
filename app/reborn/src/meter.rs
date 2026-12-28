//! What the music sounds like now, for the playing wave (Beta 8.38): its
//! loudness in three bands, measured from the samples the output is given,
//! before the volume (the wave follows the music, not the volume), and timed
//! by the output's delay so it moves with what is heard (Bluetooth lags by a
//! fifth of a second). Three one-pole filters per frame: no spectrum.
use crate::spectrum::Analyser;
use reborn_core::{Levels, PcmFormat, Spectrum};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Levels measured, each with when it is heard, and who wants them.
#[derive(Default)]
pub(crate) struct Kept {
    levels: VecDeque<(Instant, Levels)>,
    /// When a frame last asked for the levels, and since when frames have kept asking.
    asked: Option<Instant>,
    asking_since: Option<Instant>,
    spectra: VecDeque<(Instant, Spectrum)>,
    /// When a frame last asked for the spectrum: it costs more, and few skins show it.
    asked_spectrum: Option<Instant>,
}
pub(crate) type Shared = Arc<Mutex<Kept>>;

/// Measurements kept ahead of the ear (Bluetooth: ≈ 40 blocks).
const KEPT: usize = 96;
/// Newer than this or the music stopped: no levels (the wave lies calm).
const STALE: Duration = Duration::from_millis(300);
/// No frame asked for this long (the screen is off, or nothing on it moves): nothing is measured.
const UNSEEN: Duration = Duration::from_secs(2);
/// Where bass and highs part from the mids (Hz).
const BASS_HZ: f32 = 200.;
const HIGH_HZ: f32 = 3000.;

pub(crate) struct Meter {
    shared: Shared,
    rate: u32,
    bass_a: f32,
    high_a: f32,
    low: f32,
    split: f32,
    analyser: Analyser,
}

impl Meter {
    pub(crate) fn new(shared: Shared) -> Self {
        Self {
            shared,
            rate: 0,
            bass_a: 0.,
            high_a: 0.,
            low: 0.,
            split: 0.,
            analyser: Analyser::new(),
        }
    }

    /// Measure frames just written; they are heard `delay` frames from now.
    pub(crate) fn measure(&mut self, data: &[u8], format: PcmFormat, rate: u32, delay: u64) {
        if rate == 0 || data.is_empty() {
            return;
        }
        let recent = |at: Option<Instant>| at.is_some_and(|at| at.elapsed() < UNSEEN);
        let (seen, spectrum) = (self.shared.lock()).map_or((false, false), |kept| {
            (recent(kept.asked), recent(kept.asked_spectrum))
        });
        if !(seen && spectrum) {
            self.analyser.quiet();
        }
        if !seen {
            // The next levels start from quiet, not from the music of long ago.
            (self.low, self.split) = (0., 0.);
            return;
        }
        if rate != self.rate {
            let pole = |hz: f32| 1. - (-std::f32::consts::TAU * hz / rate as f32).exp();
            (self.rate, self.bass_a, self.high_a) = (rate, pole(BASS_HZ), pole(HIGH_HZ));
        }
        self.analyser.start(rate);
        let (mut bass, mut mid, mut high, mut frames) = (0f32, 0f32, 0f32, 0f32);
        for frame in data.chunks_exact(format.bytes_per_frame()) {
            let mut sum = 0.;
            for sample in frame.chunks_exact(format.bytes_per_sample()) {
                sum += match format {
                    PcmFormat::S16LE => {
                        f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32_768.
                    }
                    PcmFormat::S24LE => {
                        let v = i32::from_le_bytes(sample.try_into().unwrap_or_default());
                        ((v << 8) >> 8) as f32 / 8_388_608.
                    }
                    PcmFormat::S32LE => {
                        i32::from_le_bytes(sample.try_into().unwrap_or_default()) as f32
                            / 2_147_483_648.
                    }
                };
            }
            let x = sum / 2.;
            self.low += self.bass_a * (x - self.low);
            self.split += self.high_a * (x - self.split);
            bass += self.low * self.low;
            mid += (self.split - self.low) * (self.split - self.low);
            high += (x - self.split) * (x - self.split);
            frames += 1.;
            if spectrum {
                self.analyser.push(x);
            }
        }
        // Loudness from quiet to loud as 0..1; the highs carry less energy.
        let level = |power: f32, floor: f32| {
            let db = 10. * (power / frames).max(1e-12).log10();
            ((db - floor) / 36.).clamp(0., 1.)
        };
        let levels = Levels {
            bass: level(bass, -45.),
            mid: level(mid, -45.),
            high: level(high, -54.),
        };
        let heard = Instant::now() + Duration::from_secs_f64(delay as f64 / f64::from(rate));
        if let Ok(mut kept) = self.shared.lock() {
            if kept.levels.len() >= KEPT {
                kept.levels.pop_front();
            }
            kept.levels.push_back((heard, levels));
            if let Some(picture) = spectrum.then(|| self.analyser.take()).flatten() {
                if kept.spectra.len() >= KEPT {
                    kept.spectra.pop_front();
                }
                kept.spectra.push_back((heard, picture));
            }
        }
    }
}

/// The levels heard now; none while nothing plays. Asking keeps the measuring on. The first asked
/// for after a while are quiet until a measurement is heard: none would tell a skin's bars that no
/// music plays, and they would stop asking.
pub(crate) fn heard_now(shared: &Shared) -> Option<Levels> {
    let now = Instant::now();
    let mut kept = shared.lock().ok()?;
    if kept.asked.is_none_or(|at| now - at >= UNSEEN) {
        kept.levels.clear();
        kept.asking_since = Some(now);
    }
    kept.asked = Some(now);
    let starting = (kept.asking_since)
        .is_some_and(|since| now - since < STALE)
        .then(Levels::default);
    newest_heard(&mut kept.levels, now).or(starting)
}

/// The spectrum heard now; asking keeps the analysing on.
pub(crate) fn spectrum_now(shared: &Shared) -> Option<Spectrum> {
    let now = Instant::now();
    let mut kept = shared.lock().ok()?;
    if kept.asked_spectrum.is_none_or(|at| now - at >= UNSEEN) {
        kept.spectra.clear();
    }
    kept.asked_spectrum = Some(now);
    newest_heard(&mut kept.spectra, now)
}

fn newest_heard<T: Copy>(kept: &mut VecDeque<(Instant, T)>, now: Instant) -> Option<T> {
    // Keep the newest measurement already heard and those still to come.
    while kept.len() > 1 && kept[1].0 <= now {
        kept.pop_front();
    }
    let &(at, levels) = kept.front()?;
    (at <= now && now - at < STALE).then_some(levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, amp: f32, rate: u32, frames: usize) -> Vec<u8> {
        (0..frames)
            .flat_map(|i| {
                let v = (amp
                    * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin()
                    * 32_767.) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect()
    }

    /// Frames have asked for the levels for a while.
    fn watched() -> Shared {
        let now = Instant::now();
        Arc::new(Mutex::new(Kept {
            asked: Some(now),
            asking_since: Some(now - STALE),
            ..Default::default()
        }))
    }

    #[test]
    fn nothing_is_measured_until_a_frame_asks_and_again_once_none_does() {
        let shared: Shared = Default::default();
        let mut meter = Meter::new(shared.clone());
        let block = tone(800., 0.5, 44_100, 1024);
        let measured = |meter: &mut Meter| {
            meter.measure(&block, PcmFormat::S16LE, 44_100, 0);
            !shared.lock().unwrap().levels.is_empty()
        };
        assert!(!measured(&mut meter), "the screen was never on");
        assert_eq!(
            heard_now(&shared),
            Some(Levels::default()),
            "quiet at first"
        );
        assert!(measured(&mut meter));
        assert!(heard_now(&shared).unwrap().mid > 0.1);
        // The screen went dark.
        shared.lock().unwrap().asked = Some(Instant::now() - UNSEEN);
        shared.lock().unwrap().levels.clear();
        assert!(!measured(&mut meter));
        assert_eq!((meter.low, meter.split), (0., 0.));
        assert_eq!(heard_now(&shared), Some(Levels::default()));
        assert!(measured(&mut meter));
    }

    #[test]
    fn bands_follow_the_music_and_loudness() {
        let shared = watched();
        let mut meter = Meter::new(shared.clone());
        let level = |meter: &mut Meter, hz: f32, amp: f32| {
            // Settle the filters, then measure.
            meter.measure(&tone(hz, amp, 44_100, 4096), PcmFormat::S16LE, 44_100, 0);
            meter.measure(&tone(hz, amp, 44_100, 2048), PcmFormat::S16LE, 44_100, 0);
            heard_now(&shared).unwrap()
        };
        let bass = level(&mut meter, 60., 0.5);
        assert!(bass.bass > bass.mid && bass.bass > bass.high, "{bass:?}");
        let mid = level(&mut meter, 800., 0.5);
        assert!(mid.mid > mid.bass && mid.mid > mid.high, "{mid:?}");
        let high = level(&mut meter, 8000., 0.5);
        assert!(high.high > high.bass, "{high:?}");
        // Quieter music, lower levels; silence, none at all.
        let quiet = level(&mut meter, 800., 0.02);
        assert!(quiet.mid < mid.mid);
        let silent = level(&mut meter, 800., 0.);
        assert_eq!(silent, Levels::default());
    }

    #[test]
    fn the_spectrum_is_measured_only_while_asked_for() {
        let shared = watched();
        let mut meter = Meter::new(shared.clone());
        let mut play = || {
            for _ in 0..8 {
                let sound = tone(800., 0.5, 44_100, 512);
                meter.measure(&sound, PcmFormat::S16LE, 44_100, 0);
            }
        };
        play();
        assert!(shared.lock().unwrap().spectra.is_empty(), "nobody asked");
        assert!(spectrum_now(&shared).is_none());
        play();
        let heard = spectrum_now(&shared).expect("asked for and heard");
        assert!(heard.bands.iter().any(|b| *b > 0.8), "{heard:?}");
        let long_ago = Instant::now() - UNSEEN;
        shared.lock().unwrap().asked_spectrum = Some(long_ago);
        shared.lock().unwrap().spectra.clear();
        play();
        assert!(shared.lock().unwrap().spectra.is_empty(), "off again");
    }

    #[test]
    fn levels_wait_for_the_output_delay_and_go_stale() {
        let shared = watched();
        let mut meter = Meter::new(shared.clone());
        // Heard half a second from now (a Bluetooth-like delay).
        meter.measure(
            &tone(800., 0.5, 44_100, 1024),
            PcmFormat::S16LE,
            44_100,
            22_050,
        );
        assert!(heard_now(&shared).is_none(), "not heard yet");
        let past = Instant::now() - Duration::from_secs(1);
        (shared.lock().unwrap().levels).push_front((past, Levels::default()));
        assert!(heard_now(&shared).is_none(), "an old one is stale");
    }
}
