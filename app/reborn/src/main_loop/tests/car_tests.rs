//! What a car hears over Bluetooth while songs change.
use super::*;
use bluez::Bluez;
use reborn_core::Action;

#[path = "../../../../../crates/reborn-platform/tests/support/bluez.rs"]
mod bluez;

struct Drive {
    p: Player,
    bluez: Bluez,
    case: &'static str,
    since: Instant,
}
impl Drive {
    fn new(case: &'static str, seconds: &[u32], repeat: RepeatMode, gapless: bool) -> Self {
        let mut p = Player::new(&format!("car-{case}"), seconds, 0, repeat, false);
        p.rt.model.settings.gapless_enabled = gapless;
        let bluez = Bluez::start();
        p.main.player =
            Some(avrcp::Player::spawn_at(p.rt.log.clone(), bluez.address.clone()).unwrap());
        bluez.wait_registered();
        let mut drive = Self {
            p,
            bluez,
            case,
            since: Instant::now(),
        };
        drive.until(1, 300);
        drive.run(400);
        drive.told();
        drive
    }
    fn pass(&mut self) {
        let _ = self.p.main.remote_and_shutdown(&mut self.p.rt);
        self.p.pass();
        thread::sleep(Duration::from_millis(10));
    }
    fn run(&mut self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            self.pass();
        }
        // What a pass changes is given to the car at the start of the next one.
        let _ = self.p.main.remote_and_shutdown(&mut self.p.rt);
    }
    /// The loop goes round, nothing comes from the decoder.
    fn loads_slowly(&mut self) {
        let until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < until {
            let _ = self.p.main.remote_and_shutdown(&mut self.p.rt);
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn until(&mut self, id: i64, ms: u64) {
        let limit = Instant::now() + Duration::from_secs(20);
        while self.p.playing() != id || self.p.rt.model.position_ms < ms {
            assert!(
                Instant::now() < limit,
                "{}: song {id} never came",
                self.case
            );
            self.pass();
        }
    }
    fn press(&mut self, action: Action) {
        self.since = Instant::now();
        self.p.rt.remote(action).unwrap();
    }
    /// Its start is not looked at. Only a song loaded after the setting changed goes without gapless.
    fn skip_to(&mut self, id: i64) {
        self.press(Action::NextTrack);
        self.until(id, 300);
        self.told();
        self.since = Instant::now();
    }
    fn told(&mut self) -> Vec<String> {
        // The last signal is still on its way.
        thread::sleep(Duration::from_millis(100));
        self.bluez.told(self.case, self.since)
    }
}

#[test]
fn a_skip_is_one_track_change_and_never_a_pause() {
    for (case, gapless) in [("skip", true), ("skip-no-gapless", false)] {
        let mut d = Drive::new(case, &[20, 20], RepeatMode::Off, gapless);
        d.press(Action::NextTrack);
        d.until(2, 300);
        d.run(400);
        assert_eq!(d.told(), ["track song 2"], "{case}");
    }
}

#[test]
fn a_skip_to_a_song_that_loads_slowly_is_no_pause() {
    let mut d = Drive::new("slow-load", &[20, 20], RepeatMode::Off, true);
    d.press(Action::NextTrack);
    d.loads_slowly();
    assert_eq!(d.p.rt.model.playback, PlaybackState::Buffering);
    d.until(2, 300);
    d.run(400);
    assert_eq!(d.told(), ["track song 2"]);
}

#[test]
fn next_at_the_end_of_the_queue_tells_the_car_nothing() {
    let mut d = Drive::new("only-song", &[20], RepeatMode::Off, true);
    d.press(Action::NextTrack);
    d.run(800);
    assert_eq!(d.told(), Vec::<String>::new());
}

#[test]
fn next_past_the_end_with_repeat_is_one_track_change() {
    let mut d = Drive::new("repeat-all", &[20, 20], RepeatMode::All, true);
    for (id, song) in [(2, "track song 2"), (1, "track song 1")] {
        d.press(Action::NextTrack);
        d.until(id, 300);
        d.run(400);
        assert_eq!(d.told(), [song]);
    }
}

#[test]
fn a_song_that_ends_by_itself_goes_over_without_a_pause() {
    for (case, gapless) in [("end-gapless", true), ("end-no-gapless", false)] {
        let mut d = Drive::new(case, &[20, 2, 20], RepeatMode::Off, gapless);
        d.skip_to(2);
        d.until(3, 0);
        assert!(gapless || d.p.rt.model.playback == PlaybackState::Buffering);
        d.loads_slowly();
        d.until(3, 300);
        d.run(400);
        assert_eq!(d.told(), ["track song 3"], "{case}");
    }
}

#[test]
fn a_repeated_song_starts_over_in_the_car() {
    for (case, gapless) in [("again-gapless", true), ("again-no-gapless", false)] {
        let mut d = Drive::new(case, &[20, 3], RepeatMode::Track, gapless);
        d.skip_to(2);
        d.run(3000);
        assert_eq!(d.told(), ["start"], "{case}");
    }
}

#[test]
fn a_pause_and_the_play_after_it_keep_the_track_and_its_position() {
    let mut d = Drive::new("pause", &[20], RepeatMode::Off, true);
    d.press(Action::PlayPause);
    d.run(400);
    assert_eq!(d.told(), ["Paused (song 1)"]);
    d.press(Action::PlayPause);
    d.run(400);
    assert_eq!(d.told(), ["Playing (song 1)"]);
}

#[test]
fn a_pause_while_the_next_song_loads_is_obeyed_and_told_at_once() {
    let mut d = Drive::new("pause-in-load", &[20, 20], RepeatMode::Off, true);
    d.press(Action::NextTrack);
    let _ = d.p.main.remote_and_shutdown(&mut d.p.rt);
    d.p.rt.remote_button(avrcp::RemoteAction::Pause).unwrap();
    // One look of the loop, not the next one 250 ms later.
    let _ = d.p.main.remote_and_shutdown(&mut d.p.rt);
    assert_eq!(d.told(), ["track song 2", "Paused (song 2)"]);
    d.run(800);
    assert_eq!(d.p.rt.model.playback, PlaybackState::Paused);
    assert_eq!(d.told(), Vec::<String>::new());
}

#[test]
fn a_song_that_cannot_be_loaded_is_told_at_once() {
    let mut d = Drive::new("broken", &[20, 20], RepeatMode::Off, false);
    let path = d.p.rt.model.queue[1].path.clone();
    fs::write(path, b"no song").unwrap();
    d.press(Action::NextTrack);
    d.run(1500);
    assert_ne!(d.p.rt.model.playback, PlaybackState::Playing);
    let told = d.told();
    assert_eq!(told, ["track song 2", "Stopped (song 2)"]);
}

#[test]
fn a_stream_the_car_does_not_take_back_is_a_pause_at_the_same_place() {
    let mut d = Drive::new("stream-gone", &[20, 20], RepeatMode::Off, true);
    let at = d.p.rt.model.position_ms;
    d.p.rt
        .listening
        .playback
        .stop_output(d.p.rt.model.generation);
    d.run(400);
    let model = &d.p.rt.model;
    assert_eq!((model.playback, d.p.playing()), (PlaybackState::Paused, 1));
    assert!((at..at + 500).contains(&model.position_ms));
    assert_eq!(model.last_error, None);
    assert!(d.p.rt.ui.notice.contains("Press Play"));
    assert_eq!(d.told(), ["Paused (song 1)"]);
    // Play from the car starts it again (the test has no output to open).
    let play = avrcp::RemoteAction::Play.semantic(&d.p.rt.model);
    assert_eq!(play, Some(Action::PlayPause));
}
