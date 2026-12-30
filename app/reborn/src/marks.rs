//! The stars given to songs and the own smart playlists, saved with the session's checkpoints.
use crate::{retry::Retry, *};

pub(crate) const FILE: &str = "state/song-marks.json";
pub(crate) const SMART_FILE: &str = "state/smart-lists.json";
const LONGEST_WAIT: Duration = Duration::from_secs(3600);

impl Runtime {
    /// Stars were given or a list changed: saved with the next checkpoint, whatever failed before.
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
        let (marks, smart) = (self.model.marks.unsaved(), self.model.smart.unsaved());
        let alarms = self.model.alarms.unsaved();
        if !(marks || smart || alarms) || self.marks_retry.waits(now) {
            return;
        }
        let mut failed = None;
        if marks {
            let saved = self.model.marks.save(&self.root.join(FILE));
            failed = saved.err().map(|e| ("ratings", e));
        }
        if smart {
            let saved = self.model.smart.save(&self.root.join(SMART_FILE));
            failed = saved.err().map(|e| ("smart playlists", e)).or(failed);
        }
        if alarms {
            let saved = self.model.alarms.save(&self.root.join(alarms::FILE));
            failed = saved.err().map(|e| ("alarms", e)).or(failed);
        }
        let Some((what, e)) = failed else {
            self.marks_retry = Retry::default();
            return;
        };
        if self.marks_retry.fail(now, LONGEST_WAIT) {
            self.log.emit(
                Level::Warn,
                "library",
                "marks_failed",
                "Ratings or smart playlists not saved",
                None,
                json!({"what": what, "error": e.to_string()}),
            );
        }
        if self.marks_retry.tell && !self.model.screen_off {
            self.marks_retry.tell = false;
            self.ui.flash(format!("Couldn't save your {what}."));
            self.dirty.mark_render();
        }
    }
}
