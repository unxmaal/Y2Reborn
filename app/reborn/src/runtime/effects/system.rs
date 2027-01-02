//! The screen, the library scan, the cache and a settings reset.
use crate::*;
use reborn_core::platform::SleepProblem;

impl Runtime {
    /// `Effect::ScanLibrary`.
    pub(crate) fn on_scan_library(&mut self) -> Result<(), String> {
        if self.model.library.scanning {
            return Ok(());
        }
        self.model.apply(Event::LibraryScanStarted);
        // Asked for: every folder is read again (a tag edit made on a
        // computer may leave the folder and the free space unchanged).
        if let Err(error) = self.scanner.scan_all(self.model.sources.clone()) {
            self.model.apply(Event::LibraryScanFailed(error.clone()));
            return Err(error);
        }
        self.scan_asked = true;
        self.ui.flash("Scanning for music");
        Ok(())
    }

    /// `Effect::RebuildLibrary`.
    pub(crate) fn on_rebuild_library(&mut self) -> Result<(), String> {
        self.model.apply(Event::LibraryScanStarted);
        if let Err(error) = self.scanner.rebuild(self.model.sources.clone()) {
            self.model.apply(Event::LibraryScanFailed(error.clone()));
            return Err(error);
        }
        self.scan_asked = true;
        self.ui.flash("Rebuilding library");
        Ok(())
    }

    /// Nobody pressed anything for the time of the display, and nothing holds its light.
    pub(crate) fn screen_time_is_over(&self) -> bool {
        use reborn_core::PlatformTask::{UpdateApply, UpdateRollback};
        let updates = matches!(self.model.platform.busy, Some(UpdateApply | UpdateRollback));
        let time = self.model.effective_screen_timeout() as u64;
        !self.model.screen_off
            && !updates
            && !self.near_holds_light()
            && time != 0
            && self.last_activity.elapsed().as_secs() >= time
    }

    /// `Effect::ScreenSleep`.
    pub(crate) fn on_screen_sleep(&mut self) -> Result<(), String> {
        self.interaction_hints.clear();
        if self.model.screen_off {
            return Ok(());
        }
        let mut dac_hold = None;
        if !self.headless {
            power::blank(true)?;
            if let Some(graphics) = self.graphics.as_mut() {
                if let Err(error) = graphics.sleep(true) {
                    let _ = power::blank(false);
                    return Err(error);
                }
            }
            dac_hold = hold_dac(&self.log, false);
        }
        self.model.apply(Event::ScreenSleep);
        self.dark_since = Some(Instant::now());
        self.near_in_the_dark();
        self.wifi_idle_failed = false;
        self.log.emit(
            Level::Info,
            "power",
            "screen_blank",
            "Display put to sleep",
            None,
            json!({"playback":self.model.playback,"dac_hold":dac_hold}),
        );
        Ok(())
    }

    /// `Effect::ScreenWake`.
    pub(crate) fn on_screen_wake(&mut self) -> Result<(), String> {
        if !self.model.screen_off && (self.headless || self.graphics.is_some()) {
            return Ok(());
        }
        let started = Instant::now();
        let mut dac_hold = None;
        if !self.headless {
            self.graphics_recovery.wake();
            if self.graphics.is_none() {
                self.recreate_graphics()?;
            }
            self.begin_picture_for_light();
            if let Some(graphics) = self.graphics.as_mut() {
                graphics.sleep(false)?;
            }
            self.finish_picture_for_light();
            self.present_before_light();
            if let Err(error) = power::blank(false) {
                if let Some(graphics) = self.graphics.as_mut() {
                    let _ = graphics.sleep(true);
                }
                return Err(error);
            }
            dac_hold = hold_dac(&self.log, true);
        }
        self.model.apply(Event::ScreenWake);
        self.sleep_refusals = 0;
        let blocked = match self.model.platform.snapshot.sleep.problem {
            Some(SleepProblem::RecoveryRequired) => Some("Sleep is off for now"),
            Some(SleepProblem::RetriesExhausted) => Some("Sleep is off until the next update"),
            _ => None,
        };
        if let Some(text) = blocked {
            if !std::mem::replace(&mut self.sleep_block_told, true) {
                self.ui.flash(text);
            }
        }
        self.woke_at = Some(Instant::now());
        // Sleep turned Bluetooth off; the headphones return after the wake.
        if let Some(lost) = self.listening.lost_peer.as_mut() {
            lost.since = Instant::now();
        }
        // Awake again: a sleep still waiting for its turn is dropped.
        if self.queued_platform == Some(reborn_core::PlatformTask::SleepRequest) {
            self.queued_platform = None;
        }
        self.last_activity = Instant::now();
        self.dark_since = None;
        self.wifi_glance |= self.wifi_idle_off;
        self.power_sleep_at = None;
        self.wifi_idle_restore();
        // The platform may have switched the radio during a sleep.
        let _ = self.send_wifi(wifi::Command::Refresh);
        self.bluetooth_idle_restore();
        self.log.emit(
            Level::Info,
            "power",
            "screen_wake",
            "Display woke",
            None,
            json!({"playback":self.model.playback,"dac_hold":dac_hold,
                "took_ms":started.elapsed().as_millis() as u64}),
        );
        Ok(())
    }

