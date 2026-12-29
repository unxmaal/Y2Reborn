//! The stars given to songs, saved with the session's checkpoints.
use crate::*;

pub(crate) const FILE: &str = "state/song-marks.json";
const FIRST_WAIT: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(3600);

/// A save that failed: when it may be tried again. No timer: a pass the loop makes anyway looks.
#[derive(Default)]
pub(crate) struct Retry {
    again: Option<(Instant, Duration)>,
    /// The listener gave stars and has not been told yet that they are not saved.
    tell: bool,
}
impl Retry {
    #[cfg(test)]
    pub(crate) fn next(&self) -> Option<Instant> {
        self.again.map(|(at, _)| at)
    }
    fn waits(&self, now: Instant) -> bool {
        self.again.is_some_and(|(at, _)| now < at)
    }
}

impl Runtime {
    /// Stars were given: saved with the next checkpoint, whatever failed before.
    pub(crate) fn save_marks_soon(&mut self) {
        self.marks_retry.tell = true;
        self.marks_now();
        self.dirty.mark_persistence();
    }
    /// The next `write_marks` does not wait: before sleep, before power off.
    pub(crate) fn marks_now(&mut self) {
        if let Some((at, _)) = &mut self.marks_retry.again {
            *at = Instant::now();
        }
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
        let wait = self.marks_retry.again.map(|(_, wait)| wait);
        if wait.is_none() {
            self.log.emit(
                Level::Warn,
                "library",
                "marks_failed",
                "Ratings not saved",
                None,
                json!({"error": e.to_string()}),
            );
        }
        let wait = wait.map_or(FIRST_WAIT, |w| (w * 2).min(LONGEST_WAIT));
        self.marks_retry.again = Some((now + wait, wait));
        if self.marks_retry.tell && !self.model.screen_off {
            self.marks_retry.tell = false;
            self.ui.flash("Couldn't save your ratings.");
            self.dirty.mark_render();
        }
    }
}
