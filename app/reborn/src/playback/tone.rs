//! The timer's tone: a sink and a thread of its own, on the output the player uses, while the
//! player's own output is closed.
use super::{dac_volume, open_alsa};
use reborn_audio::{AlsaSink, AudioSink};
use reborn_core::{volume_gain, AudioOutput, BluetoothPcm, PcmFormat};
use reborn_observability::{Level, Observer};
use serde_json::json;
use std::{
    f64::consts::TAU,
    sync::{
        atomic::{AtomicBool, AtomicI8, AtomicU8, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// The tone's peak at full volume, as a share of full scale; it follows the volume.
const LEVEL: f64 = 0.3;
/// How long it sounds unless it is stopped.
pub(crate) const LENGTH: Duration = Duration::from_secs(20);
const CHUNK: usize = 256;
/// Two beeps a second: when each begins, and its pitch.
const BEEPS: [(f64, f64); 2] = [(0.0, 880.0), (0.2, 1174.7)];
const BEEP_S: f64 = 0.15;
const EDGE_S: f64 = 0.005;

/// How long and how loud, from softly to its level.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub(crate) length: Duration,
    /// The peak at full volume, as a share of full scale.
    pub(crate) level: f64,
    pub(crate) rise: Duration,
}

impl Shape {
    pub(crate) const TIMER: Shape = Shape {
        length: LENGTH,
        level: LEVEL,
        rise: Duration::ZERO,
    };
    fn level_at(&self, seconds: f64) -> f64 {
        let rise = self.rise.as_secs_f64();
        let share = if rise > 0.0 {
            (seconds / rise).min(1.0)
        } else {
            1.0
        };
        self.level * (0.05 + 0.95 * share * share)
    }
}

/// Where the tone goes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Way {
    pub(crate) output: AudioOutput,
    pub(crate) speaker: bool,
    pub(crate) pcm: Option<BluetoothPcm>,
}
pub(crate) type Open =
    Arc<dyn Fn(&Way, &Observer) -> Result<Box<dyn AudioSink>, String> + Send + Sync>;

pub(crate) fn alsa() -> Open {
    Arc::new(|way, log| {
        let id = log.correlation();
        let (mut spec, _) = match &way.pcm {
            Some(pcm) => AlsaSink::plan_bluetooth(&way.output, pcm, log.clone(), id)?,
            None => AlsaSink::plan(&way.output, log.clone(), id)?,
        };
        spec.speaker = way.speaker;
        open_alsa(&spec, log.clone(), id)
    })
}

pub(crate) struct Tone {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Tone {
    pub(super) fn start(
        open: Open,
        way: Way,
        shape: Shape,
        volume: Arc<AtomicU8>,
        balance: Arc<AtomicI8>,
        log: Observer,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let told = log.clone();
        let thread = thread::Builder::new().name("timer-tone".into());
        let thread = thread.spawn(move || {
            let played = open(&way, &log).and_then(|sink| {
                let id = log.correlation();
                let mut sink = dac_volume::engage(sink, &volume, &balance, &log, id);
                play(&mut *sink, shape, &volume, &stopped)
            });
            if let Err(error) = played {
                failed(&log, &error);
            }
        });
        let thread = thread
            .map_err(|error| failed(&told, &error.to_string()))
            .ok();
        Tone { stop, thread }
    }
    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
    /// Its output is closed.
    pub(crate) fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Tone {
    fn drop(&mut self) {
        self.stop();
    }
}

fn failed(log: &Observer, error: &str) {
    log.emit(Level::Warn, "audio", "tone_failed", error, None, json!({}));
}

fn play(
    sink: &mut dyn AudioSink,
    shape: Shape,
    volume: &AtomicU8,
    stop: &AtomicBool,
) -> Result<(), String> {
    let (rate, format) = (sink.parameters().rate, sink.parameters().format);
    let total = shape.length.as_secs() * u64::from(rate);
    // A device that takes nothing must not hold the output for good.
    let deadline = Instant::now() + shape.length + Duration::from_secs(5);
    let mut at = 0;
    while at < total && Instant::now() < deadline {
        if stop.load(Ordering::Acquire) {
            return sink.discard();
        }
        let gain = if sink.applies_volume() {
            1.0
        } else {
            volume_gain(volume.load(Ordering::Relaxed))
        };
        let level = shape.level_at(at as f64 / f64::from(rate.max(1)));
        let taken = sink.write(&chunk(at, rate, format, gain * level))?;
        at += taken as u64;
        if taken < CHUNK {
            thread::sleep(Duration::from_millis(10));
        }
    }
    let rest = Duration::from_secs_f64(sink.delay() as f64 / f64::from(rate.max(1)));
    thread::sleep(rest.min(Duration::from_secs(1)));
    Ok(())
}

fn chunk(at: u64, rate: u32, format: PcmFormat, gain: f64) -> Vec<u8> {
    let peak = gain * super::click::full_scale(format);
    let mut pcm = Vec::with_capacity(CHUNK * format.bytes_per_frame());
    for frame in at..at + CHUNK as u64 {
        let value = wave(frame, rate) * peak;
        crate::volume::encode(value, format, &mut pcm);
        crate::volume::encode(value, format, &mut pcm);
    }
    pcm
}

/// The tone at `frame`, from -1 to 1.
fn wave(frame: u64, rate: u32) -> f64 {
    let second = (frame % u64::from(rate)) as f64 / f64::from(rate);
    BEEPS
        .iter()
        .map(|(from, pitch)| (second - from, pitch))
        .filter(|(t, _)| (0.0..BEEP_S).contains(t))
        .map(|(t, pitch)| {
            let edge = (t.min(BEEP_S - t) / EDGE_S).min(1.0);
            edge * (TAU * pitch * t).sin()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keeps the loudest sample.
    struct Taken(u16);
    impl AudioSink for Taken {
        fn parameters(&self) -> reborn_audio::Parameters {
            reborn_audio::Parameters {
                rate: 44_100,
                period: 512,
                buffer: 4096,
                format: PcmFormat::S16LE,
                channels: 2,
                hardware_mixer_gain_db: None,
                device: "test".into(),
                fallback: false,
                fallback_reason: String::new(),
                hp_level_live: None,
                level_raised: false,
            }
        }
        fn write(&mut self, pcm: &[u8]) -> Result<usize, String> {
            for s in pcm.as_chunks::<2>().0 {
                self.0 = self.0.max(i16::from_le_bytes(*s).unsigned_abs());
            }
            Ok(pcm.len() / 4)
        }
        fn discard(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn delay(&self) -> u64 {
            0
        }
    }

    #[test]
    fn the_tone_beeps_follows_the_volume_and_never_clips() {
        let peak = |gain: f64| {
            (0..44_100u64)
                .step_by(CHUNK)
                .flat_map(|at| chunk(at, 44_100, PcmFormat::S16LE, gain * LEVEL))
                .collect::<Vec<_>>()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| i16::from_le_bytes(*s).unsigned_abs())
                .max()
        };
        let full = peak(1.0).unwrap();
        assert!((9_000..=9_831).contains(&full), "{full}");
        assert!(peak(0.25).unwrap() <= full / 4 + 1);
        assert_eq!(peak(0.0), Some(0), "volume 0 is silent");
        let rises = Shape {
            rise: Duration::from_secs(20),
            ..Shape::TIMER
        };
        let levels: Vec<_> = (0..=20).map(|s| rises.level_at(f64::from(s))).collect();
        assert!(levels.is_sorted() && levels[0] > 0.0 && levels[0] < LEVEL / 10.0);
        assert!((levels[20] - LEVEL).abs() < 1e-9 && (rises.level_at(99.0) - LEVEL).abs() < 1e-9);
        assert!((Shape::TIMER.level_at(0.0) - LEVEL).abs() < 1e-9);
        let loudest = |rise| {
            let mut out = Taken(0);
            let shape = Shape {
                length: Duration::from_secs(1),
                rise: Duration::from_secs(rise),
                ..Shape::TIMER
            };
            let (volume, stop) = (AtomicU8::new(100), AtomicBool::new(false));
            play(&mut out, shape, &volume, &stop).unwrap();
            out.0
        };
        assert!(loudest(20) < loudest(0) / 4, "it begins softly");
        let silent = (0.4 * 44_100.0) as u64;
        assert!((silent..44_100).all(|f| wave(f, 44_100) == 0.0));
    }
}
