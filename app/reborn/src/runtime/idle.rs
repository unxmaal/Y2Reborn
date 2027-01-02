//! Idle work: Wi-Fi idle, automatic sleep, the dark timers, the battery and the status record.
use crate::*;
use reborn_core::platform::PowerHistory;
use reborn_platform::party::Need;
use reborn_platform::power::AwakeReason;

impl Runtime {
    /// Block Wi-Fi at runtime once the player has been dark and idle on battery
    /// long enough. The saved preference is untouched; wake restores the radio.
    pub(crate) fn wifi_idle_tick(&mut self) {
        let now = Instant::now();
        self.wifi_glance &=
            !self.looked_long() && !self.wifi_wanted(now) && !self.on_a_network_page();
        match self.wifi_idle_switch(now) {
            Some(true) => self.wifi_idle_restore(),
            // Somebody may be looking at the player from afar: the wait is the usual one.
            Some(false) if self.wifi_glance && (self.reached_from_afar)() => {
                self.wifi_glance = false;
            }
            Some(false) => self.wifi_idle_power_down(),
            None => {}
        }
    }

    /// What the idle tick switches the radio to; none leaves it as it is.
    pub(crate) fn wifi_idle_switch(&self, now: Instant) -> Option<bool> {
        let since = self.dark_since?;
        // A station started while dark (a headphone button, the queue) needs the radio back.
        let wanted = self.wifi_wanted(now);
        if wanted && self.wifi_idle_off {
            return Some(true);
        }
        if self.headless || self.wifi_idle_off || self.wifi_idle_failed {
            return None;
        }
        // Music to Bluetooth headphones keeps Wi-Fi: powering it up again at the screen wake
        // stalls their stream on the shared radio chip (Y2Reborn #265).
        let headphones = self.audible() && matches!(self.model.output, AudioOutput::Bluetooth(_));
        let busy = self.model.platform.busy.is_some() || self.ui.wifi.scan.active();
        let on_battery =
            self.model.platform.battery.charging == reborn_core::platform::ChargingState::OnBattery;
        reborn_core::platform::wifi_idle_power_down(
            since.elapsed().as_secs(),
            self.wifi_glance,
            self.wifi_state.enabled,
            wanted || headphones,
            on_battery,
            busy,
        )
        .then_some(false)
    }

    fn on_a_network_page(&self) -> bool {
        use Screen as S;
        let sync = self.model.screen == S::SettingsLibrary
            && self.model.navigation.filter == reborn_ui::SYNC;
        let its_own = sync
            || self.ui.on_store_page(&self.model)
            || self.ui.on_app_store_page(&self.model)
            || matches!(
                self.model.screen,
                S::Wifi
                    | S::Update
                    | S::PcTransfer
                    | S::LastFm
                    | S::Radio
                    | S::RadioStations
                    | S::RadioCategories
                    | S::RadioInfo
                    | S::Audiobooks
            );
        self.dark_since.is_none() && its_own
    }

    /// The screen has been lit for longer than a glance takes.
    fn looked_long(&self) -> bool {
        let long = Duration::from_secs(reborn_core::platform::GLANCE_SECS);
        self.dark_since.is_none() && self.woke_at.is_none_or(|at| at.elapsed() >= long)
    }

    fn wifi_idle_power_down(&mut self) {
        let dark = self.dark_since.map(|since| since.elapsed().as_secs());
        let playing = self.audible();
        match wifi::radio(false, false) {
            Ok(()) => {
                self.wifi_idle_off = true;
                self.note_idle();
                self.log.emit(
                    Level::Info,
                    "wifi",
                    "idle_power_down",
                    "Wi-Fi blocked while the player is dark and nothing needs it",
                    None,
                    json!({"dark_seconds":dark,"playing":playing}),
                );
            }
            Err(error) => {
                // Do not retry every tick; the next screen-off tries again.
                self.wifi_idle_failed = true;
                self.log.emit(
                    Level::Warn,
                    "wifi",
                    "idle_power_down_failed",
                    "Wi-Fi idle power-down failed",
                    None,
                    json!({"error":error}),
                );
            }
        }
    }

