//! A voice memo played: a sink and a thread of its own, as the timer's tone.
use super::{dac_volume, tone};
use reborn_audio::AudioSink;
use reborn_core::volume_gain;
use reborn_observability::{Level, Observer};
use reborn_platform::memos::{Reader, RATE};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicI8, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const CHUNK: usize = 512;
/// So many times in a row the output may take nothing, 10 ms each.
const REFUSALS: u32 = 500;

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    /// Samples of the memo that were heard.
    at: AtomicU64,
    /// Where to go on, plus one; 0 is nowhere.
    seek: AtomicU64,
    failed: AtomicBool,
}

pub(crate) struct Clip {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Clip {
    pub(super) fn start(
        open: tone::Open,
        way: tone::Way,
        path: PathBuf,
        volume: Arc<AtomicU8>,
        balance: Arc<AtomicI8>,
        log: Observer,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let inner = shared.clone();
        let thread = thread::Builder::new().name("voice-memo-play".into());
        let thread = thread.spawn(move || {
            let played = Reader::open(&path)
                .map_err(|_| "the memo cannot be read".to_owned())
                .and_then(|memo| {
                    let sink = open(&way, &log)?;
                    let id = log.correlation();
                    let mut sink = dac_volume::engage(sink, &volume, &balance, &log, id);
                    play(&mut *sink, memo, &volume, &inner)
                });
            if let Err(error) = played {
                inner.failed.store(true, Ordering::Release);
                log.emit(Level::Warn, "audio", "clip_failed", &error, None, json!({}));
            }
        });
        let thread = thread.ok();
        Self { shared, thread }
    }
    pub(crate) fn ms(&self) -> u64 {
        self.shared.at.load(Ordering::Relaxed) * 1000 / u64::from(RATE)
    }
    pub(crate) fn seek(&self, ms: u64) {
        let at = ms * u64::from(RATE) / 1000;
        self.shared.at.store(at, Ordering::Relaxed);
        self.shared.seek.store(at + 1, Ordering::Release);
    }
    pub(crate) fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::Relaxed)
    }
    pub(crate) fn pause(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
    }
    pub(crate) fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
    }
    /// Its output is closed.
    pub(crate) fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub(crate) fn failed(&self) -> bool {
        self.thread.is_none() || self.shared.failed.load(Ordering::Acquire)
    }
}
impl Drop for Clip {
    fn drop(&mut self) {
        self.stop();
    }
}

fn play(
    sink: &mut dyn AudioSink,
    mut memo: Reader,
    volume: &AtomicU8,
    shared: &Shared,
) -> Result<(), String> {
    let (rate, format) = (sink.parameters().rate.max(1), sink.parameters().format);
    let step = f64::from(RATE) / f64::from(rate);
    let full = super::click::full_scale(format);
    let mut pcm = Vec::with_capacity(CHUNK * format.bytes_per_frame());
    let nap = || thread::sleep(Duration::from_millis(10));
    let (mut at, mut quiet, mut refused) = (0f64, false, 0);
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return sink.discard();
        }
        let to = shared.seek.swap(0, Ordering::AcqRel);
        if to > 0 {
            sink.discard()?;
            at = (to - 1) as f64;
        }
        if shared.paused.load(Ordering::Acquire) {
            if !quiet {
                // Back to what was heard, not to what lay ready.
                at = shared.at.load(Ordering::Relaxed) as f64;
                sink.discard()?;
                quiet = true;
            }
            nap();
            continue;
        }
        quiet = false;
        let first = at as u64;
        let sound = memo
            .read(first, (CHUNK as f64 * step) as usize + 2)
            .map_err(|_| "the memo cannot be read")?;
        if sound.is_empty() {
            break;
        }
        let gain = if sink.applies_volume() {
            1.0
        } else {
            volume_gain(volume.load(Ordering::Relaxed))
        };
        pcm.clear();
        let mut frames = 0;
        for n in 0..CHUNK {
            // A straight line between two samples: the memo has nothing near its highest pitch.
            let place = at - first as f64 + n as f64 * step;
            let (i, share) = (place as usize, place.fract());
            let Some(&a) = sound.get(i) else { break };
            let b = sound.get(i + 1).copied().unwrap_or(0);
            let value = f64::from(a) * (1. - share) + f64::from(b) * share;
            let value = value / 32768. * gain * full;
            crate::volume::encode(value, format, &mut pcm);
            crate::volume::encode(value, format, &mut pcm);
            frames += 1;
        }
        let taken = sink.write(&pcm)?;
        at += taken as f64 * step;
        if shared.seek.load(Ordering::Acquire) == 0 {
            let waiting = sink.delay() as f64 * step;
            let heard = (at - waiting).max(0.) as u64;
            shared.at.store(heard, Ordering::Relaxed);
        }
        refused = if taken == 0 { refused + 1 } else { 0 };
        if refused == REFUSALS {
            return Err("the output takes nothing".into());
        }
        if taken < frames {
            nap();
        }
    }
    let rest = Duration::from_secs_f64(sink.delay() as f64 / f64::from(rate));
    thread::sleep(rest.min(Duration::from_secs(1)));
    shared.at.store(memo.samples, Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
#[path = "clip_tests.rs"]
mod tests;
