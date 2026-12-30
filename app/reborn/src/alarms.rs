//! The alarm clock in the runtime: the clock chip that wakes the player, the ringing, and what an
//! alarm asks of the player. When one is due is `reborn_core::alarms`' part.
use crate::{
    playback::tone::{Shape, Tone, Way},
    Runtime,
};
use reborn_core::alarms::{Alarms, Found};
use reborn_core::platform::{ChargingState, LowBattery};
use reborn_core::{AudioOutput, Effect, NormalizedInput, PlaybackState, ShuffleMode};
use reborn_observability::Level;
use reborn_platform::{
    party::Need,
    power::AwakeReason,
    scrobble::{boottime_ms, clock_sane, TIME_STATUS},
};
use reborn_ui::{alarms::Answer, time_zone, Alert};
use serde_json::json;
use std::path::Path;
use std::sync::{
    atomic::AtomicU8,
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};
use std::time::{Duration, Instant};

pub(crate) const FILE: &str = "state/alarms.json";
/// Sets the clock chip to wake the player after so many seconds; 0 clears it.
pub(crate) type SetChip = Arc<dyn Fn(i64) -> Result<(), String> + Send + Sync>;

/// The player wakes this long before the alarm.
const LEAD_S: i64 = 3;
/// The platform takes 7 days at most.
const FARTHEST_S: i64 = 7 * 86_400 - 60;
const DAY_S: i64 = 86_400;
/// The player no longer falls asleep this shortly before.
const SOON_S: i64 = 120;
/// Without the chip it stays awake for an alarm this near.
const AWAKE_FOR_S: i64 = 8 * 3600;
/// By then the platform has written a new time into the chip's own clock, by which it counts.
const CHIP_FOLLOWS: Duration = Duration::from_secs(10);
const CLOCK_ASKED: Duration = Duration::from_secs(30);
const TRY_AGAIN: Duration = Duration::from_secs(60);
const RINGS: Duration = Duration::from_secs(600);
/// Unanswered on Bluetooth: then the speaker.
const ON_BLUETOOTH: Duration = Duration::from_secs(30);
const RISE: Duration = Duration::from_secs(20);
/// An output that was refused is tried again after this.
const REOPEN: Duration = Duration::from_secs(2);
/// How long the alert may wait for its frame before the sound begins anyway.
const SHOWN: Duration = Duration::from_secs(1);
const CLOSING: Duration = Duration::from_secs(10);
/// A song that does not play by then does not play.
const STARTS: Duration = Duration::from_secs(5);
const LEAST_VOLUME: u8 = 40;
const LEAST_ON_SPEAKER: u8 = 70;
/// Three pulses, then a rest, each second.
const PULSE_MS: u64 = 200;

/// The alarm the chip is set for, and the clock it was set by.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Chip {
    next: Option<i64>,
    target: Option<i64>,
    /// The clock less the time since the start: another one, and the clock was set.
    clock: i64,
}

pub(crate) struct Ringing {
    alarm: usize,
    at: i64,
    pub(crate) began: Instant,
    freed: bool,
    tone: Option<(Tone, Way)>,
    pub(crate) opened: Option<Instant>,
    pulse: u64,
    closed: Option<Instant>,
    song: Song,
}

/// The song or playlist chosen for it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Song {
    Untried,
    /// Since when, and when it was last heard.
    Since(Instant, Instant),
    /// None was chosen, or it does not play: the tone.
    No,
}

pub(crate) struct Keeper {
    pub(crate) set_chip: SetChip,
    chip: Option<Chip>,
    asking: Option<(Receiver<Result<(), String>>, Chip)>,
    pub(crate) failed: Option<Instant>,
    /// The clock as last seen, less the time since the start.
    clock: Option<i64>,
    /// When the chip is set a second time after the clock changed.
    pub(crate) again: Option<Instant>,
    asked_clock: Option<Instant>,
    zone: String,
    pub(crate) rings: Option<Ringing>,
    /// The volume of the song an alarm plays, in place of the owner's.
    pub(crate) level: Option<u8>,
    /// The missed alarm is on the screen.
    telling: bool,
}

