//! The one way to tell the listener something.
use crate::*;

impl Runtime {
    pub(crate) fn tell(&mut self, text: impl Into<String>) {
        self.ui.flash(text);
    }
    pub(crate) fn tell_volume(&mut self) {
        self.ui.show_volume();
    }
}
