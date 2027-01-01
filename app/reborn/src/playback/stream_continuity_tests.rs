//! A Bluetooth stream never runs dry (F69, Y2Linux #96, Y2Reborn #99): skips, seeks, the end of a
//! song and a pause leave the sink open and fed, on a sink that plays at real time as BlueALSA's
//! does and counts every underrun (the stop and restart inside BlueALSA after which AirPods stay
//! silent).
use super::output::{REOPEN_AGAIN, WRITE_STUCK};
use super::*;
use reborn_audio::Parameters;
use reborn_core::{AudioOutput, PcmFormat};

const RATE: u32 = 48_000;
const RING: u64 = 8192;
const START_THRESHOLD: u64 = 2048;
/// S32LE stereo.
const FRAME: usize = 8;

#[derive(Default)]
struct Clock {
    queued: f64,
    since: Option<Instant>,
    running: bool,
    underruns: u64,
    played: f64,
    opens: u64,
    open_now: u64,
    discards: u64,
    device_pauses: u64,
    /// The far side stopped the stream: the open sink takes nothing more, without an error.
    suspended: bool,
    /// What the radio daemon says about it.
    known: Option<bool>,
    /// The far side takes no new stream either.
    refuses: bool,
}
impl Clock {
    /// Play what the time since the last look took out of the ring.
    fn advance(&mut self) {
        let now = Instant::now();
        if let (true, Some(since)) = (self.running, self.since) {
            let due = now.duration_since(since).as_secs_f64() * f64::from(RATE);
            if due > self.queued {
                self.played += self.queued;
                self.queued = 0.0;
                self.running = false;
                self.underruns += 1;
            } else {
                self.queued -= due;
                self.played += due;
            }
        }
        self.since = Some(now);
    }
}
struct RealTimeSink(Arc<Mutex<Clock>>);
impl AudioSink for RealTimeSink {
    fn parameters(&self) -> Parameters {
        Parameters {
            rate: RATE,
            period: 1024,
            buffer: RING as u32,
            format: PcmFormat::S32LE,
            channels: 2,
            device: "bluealsa:test".into(),
            ..Default::default()
        }
    }
    fn write(&mut self, pcm: &[u8]) -> Result<usize, String> {
        let mut clock = self.0.lock().unwrap();
        clock.advance();
        let room = if clock.suspended {
            0
        } else {
            RING.saturating_sub(clock.queued as u64)
        };
        let n = (pcm.len() / FRAME).min(room as usize);
        if n == 0 {
            drop(clock);
            thread::sleep(Duration::from_millis(5));
            return Ok(0);
        }
        clock.queued += n as f64;
        if !clock.running && clock.queued as u64 >= START_THRESHOLD {
            clock.running = true;
        }
        Ok(n)
    }
    fn discard(&mut self) -> Result<(), String> {
        let mut clock = self.0.lock().unwrap();
        clock.discards += 1;
        clock.queued = 0.0;
        clock.running = false;
        Ok(())
    }
    fn pause(&mut self, on: bool) -> Result<(), String> {
        if on {
            self.0.lock().unwrap().device_pauses += 1;
        }
        Ok(())
    }
    fn delay(&self) -> u64 {
        let mut clock = self.0.lock().unwrap();
        clock.advance();
        clock.queued as u64
    }
    fn queued(&self) -> Option<u64> {
        let mut clock = self.0.lock().unwrap();
        clock.advance();
        Some(clock.queued as u64)
    }
    fn stopped(&self) -> Option<bool> {
        self.0.lock().unwrap().known
    }
}
impl Drop for RealTimeSink {
    fn drop(&mut self) {
        self.0.lock().unwrap().open_now -= 1;
    }
}

