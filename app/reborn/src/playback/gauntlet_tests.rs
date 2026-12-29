//! The headphone output under stress: a sink that plays as ALSA's wired ring does, counting every
//! underrun, while the main loop stalls or the music is paused. Its time is a `Clock` of the test,
//! so a computer with too much to do cannot be taken for a player that comes late.
use super::*;
use reborn_audio::Parameters;
use reborn_core::{AudioOutput, PcmFormat};
use std::{path::Path, sync::Condvar};

const RATE: u32 = 44_100;
const RING: f64 = 4096.;
const PERIOD: f64 = 1024.;
/// S16LE stereo, the format the Y2 enables.
const FRAME: usize = 4;

const TICK: Duration = Duration::from_millis(10);

/// Time that passes only while the test's and its player's threads all sleep: one that waits for
/// a processor is the computer's delay, one that sleeps too long is the player's. A late tick
/// counts as one tick.
struct Clock {
    watched: Mutex<Vec<PathBuf>>,
    now: Mutex<Duration>,
    ticked: Condvar,
}
impl Clock {
    fn start() -> Arc<Self> {
        let clock = Arc::new(Self {
            watched: Mutex::new(own_task().into_iter().collect()),
            now: Mutex::default(),
            ticked: Condvar::new(),
        });
        let ticking = Arc::downgrade(&clock);
        thread::Builder::new()
            .name("test-clock".into())
            .spawn(move || loop {
                thread::sleep(TICK);
                let Some(clock) = ticking.upgrade() else {
                    return;
                };
                if !clock
                    .watched
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|t| wants_to_run(t))
                {
                    *clock.now.lock().unwrap() += TICK;
                    clock.ticked.notify_all();
                }
            })
            .unwrap();
        clock
    }
    /// Watch the threads `start` starts. One that has not run yet still has its parent's name,
    /// which no other thread has meanwhile.
    fn watching<T>(&self, start: impl FnOnce() -> T) -> T {
        let Some(own) = own_task().map(|t| t.join("comm")) else {
            return start();
        };
        let name = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let (before, usual) = (tasks(), name(&own));
        let parent = format!("own-{:x}", self as *const Self as usize & 0xfff_ffff);
        std::fs::write(&own, &parent).unwrap();
        let started = start();
        let new = tasks().into_iter().filter(|t| {
            let name = name(&t.join("comm"));
            !before.contains(t) && [&parent, "audio", "playback", "logger"].contains(&name.trim())
        });
        self.watched.lock().unwrap().extend(new);
        std::fs::write(&own, usual.trim()).unwrap();
        started
    }
    fn now(&self) -> Duration {
        *self.now.lock().unwrap()
    }
    fn sleep(&self, time: Duration) {
        let mut now = self.now.lock().unwrap();
        let until = *now + time;
        while *now < until {
            now = self.ticked.wait(now).unwrap();
        }
    }
}

/// This process's threads; none where there is no `/proc`.
fn tasks() -> Vec<PathBuf> {
    let tasks = std::fs::read_dir("/proc/self/task").into_iter().flatten();
    tasks.flatten().map(|t| t.path()).collect()
}
fn own_task() -> Option<PathBuf> {
    let own = std::fs::read_link("/proc/thread-self").ok()?;
    Some(Path::new("/proc/self/task").join(own.file_name()?))
}
/// It runs, waits for a processor or waits for the disk.
fn wants_to_run(task: &Path) -> bool {
    std::fs::read_to_string(task.join("stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with(['R', 'D']))
    })
}