    /// Power an unused Bluetooth radio down while the player is dark on battery and plays to the
    /// jack or the speaker (power plan 2026-12, 3c); the saved switch is untouched and a screen
    /// wake powers it up again.
    pub(crate) fn bluetooth_idle_tick(&mut self) {
        let Some(since) = self.dark_since else {
            return;
        };
        if self.headless || self.bt_idle_off {
            return;
        }
        let state = &self.bt_state;
        let in_use = matches!(self.model.output, AudioOutput::Bluetooth(_))
            || self.listening.lost_peer.is_some()
            || state.devices.iter().any(|d| d.connected);
        let busy = self.model.platform.busy.is_some()
            || state.pending.is_some()
            || state.discovering
            || state.waiting.is_some();
        let on_battery =
            self.model.platform.battery.charging == reborn_core::platform::ChargingState::OnBattery;
        if !reborn_core::platform::bluetooth_idle_power_down(
            since.elapsed().as_secs(),
            state.powered,
            in_use,
            on_battery,
            busy,
        ) {
            return;
        }
        let sent = self.bluetooth.as_ref().map(|b| {
            b.commands
                .try_send(bluetooth::Command::IdlePower(false))
                .is_ok()
        });
        if sent == Some(true) {
            self.bt_idle_off = true;
            self.note_idle();
            self.log.emit(
                Level::Info,
                "bluetooth",
                "idle_power_down",
                "Bluetooth powered down while dark and unused",
                None,
                json!({"dark_seconds":since.elapsed().as_secs()}),
            );
        }
    }

    pub(crate) fn bluetooth_idle_restore(&mut self) {
        if !self.bt_idle_off {
            return;
        }
        self.bt_idle_off = false;
        self.note_idle();
        let sent = self.bluetooth.as_ref().map(|b| {
            b.commands
                .try_send(bluetooth::Command::IdlePower(true))
                .is_ok()
        });
        if sent == Some(true) {
            // The first frame after the wake is drawn before the daemon answers.
            self.bt_restoring = Some(Instant::now());
            self.bt_state.wanted = true;
            self.ui.bluetooth.powered = true;
        } else {
            self.log.emit(
                Level::Warn,
                "bluetooth",
                "idle_restore_failed",
                "Bluetooth restore after idle failed",
                None,
                json!({}),
            );
        }
    }

    /// The owner used the switch: an idle restore no longer speaks for them.
    pub(crate) fn bluetooth_owner_switch(&mut self, on: bool) {
        self.bluetooth_off_by_user = !on;
        self.bt_idle_off = false;
        self.note_idle();
        self.bt_restoring = None;
    }