fn bluetooth() -> SinkSpec {
    SinkSpec {
        output: AudioOutput::Bluetooth("12:34:56:78:90:AB".into()),
        rate: RATE,
        format: PcmFormat::S32LE,
        physical_bits: 32,
        valid_bits: 32,
        channels: 2,
        layout: "stereo".into(),
        device: "bluealsa:test".into(),
        codec: None,
        transport_object: None,
        transport_device: None,
        transport: None,
        mode: None,
        transport_generation: 0,
        fallback: false,
        fallback_reason: String::new(),
        speaker: false,
    }
}
fn fixture(name: &str) -> Track {
    Track {
        source_id: "internal".into(),
        path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fixtures")
            .join(name),
        ..Default::default()
    }
}
fn playback(clock: &Arc<Mutex<Clock>>) -> Playback {
    let root = std::env::temp_dir().join(format!(
        "reborn-continuity-{}-{:?}",
        std::process::id(),
        thread::current().id()
    ));
    let clock = clock.clone();
    Playback::with_sink(
        Observer::new(&root).unwrap(),
        Box::new(move |_, _, _| {
            let mut c = clock.lock().unwrap();
            c.opens += 1;
            if c.refuses {
                return Err("ALSA -5: Input/output error".into());
            }
            assert_eq!(c.open_now, 0, "BlueALSA lets one client in");
            c.open_now += 1;
            (c.suspended, c.queued, c.running) = (false, 0.0, false);
            Ok(Box::new(RealTimeSink(clock.clone())) as Box<dyn AudioSink>)
        }),
    )
    .unwrap()
}
/// A minute of a song.
fn long_song() -> Track {
    let path = std::env::temp_dir().join(format!("reborn-long-song-{}.wav", std::process::id()));
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let data = 60 * 16_000_u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8_000_u32.to_le_bytes());
        wav.extend(16_000_u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(data.to_le_bytes());
        wav.extend((0..data / 2).flat_map(|i| ((i % 199) as i16).to_le_bytes()));
        std::fs::write(&path, wav).unwrap();
    });
    Track {
        source_id: "internal".into(),
        path,
        ..Default::default()
    }
}
fn load(generation: u64, track: Track, position: u64) -> LoadRequest {
    LoadRequest {
        music_root: track.path.parent().unwrap().into(),
        track,
        entry_id: QueueEntryId(generation),
        queue: vec![],
        queue_entry_ids: vec![],
        position,
        spec: bluetooth(),
        generation,
        dsp: DspConfig::with_volume(100),
        gapless_enabled: true,
        id: generation,
        fade_in: false,
    }
}
/// A start as the runtime makes it: the playing stream switched out, the next one opened.
fn start(p: &mut Playback, generation: u64, track: Track, position: u64) {
    p.switch_and_wait(generation).unwrap();
    p.start_with_gapless(load(generation, track, position))
        .unwrap();
    wait_for(p, generation, |e| matches!(e, Event::TrackStarted { .. }));
}
fn wait_for(p: &Playback, generation: u64, wanted: impl Fn(&Event) -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(PlaybackEvent::Core(event)) = p.events.recv_timeout(Duration::from_millis(50)) {
            let g = match &event {
                Event::TrackStarted { generation } | Event::TrackEnded { generation } => {
                    *generation
                }
                _ => 0,
            };
            if g == generation && wanted(&event) {
                return;
            }
        }
        assert!(
            Instant::now() < until,
            "stream {generation} never got there"
        );
    }
}
fn checked(clock: &Arc<Mutex<Clock>>, what: &str) {
    let c = clock.lock().unwrap();
    assert_eq!(c.underruns, 0, "{what}: the Bluetooth stream ran dry");
    assert_eq!(c.opens, 1, "{what}: one open sink for the whole session");
    assert_eq!(c.discards, 0, "{what}: queued audio is never dropped");
    assert_eq!(c.device_pauses, 0, "{what}: BlueALSA is never paused");
    assert!(c.played > 0.0, "{what}: nothing played");
}

#[test]
fn quick_skips_and_slow_song_starts_never_run_the_stream_dry() {
    let clock = Arc::new(Mutex::new(Clock::default()));
    let mut p = playback(&clock);
    start(&mut p, 1, fixture("book-chapters.mp3"), 0);
    for generation in 2..12 {
        thread::sleep(Duration::from_millis(if generation % 2 == 0 {
            60
        } else {
            400
        }));
        // The next song's decoder takes its time to open (a slow card, a big file).
        p.switch_and_wait(generation).unwrap();
        thread::sleep(Duration::from_millis(250));
        start(&mut p, generation, fixture("book-chapters.mp3"), 0);
    }
    thread::sleep(Duration::from_millis(300));
    checked(&clock, "skips");
}

#[test]
fn a_seek_holds_with_silence_and_restarts_in_the_open_stream() {
    let clock = Arc::new(Mutex::new(Clock::default()));
    let mut p = playback(&clock);
    start(&mut p, 1, fixture("book-chapters.mp3"), 0);
    thread::sleep(Duration::from_millis(300));
    for (generation, position) in [(2, 3_000), (3, 1_000), (4, 0), (5, 4_500)] {
        // `seek_by` holds while the wheel turns, then the stream restarts at the target.
        p.hold(true);
        thread::sleep(Duration::from_millis(500));
        start(&mut p, generation, fixture("book-chapters.mp3"), position);
        thread::sleep(Duration::from_millis(200));
    }
    checked(&clock, "seeks");
}

