//! What a headphone's buttons do.
use crate::*;
use reborn_core::PlatformTask;

impl Runtime {
    /// A button of a car or headphones, over Bluetooth.
    pub(crate) fn remote_button(&mut self, button: avrcp::RemoteAction) -> Result<(), String> {
        if self.silence_timer() {
            return Ok(());
        }
        let action = button.semantic(&self.model);
        let songs = self.model.queue.len();
        self.log.emit(
            Level::Info,
            "bluetooth",
            "remote_press",
            "A Bluetooth button was pressed",
            None,
            json!({
                "button":format!("{button:?}"),
                "acts":action.is_some(),
                "playback":self.model.playback,
                "position":(self.model.queue_position + 1).min(songs),
                "songs":songs,
                "repeat":self.model.settings.repeat,
            }),
        );
        match action {
            Some(action) => self.remote(action),
            None => Ok(()),
        }
    }

    pub(crate) fn remote(&mut self, action: reborn_core::Action) -> Result<(), String> {
        let updating = matches!(
            self.model.platform.busy,
            Some(PlatformTask::UpdateApply | PlatformTask::UpdateRollback)
        );
        if self.ui.update_run || updating || self.model.platform.shutting_down.is_some() {
            return Ok(());
        }
        let effect = self.ui.remote_pressed(&mut self.model, action);
        self.effect(effect)
    }
}