struct Ring {
    clock: Arc<Clock>,
    queued: f64,
    since: Duration,
    running: bool,
    /// The last write was short: the next waits for a whole free period (`avail_min`).
    short: bool,
    underruns: u64,
}
impl Ring {
    fn new(clock: &Arc<Clock>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            clock: clock.clone(),
            queued: 0.,
            since: Duration::ZERO,
            running: false,
            short: false,
            underruns: 0,
        }))
    }
    fn advance(&mut self) {
        let now = self.clock.now();
        if self.running {
            self.queued -= (now - self.since).as_secs_f64() * f64::from(RATE);
            if self.queued < 0. {
                self.queued = 0.;
                self.running = false;
                self.underruns += 1;
            }
        }
        self.since = now;
    }
    fn stop(&mut self) {
        self.queued = 0.;
        self.running = false;
    }
}
struct WiredSink(Arc<Mutex<Ring>>);
impl AudioSink for WiredSink {
    fn parameters(&self) -> Parameters {
        Parameters {
            rate: RATE,
            period: PERIOD as u32,
            buffer: RING as u32,
            format: PcmFormat::S16LE,
            channels: 2,
            device: "hw:test".into(),
            ..Default::default()
        }
    }
    fn write(&mut self, pcm: &[u8]) -> Result<usize, String> {
        let wanted = pcm.len() / FRAME;
        loop {
            let mut ring = self.0.lock().unwrap();
            ring.advance();
            let room = RING - ring.queued;
            if room >= if ring.short { PERIOD } else { 1. } {
                let n = wanted.min(room as usize);
                ring.short = n < wanted;
                ring.queued += n as f64;
                ring.running |= ring.queued >= RING / 2.;
                return Ok(n);
            }
            let clock = ring.clock.clone();
            drop(ring);
            clock.sleep(Duration::from_secs_f64(
                (PERIOD - room).max(1.) / f64::from(RATE),
            ));
        }
    }
    fn discard(&mut self) -> Result<(), String> {
        self.0.lock().unwrap().stop();
        Ok(())
    }
    fn delay(&self) -> u64 {
        let mut ring = self.0.lock().unwrap();
        ring.advance();
        ring.queued as u64
    }
    fn pause(&mut self, on: bool) -> Result<(), String> {
        if on {
            self.0.lock().unwrap().stop();
        }
        Ok(())
    }
}

