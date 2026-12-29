//! The stars given to songs, saved with the session's checkpoints.
use crate::{retry::Retry, *};

pub(crate) const FILE: &str = "state/song-marks.json";
const LONGEST_WAIT: Duration = Duration::from_secs(3600);

impl Runtime {
    /// Stars were given: saved with the next checkpoint, whatever failed before.
    pub(crate) fn save_marks_soon(&mut self) {
        self.marks_retry.tell = true;
        self.marks_now();
        self.dirty.mark_persistence();
    }
    /// The next `write_marks` does not wait: before sleep, before power off.
    pub(crate) fn marks_now(&mut self) {
        self.marks_retry.now();
    }
    pub(crate) fn write_marks(&mut self) {
        self.write_marks_at(Instant::now());
    }
    pub(crate) fn write_marks_at(&mut self, now: Instant) {
        if !self.model.marks.unsaved() || self.marks_retry.waits(now) {
            return;
        }
        let Err(e) = self.model.marks.save(&self.root.join(FILE)) else {
            self.marks_retry = Retry::default();
            return;
        };
        if self.marks_retry.fail(now, LONGEST_WAIT) {
            self.log.emit(
                Level::Warn,
                "library",
                "marks_failed",
                "Ratings not saved",
                None,
                json!({"error": e.to_string()}),
            );
        }
        if self.marks_retry.tell && !self.model.screen_off {
            self.marks_retry.tell = false;
            self.ui.flash("Couldn't save your ratings.");
            self.dirty.mark_render();
        }
    }
}