    pub(crate) fn automatic_sleep_tick(&mut self) {
        // A crashed helper must not leave a stale preparation flag swallowing
        // input forever. Time asleep does not advance Instant. The actual flock
        // (not a PID file) distinguishes a live owner from an abandoned request.
        if self.sleep_prepared
            && self
                .sleep_prepared_since
                .is_some_and(|since| since.elapsed().as_secs() >= 15)
            && matches!(power::sleep_owner_present(), Ok(false))
        {
            let result = self.restore_sleep(false);
            self.model.platform.snapshot.sleep.phase =
                reborn_core::platform::SleepPhase::RestoreFailed;
            self.model.platform.snapshot.sleep.problem =
                Some(reborn_core::platform::SleepProblem::RestorationFailed);
            self.log.emit(
                Level::Error,
                "power",
                "sleep_owner_lost",
                "Sleep owner stopped before restoration",
                None,
                json!({"application_restore":result}),
            );
        }
        self.progress_tick(Instant::now());
        if self.headless {
            return;
        }
        if self.sleep_prepared {
            return self.publish_awake(AwakeReason::Requested);
        }
        // Headphones connected: a pause stays awake a while, so their own
        // play button can continue (asleep, the radio is off). The hold
        // counts from the pause itself and ends with the pause: kept across
        // a resume, a stale hold from an earlier pause (or the Paused state
        // a boot restores) was already over when the next pause came, and
        // the player slept 60 s after it with the headphones connected
        // (Y2Linux #90, F68).
        let connected = matches!(&self.model.output, AudioOutput::Bluetooth(address)
        if self.bt_state.devices.iter().any(|d| {
            d.connected && d.address.eq_ignore_ascii_case(address)
        }));
        let headset = self.model.playback == PlaybackState::Paused && connected;
        self.listening.headset_paused = reborn_core::platform::headset_hold_since(
            headset,
            self.listening.headset_paused,
            self.listening.paused_at,
            Instant::now(),
        );
        // A guest's silence counts as a pause does.
        let guest = self.listening.sound.last_sounded().filter(|_| connected);
        self.listening.headset_paused = self.listening.headset_paused.max(guest);
        let now = Instant::now();
        let need = self.awake_need(now);
        let used = need.is_some()
            || self.model.platform.battery.cable
            || self.last_activity.elapsed().as_secs() < 60;
        let unused_seconds = self.unused.seconds(used, now);
        if let Some(need) = need {
            use AwakeReason::{Busy, Playing, ScreenOn};
            if matches!(need.why, ScreenOn | Playing | Busy) {
                self.sleep_attempt = Some(now);
            }
            return self.publish_awake(need.why);
        }
        self.sleep_refused_for_charger = false;
        self.power_off_without_sleep(unused_seconds);
        let due = reborn_core::platform::automatic_sleep_due(
            self.model.screen_off,
            self.dark_since.map(|since| since.elapsed().as_secs()),
            self.last_activity.elapsed().as_secs(),
            self.sleep_attempt.map(|since| since.elapsed().as_secs()),
            false,
            false,
        );
        let retry_over = self.sleep_attempt.is_none_or(|at| {
            at.elapsed().as_secs()
                >= reborn_core::platform::sleep_retry_seconds(self.sleep_refusals)
        });
        if due && retry_over {
            // Platform owns fresh USB/battery/workload checks and the operation
            // locks. Preparation drains the DB and closes PCM before entry.
            let _ = self.effect(Effect::Platform(reborn_core::PlatformTask::SleepRequest));
            self.publish_awake(AwakeReason::Requested);
        } else if due {
            self.publish_awake(AwakeReason::RetryWait);
        } else {
            self.publish_awake(AwakeReason::RecentActivity);
        }
    }

