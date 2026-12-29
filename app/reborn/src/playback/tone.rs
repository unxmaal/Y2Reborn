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
                play(&mut *sink, &volume, &stopped)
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

fn play(sink: &mut dyn AudioSink, volume: &AtomicU8, stop: &AtomicBool) -> Result<(), String> {
    let (rate, format) = (sink.parameters().rate, sink.parameters().format);
    let total = LENGTH.as_secs() * u64::from(rate);
    // A device that takes nothing must not hold the output for good.
    let deadline = Instant::now() + LENGTH + Duration::from_secs(5);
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
        let taken = sink.write(&chunk(at, rate, format, gain))?;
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
    let peak = LEVEL * gain * super::click::full_scale(format);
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

    #[test]
    fn the_tone_beeps_follows_the_volume_and_never_clips() {
        let peak = |gain: f64| {
            (0..44_100u64)
                .step_by(CHUNK)
                .flat_map(|at| chunk(at, 44_100, PcmFormat::S16LE, gain))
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
        let silent = (0.4 * 44_100.0) as u64;
        assert!((silent..44_100).all(|f| wave(f, 44_100) == 0.0));
    }
}
