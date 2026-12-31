//! The transport: loading a track, seeking, pause and resume, the next track, the jack and outputs.
use crate::*;
use reborn_platform::sound::Quiet;

impl Runtime {
    pub(crate) fn checkpoint(&mut self) {
        // Where the playing audiobook is, with every session checkpoint.
        self.save_book();
        self.write_shelf();
        self.write_marks();
        self.write_heard();
        self.dirty.mark_persistence();
        if self.listening.playback.has_pending_start()
            || self.listening.pending_reconfiguration.is_some()
        {
            return;
        }
        let saved = self.model.checkpoint(&self.root.join("state/session.json"));
        self.session_saved(saved, Instant::now());
    }
    /// The listener cleared something that `file` holds: its copies must not bring it back.
    pub(crate) fn forget_copies(&self, file: &str) {
        reborn_core::copies::forget(&self.root.join(file));
    }
    /// Playback moved on and nothing else changed: save the position alone. Without a session to
    /// put it beside, the session.
    pub(crate) fn checkpoint_position(&mut self) {
        self.save_book();
        self.write_shelf();
        if self.listening.playback.has_pending_start()
            || self.listening.pending_reconfiguration.is_some()
        {
            return;
        }
        let session = self.root.join("state/session.json");
        match self.model.checkpoint_position(&session) {
            Ok(()) => self.dirty.position = false,
            Err(_) => self.checkpoint(),
        }
    }
    pub(crate) fn load(&mut self) -> Result<(), String> {
        if let Some(refusal) = self.listening.sound.refusal() {
            // The model goes back to what it was.
            self.listening.reconfiguration_attempted = true;
            return Err(refusal);
        }
        if self.wait_for_lost_peer() {
            return Ok(());
        }
        // The output may just have become headphones with their own volume.
        self.sync_bt_volume();
        self.listening
            .playback
            .set_balance(self.model.settings.balance);
        // Restore coordinator-owned cores before decoder/device startup.
        self.listening
            .playback_hints
            .publish(reborn_platform::workload::playback_class(
                true,
                self.model.settings.playback_heavy(),
                false,
            ));
        self.listening.reconfiguration_attempted = true;
        let track = self.model.current().cloned().ok_or("queue is empty")?;
        let radio = track.is_radio();
        if !radio && !track.path.is_file() {
            return Err("track source unavailable".into());
        }
        let _source = if radio {
            None
        } else {
            Some(storage::pin_track(
                &track,
                &self.model.settings.music_directory,
            )?)
        };
        let music_root = self.model.settings.music_directory.clone();
        let output = self.model.output.clone();
        if output == AudioOutput::Wired {
            self.log_wired_start_with_peer();
        }
        // #28: the jack output plays on the speaker while nothing is in it.
        let speaker = self.speaker_route();
        self.model.speaker_active = speaker;
        // Whatever led here, the output's own equalizer plays (#222).
        self.follow_output_eq();
        let bluetooth_pcm = match &output {
            AudioOutput::Bluetooth(address) => Some(self.bt_state.playback_pcm(address)?),
            AudioOutput::Wired => None,
        };
        let generation = self.model.generation.wrapping_add(1);
        self.listening.transition_generation = Some(generation);
        let entry_id = self
            .model
            .current_entry_id()
            .unwrap_or(QueueEntryId(self.model.queue_position as u64 + 1));
        // A station is never pre-opened for gapless playback: that would start
        // a second network transfer.
        // (`upcoming` leaves stations and Repeat One without a next song.)
        let (queue, queue_entry_ids) = self.model.upcoming(UPCOMING);
        let eq = self.model.settings.active_eq();
        let loaded = (self.model.settings.replay_gain, eq.clone());
        let fade_in = dsp_rise_fades(self.listening.loaded_dsp.as_ref(), &loaded);
        let dsp = reborn_media::DspConfig {
            volume: self.sink_volume(),
            replay_gain: self.model.settings.replay_gain,
            eq_enabled: eq.is_some(),
            preamp_db: eq.as_ref().map_or(0.0, |(preamp, _)| *preamp),
            eq_bands: eq.map(|(_, bands)| bands).unwrap_or_default(),
            // A book's parts follow each other without a crossfade.
            crossfade_ms: if self.model.book_part().is_some() {
                0
            } else {
                self.model.settings.crossfade_ms
            },
            // A book's own speed; music always plays at its own.
            speed: self.model.book_part().map_or(1.0, |(book, _)| book.speed),
        };
        let request_parts = (
            track,
            entry_id,
            queue,
            queue_entry_ids,
            self.model.position_ms,
            generation,
            dsp,
            self.model.settings.gapless_enabled,
            self.log.correlation(),
            fade_in,
        );
        let log = self.log.clone();
        let correlation = self.log.correlation();
        let plan_output = output.clone();
        self.listening.sink_release_started = true;
        let playback = &mut self.listening.playback;
        run_sink_reconfiguration(
            playback,
            generation,
            |kept| {
                match bluetooth_pcm.as_ref() {
                    Some(pcm) => keeps_bluetooth_sink(kept, &output, pcm),
                    None => keeps_wired_sink(kept, &output) && kept.speaker == speaker,
                }
                .then(|| kept.clone())
            },
            || {
                match bluetooth_pcm.as_ref() {
                    Some(pcm) => reborn_audio::AlsaSink::plan_bluetooth(
                        &plan_output,
                        pcm,
                        log.clone(),
                        correlation,
                    ),
                    None => reborn_audio::AlsaSink::plan(&plan_output, log.clone(), correlation),
                }
                .map(|(mut spec, _planned)| {
                    spec.speaker = speaker;
                    spec
                })
            },
            move |playback, spec| {
                let (
                    track,
                    entry_id,
                    queue,
                    queue_entry_ids,
                    position,
                    generation,
                    dsp,
                    gapless_enabled,
                    id,
                    fade_in,
                ) = request_parts;
                playback.begin_start_with_gapless(playback::LoadRequest {
                    track,
                    music_root,
                    entry_id,
                    queue,
                    queue_entry_ids,
                    position,
                    spec,
                    generation,
                    dsp,
                    gapless_enabled,
                    id,
                    fade_in,
                })
            },
        )?;
        self.listening.loaded_dsp = Some(loaded);
        self.model.generation = generation;
        self.model.playback = PlaybackState::Buffering;
        self.model.reopening = false;
        self.listening.active_transport_generation =
            bluetooth_pcm.as_ref().map(|pcm| pcm.transport_generation);
        // The same song opened again (a seek, a resume) keeps its cover on screen; another song
        // shows the last one's until its own comes.
        self.hold_art();
        self.dirty.mark_both();
        Ok(())
    }
    /// Move the position by `delta` ms. While playing, the sound holds and
    /// playback restarts once at the target after the last step
    /// (`apply_seek`); while paused, the next Play starts there.
    pub(crate) fn seek_by(&mut self, delta: i64) {
        self.seek_to(self.model.position_ms.saturating_add_signed(delta));
    }
    /// Move to `target` ms, as `seek_by`.
    pub(crate) fn seek_to(&mut self, target: u64) {
        let Some(length) = self.model.current().map(|t| t.duration_ms) else {
            return;
        };
        // A song of unknown length has no end to stop at.
        self.model.position_ms = match length {
            0 => target,
            _ => target.min(length - 1),
        };
        if matches!(
            self.model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        ) {
            self.listening.playback.hold(true);
            self.listening.seek_until = Some(Instant::now() + SEEK_SETTLE);
        } else if self.listening.playback.is_held() {
            // A held pause would continue from the old place.
            self.release_hold();
        }
        self.dirty.mark_both();
    }
    /// The collected seek: restart at the target once the steps stopped and
    /// no restart is in progress.
    pub(crate) fn apply_seek(&mut self) {
        if self.listening.seek_until.is_none_or(|until| {
            Instant::now() < until || self.listening.pending_reconfiguration.is_some()
        }) {
            return;
        }
        self.listening.seek_until = None;
        if !matches!(
            self.model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        ) {
            return;
        }
        let result = self.with_model_action(|runtime| {
            runtime.load()?;
            // The song on screen opens again at the target: no "Starting…" over its tag.
            runtime.model.reopening = runtime.model.playback == PlaybackState::Buffering;
            Ok(())
        });
        if let Err(error) = result {
            self.fail("playback", error);
        }
    }
    /// How long a pause holds its sink: a few seconds on Bluetooth, minutes on the wired codec.
    /// Crossfade's heavy class at this point of the song (none for an audiobook part, which
    /// never crossfades): only around a track change (power plan 2026-12, 3a).
    pub(crate) fn crossfade_heavy(&self) -> bool {
        self.model.book_part().is_none()
            && self.model.settings.playback_heavy_at(
                self.model.position_ms,
                self.model.current().map_or(0, |t| t.duration_ms),
            )
    }
    pub(crate) fn hold_limit(&self) -> Duration {
        self.listening.hold_limit(&self.model)
    }
    /// Give the held pipeline back (after a long pause, before sleep).
    pub(crate) fn release_hold(&mut self) {
        self.release_hold_with(false);
    }
    pub(crate) fn release_hold_with(&mut self, wait: bool) {
        self.listening
            .release_hold_with(&mut self.model, &self.log, wait);
    }
    /// Continue a pause held in place: no decoder, file or device restart.
    pub(crate) fn resume_in_place(&mut self) -> bool {
        // A held stream on the other route (headphones went in or out while
        // paused; the kernel turned a held speaker off) opens anew instead.
        if self.model.playback != PlaybackState::Paused
            || !self.listening.playback.is_held()
            || self.listening.pending_reconfiguration.is_some()
            || self.model.speaker_active != self.speaker_route()
            || self.awaits_lost_peer()
        {
            return false;
        }
        self.listening
            .playback_hints
            .publish(reborn_platform::workload::playback_class(
                true,
                self.model.settings.playback_heavy(),
                false,
            ));
        self.listening.playback.hold(false);
        self.listening.held_since = None;
        self.model.playback = PlaybackState::Playing;
        self.log.emit(
            Level::Info,
            "playback",
            "resumed",
            "Playback resumed in place",
            None,
            json!({"position_ms":self.model.position_ms}),
        );
        self.dirty.mark_both();
        self.checkpoint();
        true
    }
    pub(crate) fn pause(&mut self) {
        self.listening.paused_at = Some(Instant::now());
        self.listening.playback_hints.clear();
        // A file paused while it plays holds in place: resume is instant. A
        // station (live), a start in progress or a pending seek release.
        // Bluetooth holds too, as a phone does: the stream stays started and
        // carries silence (the sink thread's bridge; never drained, paused or
        // prepared again inside BlueALSA, which left AirPods silent, F43), and
        // `hold_limit` later releases the sink, the headphones' Suspend.
        if self.model.playback == PlaybackState::Playing
            && self.listening.pending_reconfiguration.is_none()
            && self.listening.seek_until.is_none()
            && self.model.current().is_some_and(|t| !t.is_radio())
        {
            self.listening.playback.hold(true);
            self.listening.held_since = Some(Instant::now());
            self.model.playback = PlaybackState::Paused;
            self.log.emit(
                Level::Info,
                "playback",
                "paused",
                "Playback paused in place",
                None,
                json!({"position_ms":self.model.position_ms,"in_place":true}),
            );
            self.dirty.mark_both();
            self.checkpoint();
            return;
        }
        self.listening.seek_until = None;
        self.listening.held_since = None;
        self.abandon_pending_reconfiguration();
        self.log.emit(
            Level::Info,
            "playback",
            "paused",
            "Playback paused and sink released",
            None,
            json!({"position_ms":self.model.position_ms}),
        );
        self.model.invalidate();
        self.listening.playback.stop(self.model.generation);
        self.listening.active_transport_generation = None;
        self.model.playback = PlaybackState::Paused;
        self.dirty.mark_both();
        self.checkpoint();
    }
    pub(crate) fn fail_active_transport(&mut self, error: &str) {
        self.abandon_pending_reconfiguration();
        self.model.invalidate();
        self.listening.playback.stop(self.model.generation);
        self.listening.active_transport_generation = None;
        self.model.playback = PlaybackState::Error;
        self.model.last_error = Some(error.to_owned());
        self.blank_art();
        self.dirty.mark_both();
        self.log.emit(
            Level::Error,
            "bluetooth",
            "transport_invalidated",
            error,
            None,
            json!({"recovery":"stopped_without_sink"}),
        );
        self.checkpoint();
    }
    pub(crate) fn toggle(&mut self) -> Result<(), String> {
        if matches!(
            self.model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        ) {
            self.pause();
            Ok(())
        } else if let Some(back) = self.book_rewind() {
            // A book continues a little before where it was left.
            self.release_hold();
            self.model.position_ms = self.model.position_ms.saturating_sub(back);
            self.listening.paused_at = None;
            self.load()
        } else {
            self.resume()
        }
    }
    /// Play from where the queue stands: in place, or from the start once it ran out (#319).
    pub(crate) fn resume(&mut self) -> Result<(), String> {
        if self.resume_in_place() {
            return Ok(());
        }
        self.model.continue_after_run_out();
        self.load()
    }