    /// Every reason to stay awake, the player's own and the parties'.
    fn needs(&self, now: Instant) -> impl Iterator<Item = Need> + '_ {
        let hold = Duration::from_secs(reborn_core::platform::HEADSET_PAUSE_AWAKE_SECS);
        let charger = reborn_core::platform::charger_holds_sleep(
            self.sleep_refused_for_charger,
            self.model.platform.battery.cable,
        );
        let music = self.music_active();
        let guest = self.listening.sound.sounding(now);
        [
            (!self.model.screen_off).then(|| Need::open(AwakeReason::ScreenOn)),
            music.then(|| Need {
                keep_wifi: self.model.current().is_some_and(Track::is_radio),
                ..Need::open(AwakeReason::Playing)
            }),
            guest.then(|| Need::open(AwakeReason::Playing)),
            (self.model.platform.busy.is_some() || self.working())
                .then(|| Need::open(AwakeReason::Busy)),
            (self.skin_store.busy() || self.app_store.busy() || self.importing_plays()).then(
                || Need {
                    keep_wifi: true,
                    ..Need::open(AwakeReason::Busy)
                },
            ),
            self.listening.headset_paused.map(|since| Need {
                until: Some(since + hold),
                ..Need::open(AwakeReason::HeadsetPause)
            }),
            charger.then(|| Need::open(AwakeReason::ChargerHold)),
            self.timer_need(),
            self.alarm_need(),
        ]
        .into_iter()
        .flatten()
        .filter(move |need| need.holds(now))
        .chain(self.parties.needs(now))
    }

    /// Old plays come from Last.fm, asked for under Listening History; it takes minutes.
    fn importing_plays(&self) -> bool {
        matches!(
            self.model.for_you.importing,
            reborn_core::recommend::Importing::Running(_)
        )
    }

    /// The need that is told: `AwakeReason` lists them in order.
    pub(crate) fn awake_need(&self, now: Instant) -> Option<Need> {
        self.needs(now).min_by_key(|need| need.why as u8)
    }

    /// What would still hold the player awake with the screen off.
    fn need_in_the_dark(&self, now: Instant) -> Option<AwakeReason> {
        if self.model.platform.battery.cable {
            return Some(AwakeReason::ChargerHold);
        }
        let needs = self.needs(now).map(|need| need.why);
        needs
            .filter(|why| *why != AwakeReason::ScreenOn)
            .min_by_key(|why| *why as u8)
    }

    /// Battery > Sleep: read once per visit, on a frame that is drawn anyway.
    pub(crate) fn fill_sleep_page(&mut self, read: impl FnOnce() -> PowerHistory) {
        let open = self.model.screen == Screen::Battery
            && self.model.navigation.filter == reborn_ui::SLEEP;
        if !open || self.model.screen_off {
            self.ui.power_history = None;
            return;
        }
        self.ui.power_history.get_or_insert_with(read);
        let why = self.need_in_the_dark(Instant::now());
        // The system's record knows no timer: there it is a task.
        let timer = why == Some(AwakeReason::Busy) && self.timer_need().is_some();
        self.ui.kept_awake_by = if timer {
            Some("timer")
        } else {
            why.map(|why| why.as_str())
        };
    }

    pub(crate) fn wifi_wanted(&self, now: Instant) -> bool {
        self.needs(now).any(|need| need.keep_wifi)
    }

    pub(crate) fn music_active(&self) -> bool {
        self.listening.music_active(&self.model)
    }

    /// Sound is heard: the music's or a party's.
    pub(crate) fn audible(&self) -> bool {
        let now = Instant::now();
        self.music_active() || self.listening.sound.sounding(now) || self.parties.audible(now)
    }

    /// A start, an output change, a scan or a search is in flight.
    fn working(&self) -> bool {
        self.listening.playback.has_pending_start()
            || self.listening.sound.next().is_some()
            || self.ringing()
            || self.listening.alarm.asking()
            || self.listening.pending_reconfiguration.is_some()
            || self.model.library.scanning
            || self.query.is_some()
            || !self.deleting.is_empty()
    }

    /// Why a sleep must not begin now, asked before anything is stopped.
    pub(crate) fn sleep_objection(&self) -> Option<&'static str> {
        if self.playback_wanted() {
            return Some("playback_active");
        }
        if self.alarm_need().is_some() {
            return Some("sleep_preparation_busy");
        }
        // Any other need only puts off the automatic sleep.
        (self.working() || self.party_needs(AwakeReason::Busy)).then_some("sleep_preparation_busy")
    }

    /// Sound is heard or about to be: the music's or a party's.
    pub(crate) fn playback_wanted(&self) -> bool {
        self.music_active()
            || self.listening.sound.sounding(Instant::now())
            || self.party_needs(AwakeReason::Playing)
    }

    fn party_needs(&self, why: AwakeReason) -> bool {
        self.parties
            .needs(Instant::now())
            .any(|need| need.why == why)
    }

    /// Sleep is off for good and nobody used the player for hours: save and power off (once a run).
    pub(crate) fn power_off_without_sleep(&mut self, unused_seconds: u64) {
        let platform = &self.model.platform;
        if self.sleepless_off_asked
            || self.alarm_keeps_on()
            || !reborn_core::platform::no_sleep_power_off_due(
                &platform.snapshot.sleep,
                unused_seconds,
                &platform.battery,
            )
        {
            return;
        }
        self.sleepless_off_asked = true;
        self.checkpoint();
        let result = self.effect(Effect::PowerOff);
        self.log.emit(
            Level::Warn,
            "power",
            "sleepless_power_off",
            "Powering off: sleep is off and the player was not used for hours",
            None,
            json!({"result":result}),
        );
    }

    /// Tell the platform's energy accounting why the player is awake and where it plays
    /// (`/run/y2/awake.json`, power plan 2026-12, phase 1a); written only on a change.
    fn publish_awake(&mut self, reason: AwakeReason) {
        let output = match &self.model.output {
            AudioOutput::Bluetooth(_) => "bluetooth",
            AudioOutput::Wired if self.speaker_route() => "speaker",
            AudioOutput::Wired => "wired",
        };
        if self.awake_published == Some((reason, output)) {
            return;
        }
        self.awake_published = Some((reason, output));
        if let Err(error) = power::publish_awake(reason, output) {
            // Accounting only: the next change tries again.
            self.awake_published = None;
            self.log.emit(
                Level::Debug,
                "power",
                "awake_record_failed",
                "Awake reason not written",
                None,
                json!({"error":error.to_string()}),
            );
        }
    }

    /// The radios switched off for idle, for a Reborn that starts again before the wake.
    pub(crate) fn note_idle(&self) {
        let Some(path) = &self.idle_note else {
            return;
        };
        let off = [
            (self.wifi_idle_off, "wifi\n"),
            (self.bt_idle_off, "bluetooth\n"),
        ];
        let text: String = off.iter().filter(|o| o.0).map(|o| o.1).collect();
        // Without the note a restart leaves them off, as before.
        let _ = match text.is_empty() {
            true => fs::remove_file(path),
            false => fs::write(path, text),
        };
    }

    pub(crate) fn recall_idle(&mut self) {
        let note = self
            .idle_note
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok());
        let off = |radio| note.as_ref().is_some_and(|n| n.lines().any(|l| l == radio));
        (self.wifi_idle_off, self.bt_idle_off) = (off("wifi"), off("bluetooth"));
    }

    /// Reborn was started again while radios were off for idle: nobody else brings them back.
    pub(crate) fn idle_restore_after_restart(&mut self) {
        self.recall_idle();
        self.wifi_idle_restore();
        self.bluetooth_idle_restore();
    }

    /// Apps go dark after the same time as Reborn; written only on a change. While the platform's
    /// apps are not offered nobody reads it, and a player without root may not write there.
    pub(crate) fn screen_timeout_tick(&mut self) {
        if self.model.platform.snapshot.apps.is_none() {
            return;
        }
        let seconds = self.model.effective_screen_timeout();
        if self.timeout_published == Some(seconds) {
            return;
        }
        self.timeout_published = Some(seconds);
        if let Err(error) = power::publish_screen_timeout(seconds) {
            self.log.emit(
                Level::Warn,
                "power",
                "screen_timeout_not_shared",
                "Apps don't know the screen timeout",
                None,
                json!({"error":error.to_string()}),
            );
        }
    }

    pub(crate) fn wifi_idle_restore(&mut self) {
        if !self.wifi_idle_off {
            return;
        }
        self.wifi_idle_off = false;
        self.note_idle();
        if let Err(error) = wifi::radio(true, false) {
            self.log.emit(
                Level::Warn,
                "wifi",
                "idle_restore_failed",
                "Wi-Fi restore after idle failed",
                None,
                json!({"error":error}),
            );
        }
    }

    /// The screen is dark and nothing goes on: no sound, no platform task,
    /// no start, scan, reconfiguration, seek or wait for headphones in
    /// flight. The main loop and the watchdog then wait longer (`dark`).
    pub(crate) fn dark_and_quiet(&self) -> bool {
        self.dark_at_rest() && !self.audible()
    }

    /// The same, but a song may play on: the battery, the media and the reports are looked at as
    /// seldom, only the loop itself still follows the song.
    pub(crate) fn dark_at_rest(&self) -> bool {
        !self.headless
            && self.model.screen_off
            && !self.sleep_prepared
            && self.power_sleep_at.is_none()
            && !self.working()
            && self.model.platform.busy.is_none()
            && self.queued_platform.is_none()
            && self.listening.lost_peer.is_none()
            && self.listening.jack_pending.is_none()
            && self.listening.seek_until.is_none()
            && self.boot_fade == 0
    }

    /// The moments a dark, quiet loop owes a pass: the automatic sleep,
    /// Wi-Fi's idle power-down, the end of a held pause and the sleep timer.
    pub(crate) fn dark_timers(&self) -> impl Iterator<Item = Instant> {
        let now = Instant::now();
        let clock = self.timer_due(now);
        let sleep = self.dark_since.filter(|_| self.timer_need().is_none());
        let sleep = sleep.filter(|_| self.alarm_need().is_none());
        let sleep = sleep.filter(|_| !crate::memos::recording());
        let sleep = sleep.and_then(|dark| {
            let at = dark::automatic_sleep_at(
                dark,
                self.last_activity,
                self.sleep_attempt,
                self.sleep_refusals,
                self.listening.headset_paused,
            );
            self.parties.put_off(at, now, |_| true)
        });
        let wifi = self
            .dark_since
            .filter(|_| {
                !self.wifi_idle_off
                    && !self.wifi_idle_failed
                    && self.wifi_state.enabled
                    && self.model.platform.battery.charging
                        == reborn_core::platform::ChargingState::OnBattery
            })
            .map(|dark| {
                dark + Duration::from_secs(reborn_core::platform::wifi_idle_after(self.wifi_glance))
            })
            .and_then(|at| self.parties.put_off(at, now, |need| need.keep_wifi));
        let hold = self
            .listening
            .held_since
            .map(|since| since + self.hold_limit());
        let timer = self.model.sleep_timer.and_then(|timer| timer.until);
        let alarm = self.alarm_at(now);
        [sleep, wifi, hold, timer, clock, alarm]
            .into_iter()
            .flatten()
    }

    /// Present the battery and announce a worsening low-battery level once.
    pub(crate) fn present_battery(&mut self, battery: reborn_core::platform::BatteryState) {
        let before = self.model.platform.battery;
        if before == battery {
            return;
        }
        match battery.level {
            LowBattery::Low if before.level == LowBattery::Normal => {
                self.ui.flash(match battery.cable {
                    true => "Low battery",
                    false => "Low battery. Connect a charger soon.",
                })
            }
            LowBattery::Critical if before.level != LowBattery::Critical => {
                self.ui.flash(match battery.cable {
                    true => "Battery critically low",
                    false => "Battery critically low. Connect a charger now.",
                })
            }
            _ => {}
        }
        let saver = self.model.battery_saver_active();
        self.model.platform.battery = battery;
        self.dirty.mark_render();
        self.follow_battery_saver(saver);
    }

    pub(crate) fn status(&self) -> Value {
        self.status_with(json!(reborn_media::runtime_components_if_loaded()))
    }
    /// For what is made every 2 s: without FFmpeg's list of decoders, two thirds of the text.
    pub(crate) fn routine_status(&self) -> Value {
        self.status_with(json!("in the full status"))
    }
    /// Strangers' devices, found by a search, only as a count.
    fn bluetooth_status(&self) -> Value {
        #[derive(serde::Serialize)]
        struct Told {
            #[serde(flatten)]
            state: bluetooth::Status,
            strangers: usize,
        }
        let mut state = self.bt_state.clone();
        state.devices.retain(bluetooth::Device::own);
        let strangers = self.bt_state.devices.len() - state.devices.len();
        json!(Told { state, strangers })
    }
    fn status_with(&self, decoders: Value) -> Value {
        let (healthy, reasons) = update_health(
            self.headless,
            self.graphics.is_some(),
            self.log.uptime(),
            &self.log.health(),
        );
        json!({"healthy":healthy,"health_reasons":reasons,"version":reborn_core::BUILD_LABEL,"build_id":option_env!("REBORN_BUILD_ID").unwrap_or("development"),"session":self.log.session(),"uptime_seconds":self.log.uptime(),"current_screen":self.model.screen,"screen_off":self.model.screen_off,"playback":{"state":self.model.playback,"track_id":self.model.current().map(|t|t.id),"position_ms":self.model.position_ms,"duration_ms":self.model.current().map(|t|t.duration_ms),"queue_length":self.model.queue.len(),"queue_position":self.model.queue_position,"generation":self.model.generation},"output":self.model.output,"audio":self.listening.playback.audio_state(),"library":{"tracks_loaded":self.model.library.tracks.len(),"schema":reborn_library::SCHEMA_VERSION,"scanning":self.model.library.scanning,"last_scan":self.model.library.last_scan,"error":self.model.library.error},"wifi":self.wifi_state,"bluetooth":self.bluetooth_status(),"storage":self.model.sources,"power":self.power,"graphics":{"available":self.graphics.is_some(),"renderer":self.graphics.as_ref().map(|g|&g.info),"headless":self.headless},"decoder":{"ffmpeg":reborn_media::version(),"runtime":decoders},"buffers":{"frames":self.log.metric("audio_buffer_frames"),"milliseconds":self.log.metric("audio_buffer_ms")}})
    }
    pub(crate) fn snapshot(&self) -> Value {
        self.snapshot_with(self.status())
    }
    /// The snapshot around a `status()` the caller made (and uses again).
    pub(crate) fn snapshot_with(&self, status: Value) -> Value {
        json!({"status":status,"health":self.log.health(),"metrics":self.log.metrics(),"recent_errors":self.log.events(20,None,Some(Level::Warn),None),"resource_usage":fs::read_to_string("/proc/self/status").unwrap_or_default(),"kernel_events":self.kernel_events.lock().map(|v|v.clone()).unwrap_or_default()})
    }
    pub(crate) fn play_control(&mut self, a: PlaybackAction) -> Result<(), String> {
        self.silence_timer();
        self.with_model_action(|runtime| runtime.play_control_inner(a))
    }
    pub(crate) fn play_control_inner(&mut self, a: PlaybackAction) -> Result<(), String> {
        self.dirty.mark_render();
        match a {
            PlaybackAction::Play(id) => {
                let index = self
                    .model
                    .library
                    .tracks
                    .iter()
                    .position(|t| t.id == id)
                    .ok_or("track id not in library")?;
                self.effect(Effect::Play(index))
            }
            PlaybackAction::Pause => {
                self.pause();
                Ok(())
            }
            PlaybackAction::Resume => self.resume(),
            PlaybackAction::Stop => {
                // A start still opening its sink: without this it stays
                // pending for good and every action answers "Audio output
                // is still starting".
                self.abandon_pending_reconfiguration();
                self.model.invalidate();
                self.listening.playback.stop(self.model.generation);
                self.model.playback = PlaybackState::Stopped;
                self.model.position_ms = 0;
                self.dirty.mark_both();
                self.checkpoint();
                Ok(())
            }
            PlaybackAction::Next => self.effect(Effect::NextTrack),
            PlaybackAction::Previous => self.effect(Effect::PreviousTrack),
            PlaybackAction::Seek(ms) => {
                self.model.position_ms = ms.min(
                    self.model
                        .current()
                        .map(|t| t.duration_ms.saturating_sub(1))
                        .unwrap_or(0),
                );
                self.dirty.mark_both();
                if self.model.playback == PlaybackState::Playing {
                    self.load()
                } else {
                    self.release_hold();
                    Ok(())
                }
            }
            PlaybackAction::Wired => self.choose_output(AudioOutput::Wired),
            PlaybackAction::Bluetooth(s) => self.choose_output(AudioOutput::Bluetooth(s)),
            PlaybackAction::Volume(v) => {
                // No one to ask here: never above the agreed wired level.
                let limit = if self.wired_sink() {
                    self.model.settings.wired_volume_limit()
                } else {
                    100
                };
                self.model.settings.volume = v.min(limit.max(self.model.settings.volume)).min(100);
                self.dirty.mark_both();
                self.listening.playback.set_volume(self.sink_volume());
                self.send_bt_volume();
                Ok(())
            }
        }
    }
}

impl Listening {
    /// Reborn's own music plays or is about to.
    pub(crate) fn music_active(&self, model: &AppModel) -> bool {
        matches!(
            model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        )
    }
}