#[test]
fn the_end_of_a_song_leaves_the_stream_running_for_the_next_one() {
    let clock = Arc::new(Mutex::new(Clock::default()));
    let mut p = playback(&clock);
    for generation in 1..4 {
        start(&mut p, generation, fixture("tone.flac"), 0);
        wait_for(&p, generation, |e| matches!(e, Event::TrackEnded { .. }));
        // The runtime takes a moment to start the next song (gapless off, Repeat One).
        thread::sleep(Duration::from_millis(300));
    }
    checked(&clock, "song ends");
    // The end of the queue: the kept sink closes on its own, the stream stops then.
    p.switch_and_wait(10).unwrap();
    let until = Instant::now() + KEEP_SINK_FOR + Duration::from_secs(1);
    while clock.lock().unwrap().open_now != 0 {
        assert!(Instant::now() < until, "the kept sink stayed open");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(clock.lock().unwrap().underruns, 0);
}

#[test]
fn a_pause_keeps_the_stream_started_with_silence_and_play_continues_in_it() {
    let clock = Arc::new(Mutex::new(Clock::default()));
    let mut p = playback(&clock);
    start(&mut p, 1, fixture("book-chapters.mp3"), 0);
    thread::sleep(Duration::from_millis(300));
    p.hold(true);
    thread::sleep(Duration::from_millis(1500));
    let played = clock.lock().unwrap().played;
    p.hold(false);
    thread::sleep(Duration::from_millis(500));
    assert!(clock.lock().unwrap().played > played, "the stream went on");
    checked(&clock, "pause");
}

/// A car stops the stream: BlueALSA ends its encoder and leaves the client's pipe full and open.
struct Car {
    clock: Arc<Mutex<Clock>>,
    p: Playback,
}
impl Car {
    fn new(known: Option<bool>) -> Self {
        let clock = Arc::new(Mutex::new(Clock {
            known,
            ..Default::default()
        }));
        let mut p = playback(&clock);
        start(&mut p, 1, long_song(), 0);
        thread::sleep(Duration::from_millis(300));
        Self { clock, p }
    }
    fn stops_the_stream(&self) {
        let mut c = self.clock.lock().unwrap();
        c.advance();
        (c.suspended, c.running) = (true, false);
    }
    /// The link is back: what is queued plays on, without a write.
    fn goes_on(&self) {
        let mut c = self.clock.lock().unwrap();
        c.advance();
        (c.suspended, c.running) = (false, c.queued > 0.0);
    }
    fn opens(&self) -> u64 {
        self.clock.lock().unwrap().opens
    }
    /// How long until sound went out again; None: not within `limit`.
    fn sound_after(&self, limit: Duration) -> Option<Duration> {
        let (from, since) = (self.clock.lock().unwrap().played, Instant::now());
        while since.elapsed() < limit {
            let mut c = self.clock.lock().unwrap();
            c.advance();
            if c.played > from + 4800.0 {
                return Some(since.elapsed());
            }
            drop(c);
            thread::sleep(Duration::from_millis(10));
        }
        None
    }
    fn position(&self) -> u64 {
        self.p.position.lock().unwrap().unwrap().1
    }
    fn errors(&self) -> Vec<String> {
        let error = |e| match e {
            PlaybackEvent::Core(Event::PlaybackError { message, .. }) => Some(message),
            _ => None,
        };
        self.p.events.try_iter().filter_map(error).collect()
    }
}

#[test]
fn a_stream_the_car_stopped_goes_on_within_a_second() {
    let mut car = Car::new(Some(true));
    let before = car.position();
    car.stops_the_stream();
    let gap = car.sound_after(Duration::from_secs(3)).expect("no sound");
    assert!(gap < Duration::from_millis(1100), "{gap:?}");
    let after = car.position();
    assert!((before..before + 1500).contains(&after), "{before} {after}");
    // Right after a skip too, in the output kept from the last song.
    thread::sleep(REOPEN_AGAIN + Duration::from_millis(500));
    car.p.switch_and_wait(2).unwrap();
    car.stops_the_stream();
    let ring = car.clock.lock().unwrap().queued;
    car.clock.lock().unwrap().queued = 0.0;
    assert!(ring > 0.0);
    car.p.start_with_gapless(load(2, long_song(), 0)).unwrap();
    assert!(car.sound_after(Duration::from_secs(3)).is_some());
    assert_eq!((car.opens(), car.errors().len()), (3, 0));
}

#[test]
fn a_stall_nobody_explains_is_tried_once_after_three_seconds() {
    for known in [None, Some(false)] {
        let car = Car::new(known);
        car.stops_the_stream();
        let gap = car.sound_after(Duration::from_secs(5)).expect("no sound");
        assert!(gap > WRITE_STUCK, "{gap:?}");
        assert_eq!((car.opens(), car.errors().len()), (2, 0));
    }
}

#[test]
fn a_short_stall_of_the_radio_link_opens_nothing() {
    let car = Car::new(Some(false));
    for _ in 0..3 {
        car.stops_the_stream();
        // Stopped in the moment after a write: nothing more fits.
        car.clock.lock().unwrap().queued = RING as f64;
        thread::sleep(Duration::from_millis(700));
        car.goes_on();
        assert!(car.sound_after(Duration::from_secs(1)).is_some());
    }
    assert_eq!((car.opens(), car.errors().len()), (1, 0));
}

#[test]
fn a_car_that_takes_no_new_stream_is_asked_once() {
    let car = Car::new(Some(true));
    assert!(!car.p.output_stopped(0) && !car.p.output_stopped(1));
    car.clock.lock().unwrap().refuses = true;
    car.stops_the_stream();
    assert_eq!(car.sound_after(Duration::from_secs(4)), None);
    assert_eq!((car.opens(), car.errors().len()), (2, 1));
    assert!(car.p.output_stopped(1));
}

#[test]
fn a_car_that_stops_each_stream_again_is_not_fought() {
    let car = Car::new(Some(true));
    car.stops_the_stream();
    assert!(car.sound_after(Duration::from_secs(2)).is_some());
    car.stops_the_stream();
    assert_eq!(car.sound_after(Duration::from_secs(2)), None);
    assert_eq!((car.opens(), car.errors().len()), (2, 1));
}

#[test]
fn a_pause_during_the_stall_waits_for_play() {
    let car = Car::new(Some(true));
    car.stops_the_stream();
    car.p.hold(true);
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(car.opens(), 1);
    car.p.hold(false);
    assert!(car.sound_after(Duration::from_secs(2)).is_some());
    assert_eq!((car.opens(), car.errors().len()), (2, 0));
}

/// The song after the playing one is opened early, whatever the codec's block size (Y2Reborn #102,
/// Y2Linux #98): 9.3.16 waited for 250 ms of queued audio, which the 8-block queue never holds with
/// MP3 (1152 frames), AAC (1024) or Opus (960) blocks, and settled those songs only once they were
/// decoded to their end. Also the second song of a gapless pair.
#[test]
fn every_codec_settles_early_in_the_song_and_after_a_gapless_boundary() {
    for name in [
        "cover-3s.mp3",
        "cover-3s.m4a",
        "cover-3s.opus",
        "cover-3s.ogg",
        "cover-3s.flac",
    ] {
        let clock = Arc::new(Mutex::new(Clock::default()));
        let mut p = playback(&clock);
        let (first, second) = (fixture(name), fixture(name));
        p.switch_and_wait(1).unwrap();
        let started = Instant::now();
        p.start_with_gapless(LoadRequest {
            music_root: first.path.parent().unwrap().into(),
            track: first,
            entry_id: QueueEntryId(1),
            queue: vec![second],
            queue_entry_ids: vec![QueueEntryId(2)],
            position: 0,
            spec: bluetooth(),
            generation: 1,
            dsp: DspConfig::with_volume(100),
            gapless_enabled: true,
            id: 1,
            fade_in: false,
        })
        .unwrap();
        // Each song's media state is written when it settles; the first then has its successor open.
        let mut settled = Vec::new();
        while settled.len() < 2 && started.elapsed() < Duration::from_secs(8) {
            let _ = p.events.recv_timeout(Duration::from_millis(20));
            let opened = p.state.lock().unwrap()["gapless"]["preopened"].as_bool();
            if opened == Some(settled.is_empty()) {
                settled.push(started.elapsed());
            }
        }
        assert_eq!(settled.len(), 2, "{name}: both songs settled");
        // The first song plays from 0 s to 3 s, the second from 3 s to 6 s.
        assert!(
            settled[0] < Duration::from_millis(1500),
            "{name}: first song settled at {:?}",
            settled[0]
        );
        assert!(
            settled[1] < Duration::from_millis(4500),
            "{name}: second song settled at {:?}",
            settled[1]
        );
    }
}

#[test]
fn a_player_that_ended_owes_no_heartbeat() {
    let clock = Arc::default();
    let mut player = playback(&clock);
    let log = player.observer.clone();
    player.shutdown(1).unwrap();
    drop(player);
    // Both threads end a moment later, and a waiting decoder owes nothing either: it must last.
    let began = Instant::now();
    let mut quiet = Instant::now();
    while quiet.elapsed() < Duration::from_millis(500) {
        if log.owes("playback") || log.owes("audio") {
            quiet = Instant::now();
        }
        assert!(began.elapsed() < Duration::from_secs(5), "a beat is left");
        thread::sleep(Duration::from_millis(10));
    }
}