    /// Put the picture of now on the panel while its light is still off: the wake brings back the
    /// last one from before the sleep, another song's maybe (Y2Reborn #377). It stands complete, no
    /// cover fading in, and is presented twice: the first flip only starts its way down the panel,
    /// the second waits until all of it is there. A frame that fails is the main loop's to try again.
    fn present_before_light(&mut self) {
        let Some(graphics) = self.graphics.as_mut() else {
            return;
        };
        let was = std::mem::replace(&mut self.model.screen_off, false);
        let tracks = std::mem::take(&mut self.model.library.tracks);
        self.ui.normalize(&mut self.model, &tracks);
        self.ui.set_resident_thumbs(graphics.resident_thumbs());
        let motion = std::mem::replace(&mut self.ui.ui_motion, false);
        let picture = self.ui.draw(&self.model, &tracks, self.art);
        self.ui.ui_motion = motion;
        let shown = graphics
            .render(&picture)
            .and_then(|()| graphics.render(&picture));
        self.model.library.tracks = tracks;
        self.model.screen_off = was;
        if shown.is_ok() {
            self.graphics_recovery.presented();
        }
        self.dirty.mark_render();
    }

    /// `Effect::ResetSettings`.
    pub(crate) fn on_reset_settings(&mut self) -> Result<(), String> {
        // The Last.fm sign-in is a setting too: forget it and its plays.
        self.lastfm_forget();
        // Volume and the music location are part of the session, not
        // preferences a reset should surprise the listener with.
        let defaults = reborn_core::Settings {
            volume: self.model.settings.volume,
            wired_volume: self.model.settings.wired_volume,
            bluetooth_absolute_volume: self.model.settings.bluetooth_absolute_volume,
            loud_ok: self.model.settings.loud_ok,
            loud_seconds: self.model.settings.loud_seconds,
            music_directory: self.model.settings.music_directory.clone(),
            ..Default::default()
        };
        let reload = self.model.settings.gapless_enabled != defaults.gapless_enabled
            || self.model.settings.eq_enabled
            || self.model.settings.eq_profile_on
            || self.model.settings.hp_level != defaults.hp_level
            || self.model.settings.replay_gain != defaults.replay_gain
            || self.model.settings.crossfade_ms != defaults.crossfade_ms
            || self.model.settings.repeat != defaults.repeat;
        let saver = self.model.battery_saver_active();
        self.model.settings = defaults;
        self.forget_copies("state/session.json");
        // Every output's equalizer is reset with the rest; the one in use takes the default.
        self.follow_output_eq();
        self.follow_battery_saver(saver);
        self.configure_wired();
        if self.ui.skin.is_some() || self.ui.light {
            let _ = self.apply_theme("", false);
        }
        if !self.headless && self.model.platform.brightness_available {
            let _ = power::set_brightness(self.model.effective_brightness());
        }
        if reload {
            self.reload_dsp()?;
        } else {
            self.checkpoint();
        }
        self.ui.flash("Settings reset");
        Ok(())
    }

    /// `Effect::ClearCache`.
    pub(crate) fn on_clear_cache(&mut self) -> Result<(), String> {
        let removed = clear_cache(&self.root.join("cache"));
        // Not there before the first lyrics came from online.
        let _ = clear_cache(&self.root.join(lyrics::FOLDER));
        if let Some(logos) = &mut self.radio_logos {
            logos.forget_failures();
        }
        // Only a station's logo is read again from the cache; a song's cover stays.
        if self.art_owner.is_none() {
            self.drop_art();
        }
        self.radio_art_pending = None;
        self.dirty.mark_render();
        self.ui.flash(if removed.is_ok() {
            "Cache cleared"
        } else {
            "Couldn't clear everything. Try again."
        });
        Ok(())
    }
}