    /// The song ended. `paused`: a pause (headphones pulled too) came as it did, so the next
    /// one waits for Play.
    pub(crate) fn finish_track(&mut self, paused: bool) -> Result<(), String> {
        self.with_model_action(|runtime| runtime.finish_track_inner(paused))
    }
    /// Start the song now current, or leave it ready at its start.
    pub(crate) fn go_on(&mut self, paused: bool) -> Result<(), String> {
        if !paused {
            return self.load();
        }
        self.release_hold();
        self.model.invalidate();
        self.listening.playback.stop(self.model.generation);
        self.listening.active_transport_generation = None;
        self.model.playback = PlaybackState::Paused;
        self.dirty.mark_both();
        self.checkpoint();
        Ok(())
    }
    fn finish_track_inner(&mut self, paused: bool) -> Result<(), String> {
        // A book plays its parts in order once, whatever Repeat says.
        if let Some(result) = self.finish_book_part(paused) {
            return result;
        }
        let paused = self.sleep_at_repeat() || paused;
        // Without any sound, a song on repeat would start over as fast as it can open.
        let silent = self.model.position_ms == 0
            && match self.model.settings.repeat {
                reborn_core::RepeatMode::Track => true,
                reborn_core::RepeatMode::All => self.model.queue.len() == 1,
                reborn_core::RepeatMode::Off => false,
            };
        match self.model.settings.repeat {
            _ if silent => {
                self.release_hold();
                self.model.playback = PlaybackState::Stopped;
                self.checkpoint();
                Ok(())
            }
            reborn_core::RepeatMode::Track => {
                self.model.position_ms = 0;
                self.go_on(paused)
            }
            reborn_core::RepeatMode::All => {
                if self.model.queue.is_empty() {
                    return Ok(());
                }
                self.next_present(true);
                self.go_on(paused)
            }
            reborn_core::RepeatMode::Off => {
                if self.model.queue_position + 1 < self.model.queue.len() {
                    self.next_present(false);
                    self.go_on(paused)
                } else {
                    // Play goes on to a song added since, or starts the queue again.
                    self.release_hold();
                    self.model.run_out();
                    self.model.playback = PlaybackState::Stopped;
                    self.checkpoint();
                    Ok(())
                }
            }
        }
    }
    /// Move on to the next song whose file is there; with none, to the last one tried.
    fn next_present(&mut self, wrap: bool) {
        let passed = self.listening.went_on_to.take().map_or(0, |(_, n)| n);
        for _ in 0..self.model.queue.len() {
            if self.model.queue_position + 1 < self.model.queue.len() {
                self.model.step(1);
            } else if wrap {
                // Your queued songs that played leave; the start follows.
                self.model.wrap();
            } else {
                break;
            }
            if self
                .model
                .current()
                .is_some_and(|t| t.is_radio() || t.path.is_file())
            {
                break;
            }
        }
        self.listening.went_on_to = self.model.current_entry_id().map(|id| (id, passed));
    }
    /// The song the player went on to by itself cannot be opened, and another one follows: pass
    /// over it, as the decoder does with songs it opens ahead.
    pub(crate) fn passes_over(&self) -> bool {
        let Some((id, passed)) = self.listening.went_on_to else {
            return false;
        };
        let follows = self.model.queue_position + 1 < self.model.queue.len();
        self.model.current_entry_id() == Some(id)
            && self.listening.playback.unopened().contains(&id)
            && passed + 1 < self.model.queue.len()
            && match self.model.settings.repeat {
                reborn_core::RepeatMode::Track => false,
                reborn_core::RepeatMode::All => true,
                reborn_core::RepeatMode::Off => follows,
            }
    }
    pub(crate) fn pass_over_unopened(&mut self) -> Result<(), String> {
        // The output may still be opening for it.
        if self.listening.went_on_to.is_none()
            || self.model.playback != PlaybackState::Error
            || self.listening.pending_reconfiguration.is_some()
            || !self.passes_over()
        {
            return Ok(());
        }
        if let Some((_, passed)) = &mut self.listening.went_on_to {
            *passed += 1;
        }
        self.finish_track(false)
    }
    /// F51 (reports 666edc3c, 46be199c): a sleep turns Bluetooth off and a
    /// link drops now and then; the output then falls back to the jack, and a
    /// Play in the seconds before the headphones returned played there (since
    /// #28 out loud on the speaker). With nothing in the jack, Play waits for
    /// them instead; the output follows them when they are back.
    pub(crate) fn awaits_lost_peer(&self) -> bool {
        !self.bluetooth_off_by_user
            && self.listening.lost_peer.as_ref().is_some_and(|lost| {
                lost.applies(
                    &self.model.output,
                    self.listening.headphones,
                    Instant::now(),
                )
            })
    }
    /// A start on the jack (or the speaker) while Bluetooth headphones are connected: music on the
    /// speaker with the speaker connected is this. Say what the peer looked like at that moment.
    fn log_wired_start_with_peer(&self) {
        for device in self
            .bt_state
            .devices
            .iter()
            .filter(|d| d.connected && d.audio)
        {
            self.log.emit(
                Level::Info,
                "audio",
                "play_on_wired_with_peer",
                "Playback started on the jack with a Bluetooth peer connected",
                None,
                json!({
                    "address":device.address,
                    "settling":device.settling,
                    "not_ready":self.bt_state.playback_rate(&device.address).err(),
                    "lost_peer":self.listening.lost_peer.is_some(),
                    "pending_reconfiguration":self.listening.pending_reconfiguration.is_some(),
                }),
            );
        }
    }
    pub(crate) fn wait_for_lost_peer(&mut self) -> bool {
        if !self.awaits_lost_peer() {
            return false;
        }
        let Some(lost) = self.listening.lost_peer.as_mut() else {
            return false;
        };
        lost.play.get_or_insert_with(Instant::now);
        let address = lost.address.clone();
        let name = self
            .bt_name(&address)
            .unwrap_or_else(|| "Bluetooth headphones".into());
        self.tell(format!("Waiting for {name}…"));
        self.log.emit(
            Level::Info,
            "audio",
            "play_waits_for_bluetooth",
            "Play waits for the Bluetooth headphones just lost",
            None,
            json!({}),
        );
        self.dirty.mark_both();
        true
    }
    /// The name of the Bluetooth device with this address, when it has one.
    pub(crate) fn bt_name(&self, address: &str) -> Option<String> {
        self.bt_state
            .devices
            .iter()
            .find(|d| d.address.eq_ignore_ascii_case(address))
            .map(|d| d.name.clone())
            .filter(|name| !name.is_empty())
    }
    /// A Play that waited too long gives up; afterwards the jack (or the
    /// speaker) plays again like before.
    pub(crate) fn lost_peer_tick(&mut self) {
        let now = Instant::now();
        let Some(lost) = self.listening.lost_peer.as_mut() else {
            return;
        };
        if self.bt_state.available || self.bt_state.service == "failed" {
            lost.radio.get_or_insert(now);
        }
        if lost.gave_up(now) {
            self.listening.lost_peer = None;
            self.listening.sound.quiet(Quiet::HeadphonesLost);
            self.tell("Bluetooth headphones didn't come back. Press Play to use the player.");
            self.log.emit(
                Level::Info,
                "audio",
                "bluetooth_wait_ended",
                "The Bluetooth headphones did not return in time",
                None,
                json!({}),
            );
            self.dirty.mark_render();
        } else if lost.expired(now) {
            self.listening.lost_peer = None;
        }
    }
    /// A wheel click (#67, #77): over the music that plays, in the paused stream when it is on the
    /// output the jack calls for, else in a headphone or speaker sink the sink thread keeps (or
    /// opens) for clicks. Bluetooth never clicks; neither does an empty jack with the speaker off.
    pub(crate) fn wheel_click(&mut self) {
        if self.listening.sound.taken() {
            return;
        }
        let speaker = self.speaker_route();
        if !matches!(self.model.output, AudioOutput::Wired)
            || !(speaker || self.listening.headphones == Some(true))
        {
            return;
        }
        if self.listening.playback.is_held() && self.model.speaker_active != speaker {
            // Paused on the other output: Play opens anew anyway.
            self.release_hold();
        }
        self.listening.playback.set_volume(self.sink_volume());
        if self.listening.playback.is_held() {
            self.listening.playback.click(None);
        } else if self.model.playback == PlaybackState::Playing {
            self.listening.playback.click_over_music();
        } else if let Some(spec) = self.listening.click_spec(&self.log, speaker) {
            self.listening.playback.click(Some(spec));
        }
    }
    pub(crate) fn speaker_route(&self) -> bool {
        self.listening.speaker_route(&self.model)
    }
    /// The output the equalizer belongs to now (#222): the speaker counts as its own.
    pub(crate) fn eq_output(&self) -> reborn_core::EqOutput {
        reborn_core::EqOutput::current(&self.model.output, self.speaker_route(), |address| {
            self.bt_name(address).unwrap_or_default()
        })
    }
    /// Hand the equalizer to the output in use (after the output, the jack or the speaker route
    /// changed). True when what plays changes, so a held pause must not resume with the old one.
    pub(crate) fn follow_output_eq(&mut self) -> bool {
        let before = self.model.settings.active_eq();
        let out = self.eq_output();
        if !self.model.settings.follow_output_eq(out) {
            return false;
        }
        self.log.emit(
            Level::Info,
            "audio",
            "eq_follows_output",
            "The equalizer follows the output",
            None,
            json!({"output":self.model.output,"speaker":self.speaker_route()}),
        );
        self.dirty.mark_both();
        self.model.settings.active_eq() != before
    }
    /// The jack changed (#28). As stock: headphones in move a playing
    /// speaker to them; headphones out pause what played in them.
    pub(crate) fn jack_changed(&mut self, plugged: bool) -> Result<(), String> {
        let before = self.listening.headphones.replace(plugged);
        if before == Some(plugged) {
            return Ok(());
        }
        let active = matches!(
            self.model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        );
        let wired = matches!(self.model.output, AudioOutput::Wired);
        if wired && !plugged {
            self.listening.output_by_hand = false;
        }
        self.log.emit(
            Level::Info,
            "audio",
            "jack",
            if plugged {
                "Headphones plugged in"
            } else {
                "Headphones unplugged"
            },
            None,
            json!({"plugged":plugged,"playing":active,"speaker_active":self.model.speaker_active}),
        );
        match jack_move(wired, active, plugged, before, self.model.speaker_active) {
            JackMove::ToHeadphones => self.load()?,
            JackMove::Pause => {
                self.pause();
                // #62: say why the music stopped, as a lost Bluetooth peer does.
                self.tell(HEADPHONES_LOST);
            }
            JackMove::Nothing if !active && self.model.playback != PlaybackState::Paused => {
                self.model.speaker_active = self.speaker_route();
            }
            JackMove::Nothing => {}
        }
        if plugged {
            // A choice of its own (`LostPeer::applies`): what waited goes on here, and the wait
            // neither runs out nor starts music when the lost headphones return.
            self.drop_waiting_play();
        } else {
            self.guest_unplugged();
        }
        // Speaker and headphones each have their own equalizer; a held pause on the other route
        // opens anew anyway (`resume_in_place`).
        self.follow_output_eq();
        self.dirty.mark_both();
        Ok(())
    }
    /// The listener's own choice of the output.
    pub(crate) fn choose_output(&mut self, out: AudioOutput) -> Result<(), String> {
        self.switch(out)?;
        self.listening.output_by_hand = true;
        Ok(())
    }
    pub(crate) fn switch(&mut self, out: AudioOutput) -> Result<(), String> {
        if let AudioOutput::Bluetooth(address) = &out {
            self.bt_state.playback_rate(address)?;
        }
        // The headphones a Play waited for are back: it plays there now.
        let waited = self
            .listening
            .lost_peer
            .take()
            .is_some_and(|lost| lost.play.is_some() && lost.is(&out))
            && !self.listening.sound.taken();
        let active = matches!(
            self.model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        );
        let to_jack =
            matches!(out, AudioOutput::Wired) && !matches!(self.model.output, AudioOutput::Wired);
        let moved = self.model.output != out;
        if !active && moved {
            self.listening.active_transport_generation = None;
        }
        self.model.output = out;
        if to_jack {
            self.cap_wired_volume();
        }
        let eq_moved = self.follow_output_eq();
        self.dirty.mark_both();
        if active || waited {
            self.load()?
        } else if moved || eq_moved {
            // Paused: the next Play opens the new output, with its equalizer.
            self.release_hold();
        }
        self.listening.sound.switched();
        self.log.emit(
            Level::Info,
            "audio",
            "output_switch",
            "Output preference changed",
            Some(self.log.correlation()),
            json!({"output":self.model.output}),
        );
        self.checkpoint();
        self.dirty.mark_render();
        Ok(())
    }
}