impl Default for Keeper {
    fn default() -> Self {
        Keeper {
            set_chip: Arc::new(reborn_platform::client::set_wake_alarm),
            chip: None,
            asking: None,
            failed: None,
            clock: None,
            again: None,
            asked_clock: None,
            zone: String::new(),
            rings: None,
            level: None,
            telling: false,
        }
    }
}

impl Keeper {
    /// The player woke: whatever woke it, the chip is set anew.
    pub(crate) fn woke(&mut self) {
        (self.chip, self.failed) = (None, None);
    }
    pub(crate) fn asking(&self) -> bool {
        self.asking.is_some() || self.again.is_some()
    }
    #[cfg(test)]
    pub(crate) fn unanswered(&self) -> bool {
        self.asking.is_some()
    }
    fn set_for(&self, next: i64) -> bool {
        self.chip.is_some_and(|chip| chip.next == Some(next)) && self.failed.is_none()
    }
    /// What to set, or none when the chip is right as it is.
    fn wanted(&self, next: Option<i64>, now: i64, running: i64) -> Option<Chip> {
        let clock = now - running;
        let right = self.chip.is_some_and(|chip| {
            let near = chip.target == next || chip.target.is_some_and(|t| t - now > DAY_S);
            chip.next == next && (chip.clock - clock).abs() <= 2 && near
        });
        let target = next.map(|at| at.min(now + FARTHEST_S));
        (!right).then_some(Chip {
            next,
            target,
            clock,
        })
    }
}

impl Runtime {
    fn alarm_now(&self) -> Option<i64> {
        let set = self.model.alarms.clock_set;
        set.then(|| time_zone::now(&self.ui))
    }
    /// The next alarm's moment; none while the clock is not set.
    fn next_alarm(&self) -> Option<(i64, i64)> {
        let now = self.alarm_now()?;
        let (_, at) = self.model.alarms.next(&time_zone::rule(&self.model), now)?;
        Some((at, now))
    }

    /// Every pass of the main loop.
    pub(crate) fn alarms_tick(&mut self) {
        let asked = self.listening.alarm.asked_clock;
        if asked.is_none_or(|at| at.elapsed() >= CLOCK_ASKED) {
            self.listening.alarm.asked_clock = Some(Instant::now());
            // Without an answer it stays as it was: a cleared chip would lose the alarm.
            if let Some(set) = clock_sane(Path::new(TIME_STATUS)) {
                self.model.alarms.clock_set = set;
            }
        }
        let fixed = self.ui.clock_fixed;
        let running = fixed.unwrap_or_else(|| (boottime_ms() / 1000) as i64);
        if let Some(now) = self.alarm_now() {
            self.alarms_at(now, running);
        }
        self.ringing_tick();
        self.tell_missed();
        self.ui.clocks.plugged = self.listening.headphones == Some(true);
    }

    pub(crate) fn alarms_at(&mut self, now: i64, running: i64) {
        // A sleep under way is finished first; what is due is found after it.
        if self.sleep_prepared {
            return;
        }
        let zone = &self.model.settings.time_zone;
        if self.listening.alarm.zone != *zone {
            let known = !self.listening.alarm.zone.is_empty();
            self.listening.alarm.zone.clone_from(zone);
            if known && !self.model.alarms.list().is_empty() {
                self.model.alarms.from_here(now);
            }
        }
        // One that was just answered still closes its output: the next is found after it.
        let closing = self.listening.alarm.rings.is_some() && !self.ui.alarm_rings();
        if !self.model.alarms.list().is_empty() && !closing {
            let rule = time_zone::rule(&self.model);
            match self.model.alarms.look(&rule, now, running) {
                Some(Found::Ring { alarm, at }) => self.alarm_due(alarm, at),
                Some(Found::Missed { at }) => self.note("alarm_missed", at, "late"),
                None => {}
            }
        }
        if self.model.alarms.unsaved() {
            self.dirty.mark_persistence();
        }
        self.chip_tick(now, running);
    }

