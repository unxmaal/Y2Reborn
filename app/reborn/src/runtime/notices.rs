//! The one way to tell the listener something.
use crate::*;

impl Runtime {
    pub(crate) fn tell(&mut self, text: impl Into<String>) {
        self.ui.flash(text);
    }
    /// A device connected but does not get the sound by itself: one press gives it.
    pub(crate) fn offer_sound(&mut self, address: &str) {
        let mut devices = self.bt_state.devices.iter();
        let Some(device) = devices.find(|d| d.address.eq_ignore_ascii_case(address)) else {
            return;
        };
        self.ui.offer_sound(&device.path, &device.name);
        self.log.emit(
            Level::Info,
            "audio",
            "output_offered",
            "A second Bluetooth device connected; the listener is asked",
            None,
            json!({"address":address,"by_hand":self.listening.output_by_hand}),
        );
        self.dirty.mark_render();
    }
    pub(crate) fn tell_volume(&mut self) {
        self.ui.show_volume();
    }
}
