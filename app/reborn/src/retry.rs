//! Saves that fail: tried again ever more rarely. Full or read-only storage does not mend by
//! trying, and each try writes a whole file.
use crate::*;

const FIRST_WAIT: Duration = Duration::from_secs(60);
/// Shorter than for ratings: the session is what a power loss puts back.
const SESSION_WAIT: Duration = Duration::from_secs(600);

/// No timer: a pass the loop makes anyway looks whether the wait is over.
#[derive(Default)]
pub(crate) struct Retry {
    again: Option<(Instant, Duration)>,
    /// The listener has not been told yet.
    pub(crate) tell: bool,
}
impl Retry {
    pub(crate) fn failed(&self) -> bool {
        self.again.is_some()
    }
    pub(crate) fn waits(&self, now: Instant) -> bool {
        self.again.is_some_and(|(at, _)| now < at)
    }
    /// The next look finds the wait over.
    pub(crate) fn now(&mut self) {
        if let Some((at, _)) = &mut self.again {
            *at = Instant::now();
        }
    }
    /// A save failed: whether it is the first in a row. One tried before its time (a setting
    /// changed) makes the wait no longer.
    pub(crate) fn fail(&mut self, now: Instant, longest: Duration) -> bool {
        let first = !self.failed();
        if !self.waits(now) {
            let wait = self.again.map_or(FIRST_WAIT, |(_, wait)| wait * 2);
            let wait = wait.min(longest);
            self.again = Some((now + wait, wait));
        }
        first
    }
    #[cfg(test)]
    pub(crate) fn next(&self) -> Option<Instant> {
        self.again.map(|(at, _)| at)
    }
}

impl Runtime {
    /// The session is owed, and not waiting after a failure.
    pub(crate) fn checkpoint_due(&self) -> bool {
        self.dirty.checkpoint_due() && !self.session_retry.waits(Instant::now())
    }
    pub(crate) fn session_saved(&mut self, result: std::io::Result<()>, now: Instant) {
        let Err(e) = result else {
            let before = std::mem::take(&mut self.session_retry);
            self.dirty.checkpoint_succeeded();
            if before.failed() {
                self.marks_now();
                self.write_marks();
                if !before.tell && !self.model.screen_off {
                    self.ui.flash("Your changes are saved again.");
                    self.dirty.mark_render();
                }
            }
            return;
        };
        self.dirty.checkpoint_failed();
        if self.session_retry.fail(now, SESSION_WAIT) {
            self.session_retry.tell = true;
            self.log.emit(
                Level::Warn,
                "core",
                "checkpoint_failed",
                &e.to_string(),
                None,
                json!({}),
            );
        }
        if self.session_retry.tell && !self.model.screen_off {
            self.session_retry.tell = false;
            self.ui.flash(match e.kind() {
                std::io::ErrorKind::StorageFull => {
                    "Internal storage is full. Changes aren't saved."
                }
                std::io::ErrorKind::ReadOnlyFilesystem => {
                    "Internal storage is locked. Changes aren't saved."
                }
                _ => "Couldn't save your changes.",
            });
            self.dirty.mark_render();
        }
    }
}
