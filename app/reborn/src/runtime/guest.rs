//! The sound given to a guest, and back to the music.
use crate::*;
use reborn_platform::sound::{Interrupted, Quiet, Route, Step};

impl Runtime {
    /// Let a guest in once the player's own output is closed, see it out, or tell it the output.
    pub(crate) fn sound_tick(&mut self) {
        if self.sound_due() {
            let left = (self.listening.sound.next() == Some(Step::End)).then(|| self.end_guest());
            if self.sound_due() {
                self.admit_guest(left.flatten());
            } else if let Some(music) = left.flatten() {
                self.music_goes_on(music);
            }
            self.dirty.mark_render();
        } else if self.listening.sound.taken() {
            self.guest_follows_output();
        }
    }
    /// A guest comes or goes in the next pass, which then waits for nothing. Nobody comes while a
    /// sleep is prepared.
    pub(crate) fn sound_due(&self) -> bool {
        match self.listening.sound.next() {
            Some(Step::Admit) => {
                !self.sleep_prepared
                    && self.listening.ring.is_none()
                    && self.listening.alarm.rings.is_none()
            }
            Some(Step::End) => true,
            None => false,
        }
    }
    /// `left`: music that the guest just gone had interrupted.
    /// The player's own output closed for a while; how to go on with the music that played.
    pub(crate) fn interrupt_music(&mut self) -> (Result<(), String>, Option<Interrupted>) {
        let playing = self.music_active();
        if playing {
            // As the listener's own Pause: a song that still starts stays the chosen one.
            if let Err(error) = self.effect(Effect::TogglePlayback) {
                self.tell_guest_error("guest_pause_failed", &Err(error));
            }
        }
        self.drop_waiting_play();
        let closed = self.close_output();
        self.tell_guest_error("guest_refused", &closed);
        let music = playing.then(|| Interrupted {
            paused_at: self.listening.paused_at,
            speaker: self.speaker_route(),
        });
        (closed, music)
    }
    fn admit_guest(&mut self, left: Option<Interrupted>) {
        let (closed, music) = self.interrupt_music();
        self.listening.sound.admit(closed, music.or(left));
    }
    fn end_guest(&mut self) -> Option<Interrupted> {
        let (released, music) = self.listening.sound.end();
        self.tell_guest_error("guest_release_failed", &released);
        self.drop_waiting_play();
        music.filter(|_| !self.sleep_prepared)
    }
    /// The music a silent guest interrupted, if it still is as it was left.
    pub(crate) fn music_goes_on(&mut self, music: Interrupted) {
        let goes_on = self.model.playback == PlaybackState::Paused
            && self.listening.paused_at == music.paused_at
            && (music.speaker || !self.speaker_route());
        if goes_on {
            if let Err(error) = self.with_model_action(|runtime| runtime.toggle()) {
                self.fail("playback", error);
            }
        }
    }
    pub(crate) fn drop_waiting_play(&mut self) {
        self.listening.drop_waiting_play();
    }
    pub(crate) fn end_lost_wait(&mut self) {
        self.listening.end_lost_wait();
    }
    fn guest_follows_output(&mut self) {
        let (level, transport) = match &self.model.output {
            AudioOutput::Wired => (Some(self.model.settings.hp_level), None),
            AudioOutput::Bluetooth(address) => {
                let pcm = self.bt_state.playback_pcm(address).ok();
                (None, pcm.map(|pcm| pcm.transport_generation))
            }
        };
        let route = Route {
            output: self.model.output.clone(),
            speaker: self.speaker_route(),
            level,
            transport,
        };
        let waits = self.awaits_lost_peer()
            && self
                .listening
                .lost_peer
                .as_ref()
                .is_some_and(|l| l.play.is_some());
        if self.listening.sound.follow(route, waits) {
            self.tell(HEADPHONES_LOST);
            self.dirty.mark_render();
        }
    }
    /// Close what a pause holds and what is kept open for clicks.
    pub(crate) fn close_output(&mut self) -> Result<(), String> {
        self.abandon_pending_reconfiguration();
        self.listening.held_since = None;
        self.listening.seek_until = None;
        self.model.invalidate();
        self.listening.active_transport_generation = None;
        self.listening.playback.stop_and_wait(self.model.generation)
    }
    pub(crate) fn tell_guest_error(&self, event: &'static str, result: &Result<(), String>) {
        if let Err(error) = result {
            self.log
                .emit(Level::Warn, "audio", event, error, None, json!({}));
        }
    }
    /// The headphones left the jack: a guest does not go on from the speaker.
    pub(crate) fn guest_unplugged(&mut self) {
        if matches!(self.model.output, AudioOutput::Wired)
            && self.listening.sound.quiet(Quiet::Unplugged)
        {
            self.tell(HEADPHONES_LOST);
        }
    }
    /// The guest's device closed, before a sleep.
    pub(crate) fn release_guest(&mut self) -> Result<(), String> {
        let released = self.listening.sound.release();
        self.tell_guest_error("guest_release_failed", &released);
        released
    }
}

impl Listening {
    /// A Play that waits for lost headphones was the other one's.
    pub(crate) fn drop_waiting_play(&mut self) {
        if let Some(lost) = self.lost_peer.as_mut() {
            lost.play = None;
        }
    }

    /// The listener ends the wait: a guest's key that waited is dropped, as a Play is.
    pub(crate) fn end_lost_wait(&mut self) {
        if self
            .lost_peer
            .take()
            .is_some_and(|lost| lost.play.is_some())
        {
            self.sound.quiet(Quiet::HeadphonesLost);
        }
    }
}
