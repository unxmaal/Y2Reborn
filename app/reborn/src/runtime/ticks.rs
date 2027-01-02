//! What the main loop owes every pass besides its own steps.
use crate::Runtime;
use reborn_core::copies;
use reborn_observability::Level;
use serde_json::json;
use std::time::{Duration, Instant};

/// How long the notice of a restored file stays.
const RESTORED_SHOWN: Duration = Duration::from_secs(6);

impl Runtime {
    /// What the main loop owes every pass besides its own steps: audiobook chapters, the sleep
    /// timer and the film's picture.
    pub(crate) fn background_ticks(&mut self) {
        self.receive_chapters();
        self.deletions_tick();
        self.sleep_timer_tick();
        self.clocks_tick();
        self.podcasts_tick();
        self.sound_tick();
        self.buttons_trial_tick();
        self.power_tick();
        // Before the film's: both use one texture.
        self.photos_tick();
        self.video_tick();
        self.tell_restored();
    }

    /// Say once that a file was replaced by a copy or could not be opened, when the screen can show it.
    fn tell_restored(&mut self) {
        if self.boot_fade > 0 || self.model.screen_off {
            return;
        }
        let unread = copies::take_unread(&self.root);
        if !unread.is_empty() {
            self.log.emit(
                Level::Warn,
                "core",
                "saved_data_unread",
                "A saved file could not be opened and is not written over",
                None,
                json!({"paths":unread}),
            );
            self.ui
                .flash("Saved data couldn't be opened. Changes won't be kept.");
            self.ui.notice_until = Some(Instant::now() + RESTORED_SHOWN);
        }
        let restored = copies::take_restored(&self.root);
        for file in &restored {
            self.log.emit(
                Level::Warn,
                "core",
                "restored_from_copy",
                "A damaged file was replaced by its newest copy",
                None,
                json!({"path":file.path,"kept":file.kept,"copy":file.copy}),
            );
        }
        if !restored.is_empty() {
            self.ui
                .flash("Some saved data was damaged. An earlier copy is in use.");
            self.ui.notice_until = Some(Instant::now() + RESTORED_SHOWN);
        }
    }
}
