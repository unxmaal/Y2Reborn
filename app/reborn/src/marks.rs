//! The stars given to songs, saved with the session's checkpoints.
use crate::*;

pub(crate) const FILE: &str = "state/song-marks.json";

impl Runtime {
    pub(crate) fn write_marks(&mut self) {
        if let Err(e) = self.model.marks.save(&self.root.join(FILE)) {
            self.log.emit(
                Level::Warn,
                "library",
                "marks_failed",
                "Ratings not saved",
                None,
                json!({"error": e.to_string()}),
            );
        }
    }
}
