//! What a headphone's buttons do.
use crate::*;

impl Runtime {
    pub(crate) fn remote(&mut self, action: reborn_core::Action) -> Result<(), String> {
        let effect = self.ui.model_action(&mut self.model, action);
        self.effect(effect)
    }
}
