//! The stopwatch and the timer in the runtime: their time, the end of a timer and what a running
//! one asks of the player. The stopwatch asks for nothing: it is read off a clock that goes on
//! during sleep.
use crate::{
    playback::tone::{self, Tone, Way},
    Runtime,
};
use reborn_core::platform::{ChargingState, LowBattery};
use reborn_core::{AudioOutput, NormalizedInput};
use reborn_observability::Level;
use reborn_platform::sound::Interrupted;
use reborn_platform::{party::Need, power::AwakeReason, scrobble::boottime_ms};
use serde_json::json;
use std::time::{Duration, Instant};

/// How long the alert may wait for its frame before the sound is freed anyway.
const SHOWN: Duration = Duration::from_secs(1);
/// How long the music waits for the tone's output: a slow Bluetooth answer takes eight seconds.
const CLOSING: Duration = Duration::from_secs(10);

/// The end of a timer: its alert first, then the output closed, then the tone.
pub(crate) struct Ring {
    pub(crate) began: Instant,
    freed: bool,
    /// Ours, interrupted: it goes on once the alert is closed.
    music: Option<Interrupted>,
    tone: Option<(Tone, Way)>,
    /// How often it was felt, once a second.
    felt: u64,
    /// The alert was closed; the tone's output may still be open.
    pub(crate) closed: Option<Instant>,
}

impl Runtime {
    /// Every pass of the main loop.
    pub(crate) fn clocks_tick(&mut self) {
        self.alarms_tick();
        self.memos_tick();
        self.clocks_at(boottime_ms());
        self.ring_tick();
    }

    pub(crate) fn clocks_at(&mut self, now: u64) {
        let lit = !self.model.screen_off;
        let before = self.ui.clocks.shown(&self.model);
        self.ui.clocks.now = now;
        if lit && self.ui.clocks.shown(&self.model) != before {
            self.dirty.mark_render();
        }
        // A sleep under way is finished first; the end is found after it.
        if self.sleep_prepared || self.ringing() {
            return;
        }
        let Some(timer) = self.ui.clocks.ended() else {
            return;
        };
        self.log.emit(
            Level::Info,
            "sleep_timer",
            "timer_ended",
            "Timer ended",
            None,
            json!({"minutes": timer.minutes, "lit": lit, "guest": self.listening.sound.taken()}),
        );
        self.memos_give_way();
        let length = reborn_ui::clocks::length_label(timer.minutes);
        self.ui.show_timer_over(length);
        self.light();
        self.listening.ring = Some(Ring {
            began: self.last_activity,
            freed: false,
            music: None,
            tone: None,
            felt: 0,
            closed: None,
        });
        self.dirty.mark_render();
    }

    pub(crate) fn light(&mut self) {
        if self.model.screen_off {
            if let Err(error) = self.effect(reborn_core::Effect::ScreenWake) {
                self.fail("ui", error);
            }
        }
        self.last_activity = Instant::now();
    }

    pub(crate) fn ring_tick(&mut self) {
        let Some(ring) = &mut self.listening.ring else {
            return;
        };
        let over = ring.tone.as_ref().is_none_or(|(tone, _)| tone.ended());
        if !self.ui.timer_rings() {
            let closed = ring.closed.get_or_insert_with(Instant::now);
            if !over && closed.elapsed() < CLOSING {
                // Its output is closed before the music opens it.
                ring.tone.iter().for_each(|(tone, _)| tone.stop());
                return;
            }
            let ring = self.listening.ring.take();
            if let Some(music) = ring.and_then(|ring| ring.music) {
                self.music_goes_on(music);
            }
            self.dirty.mark_render();
            return;
        }
        if over {
            ring.tone = None;
        }
        if !ring.freed {
            // The alert is on the screen first: freeing the sound may take two seconds.
            if !self.dirty.render || ring.began.elapsed() >= SHOWN {
                ring.freed = true;
                self.start_tone();
            }
            return;
        }
        let way = self.tone_way();
        if let Some(Ring {
            tone: Some((tone, was)),
            ..
        }) = &self.listening.ring
        {
            // Headphones pulled out or gone: silent, never on another output.
            if way.as_ref() != Some(was) {
                tone.stop();
            }
        }
    }