    fn note(&self, event: &str, at: i64, why: &str) {
        self.log.emit(
            Level::Info,
            "clock",
            event,
            "Alarm",
            None,
            json!({"at": at, "why": why}),
        );
    }

    fn alarm_due(&mut self, alarm: usize, at: i64) {
        if self.listening.alarm.rings.is_some() {
            return;
        }
        if self.too_low_to_ring() {
            self.model.alarms.unanswered(at);
            return self.note("alarm_missed", at, "battery");
        }
        self.memos_give_way();
        // The timer's end gives way: its tone is closed first.
        self.silence_timer();
        self.note("alarm_rings", at, "due");
        let time = reborn_ui::alarms::moment_label(&self.model, at);
        let last = self.model.alarms.no_more_snoozing();
        self.ui.alert = Some(Alert::AlarmRings { time, last });
        self.listening.alarm.telling = false;
        self.light();
        self.listening.alarm.rings = Some(Ringing {
            alarm,
            at,
            began: Instant::now(),
            freed: false,
            tone: None,
            opened: None,
            pulse: 0,
            closed: None,
            song: Song::Untried,
        });
        self.dirty.mark_render();
    }

    fn chip_tick(&mut self, now: i64, running: i64) {
        let keeper = &mut self.listening.alarm;
        if let Some((answer, chip)) = &keeper.asking {
            let result = match answer.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("no answer".to_owned()),
                Ok(result) => result,
            };
            keeper.chip = Some(*chip);
            let set = chip.target.is_some();
            // One that could not be cleared wakes the player once; that is not worth a try a minute.
            let failed = set && result.is_err();
            keeper.failed = failed.then(Instant::now);
            keeper.asking = None;
            let again = failed && self.ui.clocks.unsure;
            if failed && !again {
                self.tell(reborn_ui::alarms::UNSURE);
            }
            self.ui.clocks.unsure = failed;
            self.dirty.mark_render();
            let (level, error) = match result {
                Ok(()) => (Level::Info, None),
                Err(error) => (Level::Warn, Some(error)),
            };
            // A platform without the request would fill the log.
            if !again {
                let state = json!({"set": set, "error": error});
                self.log
                    .emit(level, "clock", "wake_alarm", "Wake alarm", None, state);
            }
        }
        let next = self.next_alarm().map(|(at, _)| at);
        let keeper = &mut self.listening.alarm;
        if keeper.failed.is_some_and(|at| at.elapsed() >= TRY_AGAIN) {
            keeper.woke();
        }
        let clock = now - running;
        if keeper.clock.is_none_or(|seen| (seen - clock).abs() > 2) {
            keeper.clock = Some(clock);
            keeper.again = Some(Instant::now() + CHIP_FOLLOWS);
        }
        keeper.again = keeper.again.filter(|_| next.is_some());
        if keeper.again.is_some_and(|at| Instant::now() >= at) {
            keeper.again = None;
            keeper.woke();
        }
        // None was ever set by this run: there is nothing to clear.
        if keeper.chip.is_none() && next.is_none() && self.model.alarms.list().is_empty() {
            return;
        }
        let Some(chip) = keeper.wanted(next, now, running) else {
            return;
        };
        let seconds = chip.target.map_or(0, |at| (at - now - LEAD_S).max(1));
        keeper.asking = Some((ask(keeper.set_chip.clone(), seconds), chip));
    }

    /// Before the player is switched off: an alarm it could not ring must not switch it on.
    pub(crate) fn clear_wake_alarm(&mut self) {
        let keeper = &mut self.listening.alarm;
        if keeper.chip.take().is_some() || keeper.asking.take().is_some() {
            let _ = ask(keeper.set_chip.clone(), 0).recv_timeout(Duration::from_secs(2));
        }
    }

    fn too_low_to_ring(&self) -> bool {
        let battery = &self.model.platform.battery;
        let low = !matches!(battery.level, LowBattery::Normal | LowBattery::Low);
        low && battery.charging == ChargingState::OnBattery
    }

    /// Awake shortly before an alarm, and for a nearer one while the chip is not set for it.
    pub(crate) fn alarm_need(&self) -> Option<Need> {
        let (at, now) = self.next_alarm()?;
        let left = at - now;
        let unset = !self.listening.alarm.set_for(at) && left <= AWAKE_FOR_S;
        let wanted = (left <= SOON_S || unset) && !self.too_low_to_ring();
        wanted.then(|| Need::open(AwakeReason::Busy))
    }

    /// A player that cannot sleep is switched off after hours without use: not before an alarm.
    pub(crate) fn alarm_keeps_on(&self) -> bool {
        let next = self.next_alarm();
        let low = self.model.platform.battery.level != LowBattery::Normal;
        !low && next.is_some_and(|(at, now)| at - now <= DAY_S)
    }

    /// When a dark, quiet loop has to look at the alarms again.
    pub(crate) fn alarm_at(&self, now: Instant) -> Option<Instant> {
        let (at, clock) = self.next_alarm()?;
        let due = now + Duration::from_secs(u64::try_from(at - clock).unwrap_or(0));
        let again = self.listening.alarm.failed.map(|at| at + TRY_AGAIN);
        Some(again.map_or(due, |again| due.min(again)))
    }

    /// Where it rings. The speaker only with an empty jack: its level is not for ears.
    pub(crate) fn alarm_way(&self, began: Instant) -> Way {
        let plugged = self.listening.headphones;
        if let AudioOutput::Bluetooth(address) = &self.model.output {
            let pcm = self.bt_state.playback_pcm(address).ok();
            if let Some(pcm) = pcm.filter(|_| began.elapsed() < ON_BLUETOOTH) {
                return Way {
                    output: self.model.output.clone(),
                    speaker: false,
                    pcm: Some(pcm),
                };
            }
        }
        Way {
            output: AudioOutput::Wired,
            speaker: plugged == Some(false),
            pcm: None,
        }
    }

    pub(crate) fn alarm_shape(&self, way: &Way) -> (Shape, u8) {
        let limit = self.model.settings.wired_volume_limit();
        let volume = match way.speaker {
            true => self.model.settings.volume.max(LEAST_ON_SPEAKER),
            false => {
                let own = self.listening.own_volume(&self.model);
                own.max(LEAST_VOLUME).min(limit)
            }
        };
        let shape = Shape {
            length: RINGS,
            level: if way.speaker { 0.8 } else { 0.3 },
            rise: RISE,
        };
        (shape, volume)
    }

    fn ringing_tick(&mut self) {
        let Some(rings) = &mut self.listening.alarm.rings else {
            return;
        };
        if rings.tone.as_ref().is_some_and(|(tone, _)| tone.ended()) {
            rings.tone = None;
        }
        if !self.ui.alarm_rings() {
            if matches!(rings.song, Song::Since(..)) {
                return self.end_song();
            }
            let Some(rings) = &mut self.listening.alarm.rings else {
                return;
            };
            let closed = rings.closed.get_or_insert_with(Instant::now);
            if rings.tone.is_none() || closed.elapsed() >= CLOSING {
                self.listening.alarm.rings = None;
                self.dirty.mark_render();
            } else if let Some((tone, _)) = &rings.tone {
                tone.stop();
            }
            return;
        }
        let (began, at) = (rings.began, rings.at);
        if began.elapsed() >= RINGS || self.too_low_to_ring() {
            let why = if began.elapsed() >= RINGS {
                "unanswered"
            } else {
                "battery"
            };
            self.model.alarms.unanswered(at);
            self.note("alarm_missed", at, why);
            self.save_marks_soon();
            self.ui.close_timer_alert(&self.model);
            return self.dirty.mark_render();
        }
        self.last_activity = Instant::now();
        // The timer's tone still holds the output.
        if self.listening.ring.is_some() {
            return;
        }
        let way = self.alarm_way(began);
        let Some(rings) = &mut self.listening.alarm.rings else {
            return;
        };
        if !rings.freed {
            // The alert is on the screen first: freeing the sound may take two seconds.
            if !self.dirty.render || began.elapsed() >= SHOWN {
                rings.freed = true;
                if self.listening.sound.taken() {
                    let _ = self.release_guest();
                }
            }
            return;
        }
        let (alarm, song) = (rings.alarm, rings.song);
        match song {
            Song::Untried => return self.start_song(alarm, &way),
            Song::Since(began, heard) => return self.follow_song(began, heard, &way),
            Song::No => {}
        }
        match &rings.tone {
            Some((tone, was)) if *was != way => tone.stop(),
            Some(_) => {}
            None if rings.opened.is_some_and(|at| at.elapsed() < REOPEN) => {}
            None => {
                rings.opened = Some(Instant::now());
                let (shape, volume) = self.alarm_shape(&way);
                let open = self.listening.tone_open.clone();
                let volume = Arc::new(AtomicU8::new(volume));
                let tone = self
                    .listening
                    .playback
                    .shaped_tone(open, way.clone(), shape, volume);
                if let Some(rings) = &mut self.listening.alarm.rings {
                    rings.tone = Some((tone, way));
                }
            }
        }
    }

    pub(crate) fn start_song(&mut self, alarm: usize, way: &Way) {
        let members = self.ui.alarm_songs(&self.model, alarm);
        let there = |i: &usize| {
            let track = self.model.library.tracks.get(*i);
            track.is_some_and(|t| t.path.exists())
        };
        let first = members.iter().copied().find(there);
        // Played by the player itself, so only where the player plays, and not over an app.
        let here = self.tone_way().as_ref() == Some(way) && !self.listening.sound.taken();
        let mut song = Song::No;
        if let Some(selected) = first.filter(|_| here) {
            self.model.sleep_timer = None;
            // The start takes its volume from here: never a burst at the owner's.
            self.listening.alarm.level = Some(1);
            let play = Effect::PlayCollection {
                selected,
                members,
                shuffle: ShuffleMode::Off,
                whole: false,
                source: "Alarm".into(),
                origin: None,
            };
            match self.effect(play) {
                Ok(()) => song = Song::Since(Instant::now(), Instant::now()),
                Err(error) => {
                    self.listening.alarm.level = None;
                    self.fail("playback", error);
                }
            }
        }
        if song == Song::No {
            // Whoever was woken decides what plays next.
            let _ = self.interrupt_music();
        }
        if let Some(rings) = &mut self.listening.alarm.rings {
            rings.song = song;
        }
    }

    fn follow_song(&mut self, began: Instant, heard: Instant, way: &Way) {
        let ends = match self.model.playback {
            PlaybackState::Playing => false,
            PlaybackState::Buffering => heard.elapsed() >= STARTS,
            _ => true,
        };
        if ends || self.tone_way().as_ref() != Some(way) {
            return self.end_song();
        }
        if self.model.playback == PlaybackState::Playing {
            if let Some(rings) = &mut self.listening.alarm.rings {
                rings.song = Song::Since(began, Instant::now());
            }
        }
        let (shape, volume) = self.alarm_shape(way);
        let share = began.elapsed().as_secs_f64() / shape.rise.as_secs_f64();
        let now = f64::from(volume) * share.min(1.0);
        let level = (now as u8).max(1);
        self.listening.alarm.level = Some(level);
        self.listening.playback.set_volume(level);
    }

    /// Answered, or it does not play. What still starts must not play later.
    fn end_song(&mut self) {
        self.drop_waiting_play();
        self.pause();
        let closed = self.close_output();
        self.tell_guest_error("alarm_close_failed", &closed);
        self.listening.alarm.level = None;
        self.listening.playback.set_volume(self.sink_volume());
        if let Some(rings) = &mut self.listening.alarm.rings {
            rings.song = Song::No;
        }
        self.dirty.mark_render();
    }

    /// Whether a pulse of the motor is due.
    pub(crate) fn alarm_felt(&mut self, now: Instant) -> bool {
        let wanted = self.ui.alarm_rings() && !self.model.alarms.without_motor;
        let rings = self.listening.alarm.rings.as_mut().filter(|_| wanted);
        let Some(rings) = rings else {
            return false;
        };
        let ms = now.saturating_duration_since(rings.began).as_millis() as u64;
        let pulse = ms / 1000 * 3 + (ms % 1000 / PULSE_MS).min(2) + 1;
        let due = pulse > rings.pulse;
        rings.pulse = pulse;
        due
    }

    /// An input while an alarm rings. True: it goes no further.
    pub(crate) fn alarm_takes(&mut self, input: NormalizedInput) -> bool {
        let Some(answer) = self.ui.alarm_takes(input) else {
            return false;
        };
        match answer {
            Answer::Nothing => {}
            Answer::Snooze => self.snooze_alarm(),
            Answer::Stop => self.stop_alarm(),
        }
        true
    }

    /// Also a headphone button's and the control socket's.
    pub(crate) fn snooze_alarm(&mut self) {
        let alarm = self.listening.alarm.rings.as_ref().map(|rings| rings.alarm);
        let (Some(alarm), Some(now)) = (alarm, self.alarm_now()) else {
            return self.stop_alarm();
        };
        self.light();
        if !self.model.alarms.snooze(alarm, now) {
            return;
        }
        self.answered("snoozed");
        if let Some(until) = self.model.alarms.snoozed_until() {
            let until = reborn_ui::alarms::moment_label(&self.model, until);
            self.tell(format!("Snoozed until {until}"));
        }
    }

    pub(crate) fn stop_alarm(&mut self) {
        self.model.alarms.stop();
        self.light();
        self.answered("stopped");
    }

    fn answered(&mut self, how: &str) {
        let at = self
            .listening
            .alarm
            .rings
            .as_ref()
            .map_or(0, |rings| rings.at);
        self.note("alarm_answered", at, how);
        self.ui.close_timer_alert(&self.model);
        self.save_marks_soon();
        self.dirty.mark_render();
    }

    /// On the first lit screen without another message; read once it is closed.
    fn tell_missed(&mut self) {
        let shown = matches!(self.ui.alert, Some(Alert::AlarmMissed { .. }));
        if self.listening.alarm.telling && !shown {
            self.listening.alarm.telling = false;
            self.model.alarms.read_missed();
            return self.save_marks_soon();
        }
        let free = self.ui.alert.is_none() && !self.model.screen_off && !self.sleep_prepared;
        if let Some(at) = self.model.alarms.missed().filter(|_| free) {
            let time = reborn_ui::alarms::moment_label(&self.model, at);
            self.ui.alert = Some(Alert::AlarmMissed { time });
            self.listening.alarm.telling = true;
            self.dirty.mark_render();
        }
    }
}

fn ask(set: SetChip, seconds: i64) -> Receiver<Result<(), String>> {
    let (answer, answers) = mpsc::channel();
    let thread = std::thread::Builder::new().name("wake-alarm".into());
    // Without a thread nothing answers, which counts as failed.
    let _ = thread.spawn(move || answer.send(set(seconds)));
    answers
}

pub(crate) fn load(root: &Path) -> Alarms {
    Alarms::load(&root.join(FILE)).unwrap_or_default()
}
