//! Customize > Buttons in the runtime: a newly saved layout that was not kept within its trial
//! goes back to the one before (`Ui::buttons_trial_expired`), also when its sheet was left with
//! Back or the new buttons could not reach Keep.
use crate::Runtime;
use reborn_core::NormalizedInput;
use std::time::Instant;

impl Runtime {
    /// Whether the lock takes this press; on a lit screen it says so. It is no activity: a button
    /// pressed in a pocket keeps neither the screen nor the player awake, and does not click.
    pub(crate) fn locked_out(&mut self, input: NormalizedInput) -> bool {
        if self.timer_takes(input) {
            return true;
        }
        if !self.ui.lock_takes(input) {
            return false;
        }
        if self.ui.locked && !self.model.screen_off && !matches!(input, NormalizedInput::Release(_))
        {
            self.ui.show_locked();
            self.dirty.mark_render();
        }
        true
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