    fn start_tone(&mut self) {
        let (closed, music) = if self.listening.sound.taken() {
            (self.release_guest(), None)
        } else {
            self.interrupt_music()
        };
        let way = self.tone_way().filter(|_| closed.is_ok());
        let tone = way.map(|way| {
            let playback = &self.listening.playback;
            playback.set_volume(self.sink_volume());
            let tone = playback.tone(self.listening.tone_open.clone(), way.clone());
            (tone, way)
        });
        if let Some(ring) = &mut self.listening.ring {
            (ring.music, ring.tone) = (music, tone);
        }
    }

    /// The output the music would use; none with an empty jack and the speaker off.
    pub(crate) fn tone_way(&self) -> Option<Way> {
        let output = self.model.output.clone();
        let speaker = self.speaker_route();
        let pcm = match &output {
            AudioOutput::Bluetooth(address) => Some(self.bt_state.playback_pcm(address).ok()?),
            AudioOutput::Wired if speaker || self.listening.headphones == Some(true) => None,
            AudioOutput::Wired => return None,
        };
        Some(Way {
            output,
            speaker,
            pcm,
        })
    }

    /// A button while the timer rings: it closes the alert, lights the screen and does no more.
    pub(crate) fn timer_takes(&mut self, input: NormalizedInput) -> bool {
        if self.alarm_takes(input) {
            return true;
        }
        let rings = self.ui.timer_rings();
        let taken = self.ui.timer_takes(&self.model, input);
        if rings && !self.ui.timer_rings() {
            self.timer_silenced();
        }
        taken
    }

    /// As a button does, for headphones and the control socket. True: it rang.
    pub(crate) fn silence_timer(&mut self) -> bool {
        if self.ui.alarm_rings() {
            self.snooze_alarm();
            return true;
        }
        let rings = self.ui.timer_rings();
        if rings {
            self.ui.close_timer_alert(&self.model);
            self.timer_silenced();
        }
        rings
    }

    fn timer_silenced(&mut self) {
        if self.model.screen_off {
            self.tell("The timer ended");
        }
        self.light();
        self.dirty.mark_render();
    }

    /// The timer rings, or its tone still holds the output.
    pub(crate) fn ringing(&self) -> bool {
        self.listening.alarm.rings.is_some() || self.timer_sounds()
    }

    fn timer_sounds(&self) -> bool {
        self.listening.ring.as_ref().is_some_and(|ring| {
            !self.ui.timer_rings()
                || !ring.freed
                || ring.tone.is_some()
                || ring.began.elapsed() < tone::LENGTH
        })
    }

    /// Whether the end of the timer is felt now: once a second, as long as the tone.
    pub(crate) fn timer_felt(&mut self, now: Instant) -> bool {
        let rings = self.ui.timer_rings();
        let Some(ring) = self.listening.ring.as_mut().filter(|_| rings) else {
            return false;
        };
        let due = ring.felt < tone::LENGTH.as_secs()
            && now >= ring.began + Duration::from_secs(ring.felt);
        ring.felt += u64::from(due);
        due
    }

    /// A running timer keeps the player awake: whether the clock can wake it from sleep is not
    /// known yet (y2r-qnwh.14). A nearly empty battery goes first.
    pub(crate) fn timer_need(&self) -> Option<Need> {
        let battery = &self.model.platform.battery;
        let low = !matches!(battery.level, LowBattery::Normal | LowBattery::Low);
        let empty = low && battery.charging == ChargingState::OnBattery;
        let runs = self.ui.clocks.timer.is_some() && !empty;
        runs.then(|| Need::open(AwakeReason::Busy))
    }

    /// When a dark, quiet loop has to look at the timer again.
    pub(crate) fn timer_due(&self, now: Instant) -> Option<Instant> {
        let left = self.ui.clocks.timer?.left(boottime_ms());
        Some(now + left)
    }
}
