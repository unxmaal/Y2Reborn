//! Skips, and when songs were last played and skipped, for smart playlists. Without a set clock
//! a time stays unknown until the clock is set in the same start; it is never guessed.
use crate::*;
use reborn_core::listen::{End, Heard};
use std::cell::RefCell;

/// A skip is Next from here to there, as on the computer that keeps the counts (ponticello).
const SKIP_MS: std::ops::Range<u64> = 2_000..20_000;
/// Songs waiting for the clock at most.
const WAITING: usize = 500;

#[derive(Default)]
struct Notes {
    /// The song, whether it was skipped, and when, in milliseconds since the boot.
    waiting: Vec<(PathBuf, bool, u64)>,
    unsaved: bool,
    failed: bool,
}
thread_local! {
    static NOTES: RefCell<Notes> = RefCell::default();
}
/// The play history was saved, or not: whether that is the first failure in a row.
pub(crate) fn saved(ok: bool) -> bool {
    NOTES.with_borrow_mut(|n| {
        n.unsaved = !ok;
        !std::mem::replace(&mut n.failed, !ok) && !ok
    })
}
fn wait(path: PathBuf, skip: bool, at_ms: u64) {
    NOTES.with_borrow_mut(|n| {
        n.waiting.retain(|w| (&w.0, w.1) != (&path, skip));
        if n.waiting.len() == WAITING {
            n.waiting.remove(0);
        }
        n.waiting.push((path, skip, at_ms));
    });
}

/// The history was cleared: nothing heard before may come back into it.
pub(crate) fn forget() {
    NOTES.with_borrow_mut(|n| n.waiting.clear());
}

impl Runtime {
    pub(crate) fn note_play(&mut self, path: PathBuf, now_ms: u64, unix: Option<i64>) {
        wait(path, false, now_ms);
        self.stamp_heard(now_ms, unix);
    }
    pub(crate) fn note_left(&mut self, heard: &Heard) {
        if heard.end != End::Next || !SKIP_MS.contains(&heard.left_at_ms) {
            return;
        }
        let mut songs = self.model.library.tracks.iter();
        let Some(song) = songs.find(|t| t.path == heard.path) else {
            return;
        };
        self.model.play_stats.skip(song);
        wait(heard.path.clone(), true, heard.ended_ms);
        self.owe_heard();
    }
    fn owe_heard(&mut self) {
        NOTES.with_borrow_mut(|n| n.unsaved = true);
        self.dirty.mark_persistence();
    }
    /// The clock is set: when each song waiting for it was heard.
    pub(crate) fn stamp_heard(&mut self, now_ms: u64, unix: Option<i64>) {
        let Some(unix) = unix else {
            return;
        };
        let waiting = NOTES.with_borrow_mut(|n| std::mem::take(&mut n.waiting));
        if waiting.is_empty() {
            return;
        }
        for (path, skip, at_ms) in waiting {
            let ago = now_ms.saturating_sub(at_ms) / 1000;
            self.model.play_stats.stamp(&path, skip, unix - ago as i64);
        }
        self.owe_heard();
    }
    /// With the session's checkpoint; a play is saved at once, with all of these.
    pub(crate) fn write_heard(&mut self) {
        if NOTES.with_borrow_mut(|n| std::mem::take(&mut n.unsaved)) {
            self.save_play_stats();
        }
    }
}
