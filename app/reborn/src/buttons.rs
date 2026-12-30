//! Customize > Buttons in the runtime: a newly saved layout that was not kept within its trial
//! goes back to the one before (`Ui::buttons_trial_expired`), also when its sheet was left with
//! Back or the new buttons could not reach Keep.
use crate::Runtime;
use reborn_core::{Effect, NormalizedInput, PlatformTask};
use reborn_platform::input::POWER_TAPS;
use std::time::Instant;

impl Runtime {
    /// Whether the lock takes this press. It is no activity: a button pressed in a pocket keeps
    /// neither the screen nor the player awake, and does not click. On a lit screen it shows the lock.
    pub(crate) fn locked_out(&mut self, input: NormalizedInput) -> bool {
        if self.timer_takes(input) {
            return true;
        }
        if self.memo_takes(input) {
            return true;
        }
        let taken = self.ui.lock_takes(input);
        if taken && !self.model.screen_off && self.ui.lock_says(input) {
            self.dirty.mark_render();
        }
        taken
    }
    /// `Effect::PowerSleep`: dark at once. The sleep waits until no third press can follow, so that
    /// three presses in a row do not close the sound or an app's work on the way.
    pub(crate) fn on_power_sleep(&mut self) -> Result<(), String> {
        self.effect_inner(Effect::ScreenSleep)?;
        self.power_sleep_at = self.power_may_sleep().then(|| Instant::now() + POWER_TAPS);
        Ok(())
    }
    fn power_may_sleep(&self) -> bool {
        use reborn_core::PlaybackState::{Buffering, Playing};
        !matches!(self.model.playback, Playing | Buffering) && !crate::memos::moving()
    }
    /// How long until a sleep asked for by Power is due.
    pub(crate) fn power_sleep_wait(&self) -> std::time::Duration {
        self.power_sleep_at.map_or(std::time::Duration::MAX, |at| {
            at.saturating_duration_since(Instant::now())
        })
    }
    /// The screen goes dark again after a look at the lock, and a sleep asked for by Power begins.
    pub(crate) fn power_tick(&mut self) {
        if self.ui.lock_glance_over() && !self.model.screen_off {
            if let Err(error) = self.effect(Effect::PowerSleep) {
                self.fail("ui", error);
            }
        }
        if self.power_sleep_at.is_none_or(|at| Instant::now() < at) {
            return;
        }
        self.power_sleep_at = None;
        if self.model.screen_off && !self.sleep_prepared && self.power_may_sleep() {
            if let Err(error) = self.effect(Effect::Platform(PlatformTask::SleepRequest)) {
                self.fail("ui", error);
            }
        }
    }
    pub(crate) fn buttons_trial_tick(&mut self) {
        if let Some(previous) = self
            .ui
            .buttons_trial_expired(&mut self.model, Instant::now())
        {
            self.model.settings.buttons = previous;
            self.checkpoint();
            self.dirty.mark_render();
        }
    }
}