/// A folder of this test's own, removed at its end.
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("reborn-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    /// A quiet WAV of `seconds`, 16-bit stereo at the wired rate.
    fn song(&self, name: &str, seconds: u32) -> Track {
        let data = seconds * RATE * 4;
        let mut wav = Vec::with_capacity(44 + data as usize);
        wav.extend(b"RIFF");
        wav.extend((36 + data).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 4).to_le_bytes());
        wav.extend(4u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data.to_le_bytes());
        wav.extend((0..data / 2).flat_map(|i| ((i % 199) as i16).to_le_bytes()));
        let path = self.0.join(name);
        std::fs::write(&path, wav).unwrap();
        Track {
            source_id: "internal".into(),
            path,
            ..Default::default()
        }
    }
    fn play(&self, ring: &Arc<Mutex<Ring>>, song: Track, next: Vec<Track>) -> Playback {
        let sink = ring.clone();
        let clock = ring.lock().unwrap().clock.clone();
        let mut p = clock.watching(|| {
            Playback::with_sink(
                Observer::new(&self.0).unwrap(),
                self.0.clone(),
                Box::new(
                    move |_, _, _| Ok(Box::new(WiredSink(sink.clone())) as Box<dyn AudioSink>),
                ),
            )
            .unwrap()
        });
        let spec = SinkSpec {
            output: AudioOutput::Wired,
            rate: RATE,
            format: PcmFormat::S16LE,
            physical_bits: 16,
            valid_bits: 16,
            channels: 2,
            layout: "stereo".into(),
            device: "hw:test".into(),
            codec: None,
            transport_object: None,
            transport_device: None,
            transport: None,
            mode: None,
            transport_generation: 0,
            fallback: false,
            fallback_reason: String::new(),
            speaker: false,
        };
        p.load(song, next, 0, spec, 1, DspConfig::with_volume(80), 1)
            .unwrap();
        p
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Reads events as the main loop does in the dark, for `time`; the song changes seen.
fn listen(clock: &Clock, p: &Playback, time: Duration) -> usize {
    let until = clock.now() + time;
    let mut changes = 0;
    while clock.now() < until {
        while let Ok(event) = p.events.try_recv() {
            changes += usize::from(matches!(
                event,
                PlaybackEvent::Core(Event::TrackBoundary { .. })
            ));
        }
        clock.sleep(Duration::from_millis(20));
    }
    changes
}

fn stalled_across_a_song_change(name: &str, stall: Duration) -> u64 {
    let folder = Folder::new(name);
    let clock = Clock::start();
    let ring = Ring::new(&clock);
    let (first, next) = (folder.song("1.wav", 4), folder.song("2.wav", 4));
    let mut p = folder.play(&ring, first, vec![next]);
    let mut changes = listen(&clock, &p, Duration::from_millis(1_500));
    let before = ring.lock().unwrap().underruns;
    clock.sleep(stall);
    changes += listen(
        &clock,
        &p,
        Duration::from_millis(4_000).saturating_sub(stall),
    );
    assert_eq!(changes, 1, "the next song started");
    let underruns = ring.lock().unwrap().underruns - before;
    p.stop(2);
    p.shutdown(3).unwrap();
    underruns
}

#[test]
fn a_prompt_main_loop_hears_a_song_change_without_a_gap() {
    assert_eq!(stalled_across_a_song_change("prompt", Duration::ZERO), 0);
}

#[test]
fn a_stalled_main_loop_never_starves_the_headphones_at_a_song_change() {
    let stall = Duration::from_millis(3_200);
    assert_eq!(stalled_across_a_song_change("stall", stall), 0);
}

/// While the wheel ticks over music the queue is short, so that a tick is heard soon, but never
/// dry: not at a song change either.
#[test]
fn clicks_over_music_are_heard_soon_and_starve_nothing() {
    let folder = Folder::new("clicks-over");
    let clock = Clock::start();
    let ring = Ring::new(&clock);
    let (first, next) = (folder.song("1.wav", 3), folder.song("2.wav", 6));
    let mut p = folder.play(&ring, first, vec![next]);
    listen(&clock, &p, Duration::from_millis(1_000));
    let queued = || {
        let mut ring = ring.lock().unwrap();
        ring.advance();
        (ring.queued, ring.underruns)
    };
    let (full, before) = queued();
    assert!(full > 3_000., "the whole ring is used: {full}");
    p.click_over_music();
    listen(&clock, &p, Duration::from_millis(200));
    let (mut most, mut changes) = (0f64, 0);
    for _ in 0..30 {
        p.click_over_music();
        changes += listen(&clock, &p, Duration::from_millis(100));
        most = most.max(queued().0);
    }
    assert_eq!(changes, 1, "over a song change");
    assert!(most < 2_646. + 512., "{most} frames before a click");
    // The wheel rests: the whole reserve comes back, until the next step.
    listen(&clock, &p, Duration::from_millis(1_200));
    let mut rested = 0f64;
    for _ in 0..30 {
        listen(&clock, &p, Duration::from_millis(10));
        rested = rested.max(queued().0);
    }
    assert!(rested > 3_500., "{rested} frames after the last click");
    p.click_over_music();
    listen(&clock, &p, Duration::from_millis(200));
    let again = queued().0;
    assert!(again < 2_646. + 512., "{again} frames after a click");
    assert_eq!(queued().1, before, "underruns");
    p.stop(2);
    p.shutdown(3).unwrap();
}

/// The position `take_events` ends with, if any.
fn position_of(events: &[PlaybackEvent]) -> Option<(u64, u64)> {
    match events.last() {
        Some(PlaybackEvent::Core(Event::Position { generation, ms })) => Some((*generation, *ms)),
        _ => None,
    }
}

#[test]
fn a_position_never_lands_on_the_song_after_its_own() {
    let folder = Folder::new("position");
    let p = Playback::with_sink(
        Observer::new(&folder.0).unwrap(),
        folder.0.clone(),
        Box::new(|_, _, _| Err("no output".into())),
    )
    .unwrap();
    let heard = |ms| *p.position.lock().unwrap() = Some((1, ms));
    heard(100);
    heard(200);
    assert_eq!(position_of(&p.take_events()), Some((1, 200)));
    assert!(p.take_events().is_empty(), "reported once");
    heard(239_000);
    p.event_sender
        .try_send(PlaybackEvent::Core(Event::TrackBoundary {
            generation: 1,
            next_entry_id: None,
            next_track_id: None,
            output_position_ms: 0,
        }))
        .unwrap();
    let events = p.take_events();
    assert_eq!((events.len(), position_of(&events)), (1, None));
    heard(12);
    assert_eq!(position_of(&p.take_events()), Some((1, 12)));
}

#[test]
fn a_position_never_follows_the_end_of_its_song() {
    let folder = Folder::new("position-end");
    let clock = Clock::start();
    let ring = Ring::new(&clock);
    let mut p = folder.play(&ring, folder.song("1.wav", 1), vec![]);
    let limit = clock.now() + Duration::from_secs(20);
    let mut last = p.position.lock().unwrap().take();
    while p.audio_state()["state"] != "stopped" || last.is_none() {
        assert!(clock.now() < limit, "the song never ended");
        last = last.or(*p.position.lock().unwrap());
        clock.sleep(TICK);
    }
    // Between the two looks of one `take_events` the audio thread may do both.
    assert_eq!(*p.position.lock().unwrap(), None, "left for the next pass");
    *p.position.lock().unwrap() = last;
    let events = p.take_events();
    let ended = |e: &PlaybackEvent| matches!(e, PlaybackEvent::Core(Event::TrackEnded { .. }));
    assert!(events.iter().any(ended));
    assert_eq!(position_of(&events), None, "after the end of its song");
    p.stop(2);
    p.shutdown(3).unwrap();
}

#[test]
fn a_stalled_main_loop_leaves_the_event_queue_nearly_empty() {
    let folder = Folder::new("queue");
    let clock = Clock::start();
    let ring = Ring::new(&clock);
    let mut p = folder.play(&ring, folder.song("1.wav", 5), vec![]);
    listen(&clock, &p, Duration::from_millis(500));
    clock.sleep(Duration::from_millis(1_500));
    let events = p.take_events();
    assert!(position_of(&events).is_some_and(|(_, ms)| ms > 1_000));
    assert!(events.len() <= 4, "{} events waited", events.len());
    p.stop(2);
    p.shutdown(3).unwrap();
}

/// How often each named thread of `names` has slept so far, in this process.
#[cfg(target_os = "linux")]
fn sleeps(ids: &[(String, PathBuf)]) -> Vec<u64> {
    ids.iter()
        .map(|(_, path)| {
            std::fs::read_to_string(path.join("status"))
                .unwrap()
                .lines()
                .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
                .and_then(|n| n.trim().parse().ok())
                .unwrap()
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn threads() -> Vec<(String, PathBuf)> {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter_map(|t| {
            let name = std::fs::read_to_string(t.path().join("comm")).ok()?;
            Some((name.trim().to_owned(), t.path()))
        })
        .filter(|(name, _)| name == "audio" || name == "playback")
        .collect()
}

/// Run alone: other tests' players have threads of the same names.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "counts this process's threads: cargo test held_wired_pause -- --ignored"]
fn a_held_wired_pause_lets_both_threads_sleep() {
    let folder = Folder::new("held");
    let clock = Clock::start();
    let ring = Ring::new(&clock);
    let mut p = folder.play(&ring, folder.song("1.wav", 8), vec![]);
    listen(&clock, &p, Duration::from_millis(1_000));
    p.hold(true);
    listen(&clock, &p, Duration::from_millis(500));
    let ids = threads();
    assert_eq!(ids.len(), 2, "{ids:?}");
    let before = sleeps(&ids);
    // Real seconds: the threads wake by the real clock.
    thread::sleep(Duration::from_secs(4));
    for ((name, _), (now, then)) in ids.iter().zip(sleeps(&ids).into_iter().zip(before)) {
        assert!(now - then <= 8, "{name} woke {} times in 4 s", now - then);
    }
    p.stop(2);
    p.shutdown(3).unwrap();
}

#[test]
fn a_held_wired_pause_resumes_and_stops_at_once() {
    let folder = Folder::new("resume");
    let clock = Clock::start();
    let ring = Ring::new(&clock);
    let mut p = folder.play(&ring, folder.song("1.wav", 8), vec![]);
    let queued = || ring.lock().unwrap().queued;
    listen(&clock, &p, Duration::from_millis(500));
    for _ in 0..3 {
        p.hold(true);
        // Long enough for both threads to rest.
        clock.sleep(Duration::from_millis(1_200));
        assert_eq!(queued(), 0., "paused");
        let since = clock.now();
        p.hold(false);
        while queued() == 0. {
            assert!(
                clock.now() - since < Duration::from_millis(100),
                "no music yet"
            );
            clock.sleep(TICK);
        }
        listen(&clock, &p, Duration::from_millis(1_000));
    }
    assert_eq!(ring.lock().unwrap().underruns, 0);
    p.hold(true);
    clock.sleep(Duration::from_millis(1_200));
    let since = clock.now();
    p.stop_and_wait_with_timeout(2, Duration::from_secs(20))
        .unwrap();
    assert!(clock.now() - since < Duration::from_millis(100));
    p.shutdown(3).unwrap();
}
