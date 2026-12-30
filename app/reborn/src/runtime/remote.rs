//! What a headphone's buttons do.
use crate::*;
use reborn_core::PlatformTask;

impl Runtime {
    /// A button of a car or headphones, over Bluetooth, and where it was pressed when that is known.
    pub(crate) fn remote_press(&mut self, press: avrcp::Press) -> Result<(), String> {
        if self.silence_timer() {
            return Ok(());
        }
        let button = press.action;
        let Some(address) = self.pressed_elsewhere(&press) else {
            return self.remote_button_on(button, false);
        };
        let output = AudioOutput::Bluetooth(address.clone());
        // One action: a second one is refused while the output starts.
        let both = self.with_model_action(|rt| {
            rt.switch(output)?;
            rt.remote_button_on(button, true)
        });
        match both {
            Ok(()) => {
                self.output_follows(&address, false);
                Ok(())
            }
            Err(error) => {
                self.fail("avrcp", error);
                self.remote_button_on(button, false)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn remote_button(&mut self, action: avrcp::RemoteAction) -> Result<(), String> {
        self.remote_press(avrcp::Press {
            action,
            device: None,
        })
    }

    /// Someone who presses Play, Next or Previous wants to hear it there: that device, when it is not
    /// the output. Headphones taken out of the ears send Pause, which moves nothing.
    fn pressed_elsewhere(&self, press: &avrcp::Press) -> Option<String> {
        if press.action == avrcp::RemoteAction::Pause || self.takes_no_remote() || memos::moving() {
            return None;
        }
        let path = press.device.as_ref()?;
        let mut devices = self.bt_state.devices.iter();
        let from = devices.find(|d| &d.path == path && d.connected && d.audio)?;
        let here = self.model.output.is_on(&from.address);
        (!here && self.bt_state.playback_rate(&from.address).is_ok()).then(|| from.address.clone())
    }

    /// The sound moves to a device that connected.
    pub(crate) fn follow_device(&mut self, address: &str) -> Result<(), String> {
        let output = AudioOutput::Bluetooth(address.into());
        let after_loss = (self.listening.lost_peer.as_ref()).is_some_and(|lost| !lost.is(&output))
            || self.ui.notice == HEADPHONES_LOST;
        self.with_model_action(|rt| rt.switch(output))?;
        self.output_follows(address, after_loss);
        Ok(())
    }

    fn output_follows(&mut self, address: &str, after_loss: bool) {
        self.listening.output_by_hand = false;
        let name = (self.bt_name(address)).unwrap_or_else(|| "Bluetooth headphones".into());
        self.tell(if after_loss {
            format!("Paused. Sound now goes to {name}")
        } else {
            format!("Audio switched to {name}")
        });
    }

    fn takes_no_remote(&self) -> bool {
        let updating = matches!(
            self.model.platform.busy,
            Some(PlatformTask::UpdateApply | PlatformTask::UpdateRollback)
        );
        self.ui.update_run || updating || self.model.platform.shutting_down.is_some()
    }

    fn remote_button_on(&mut self, button: avrcp::RemoteAction, moved: bool) -> Result<(), String> {
        // It plays, only elsewhere until now: a key that is Play and Pause in one means Play.
        let button = match button {
            avrcp::RemoteAction::Toggle if moved => avrcp::RemoteAction::Play,
            other => other,
        };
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
                "moved":moved,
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
        if self.takes_no_remote() {
            return Ok(());
        }
        let effect = self.ui.remote_pressed(&mut self.model, action);
        self.effect(effect)
    }
}