impl Listening {
    pub(crate) fn hold_limit(&self, model: &AppModel) -> Duration {
        if matches!(model.output, AudioOutput::Bluetooth(_)) {
            BLUETOOTH_HOLD_LIMIT
        } else {
            HOLD_LIMIT
        }
    }

    /// `wait`: until the sink is closed. An open sink holds the platform's
    /// activity lease, which refuses sleep before Reborn is asked to prepare
    /// (Beta 6: Power while paused said "finishing another task").
    pub(crate) fn release_hold_with(&mut self, model: &mut AppModel, log: &Observer, wait: bool) {
        self.held_since = None;
        if !self.playback.is_held() {
            return;
        }
        log.emit(
            Level::Info,
            "playback",
            "pause_released",
            "Paused playback released its sink",
            None,
            json!({"position_ms":model.position_ms,"for_sleep":wait}),
        );
        model.invalidate();
        if wait {
            if let Err(error) = self.playback.stop_and_wait(model.generation) {
                log.emit(
                    Level::Warn,
                    "playback",
                    "pause_release_slow",
                    "Paused sink did not close in time",
                    None,
                    json!({"error":error}),
                );
            }
        } else {
            self.playback.stop(model.generation);
        }
        self.active_transport_generation = None;
    }

    /// The wired sink a click opens: planned once (a probe of the headphone output, as a start
    /// makes), on the speaker or not.
    fn click_spec(&mut self, log: &Observer, speaker: bool) -> Option<reborn_audio::SinkSpec> {
        if self.click_spec.is_none() {
            let id = log.correlation();
            match reborn_audio::AlsaSink::plan(&AudioOutput::Wired, log.clone(), id) {
                Ok((spec, _)) => self.click_spec = Some(spec),
                Err(e) => {
                    log.emit(
                        Level::Warn,
                        "audio",
                        "click_plan_failed",
                        &e,
                        Some(id),
                        json!({}),
                    );
                    return None;
                }
            }
        }
        self.click_spec
            .clone()
            .map(|spec| reborn_audio::SinkSpec { speaker, ..spec })
    }

    /// The jack output plays on the internal speaker: wired, Speaker on and
    /// the kernel has seen the jack empty (unknown counts as headphones; the
    /// kernel also refuses the speaker while it reads a plug).
    pub(crate) fn speaker_route(&self, model: &AppModel) -> bool {
        matches!(model.output, AudioOutput::Wired)
            && model.settings.speaker
            && self.headphones == Some(false)
    }
}
