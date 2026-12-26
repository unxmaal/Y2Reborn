//! What a headphone's buttons do.
use crate::*;
use reborn_core::PlatformTask;

impl Runtime {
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
