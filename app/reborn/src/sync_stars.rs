//! The star ratings that go with a sync: those the listener gave, and those of the computer.
use super::*;
use reborn_core::Track;
use reborn_platform::stars::{hand_over, Brought, Own};
use std::collections::HashMap;
use std::path::Path;

/// The song's place in the synced folder.
fn place<'a>(track: &'a Track, folder: &Path) -> Option<&'a str> {
    let there = track.online && !track.is_radio();
    let path = there.then(|| track.path.strip_prefix(folder).ok())?;
    path?.to_str()
}

impl Runtime {
    /// The list for the program and the place for its answer. None if it cannot be written: the
    /// music is synced without them.
    pub(super) fn stars_for(&self, places: &Places) -> Option<(PathBuf, PathBuf)> {
        let tracks = self.model.library.tracks.iter();
        let own = tracks.filter_map(|track| {
            let path = place(track, &places.folder)?;
            let (rating, mac) = self.model.marks.rating(track)?;
            Some(Own { path, rating, mac })
        });
        let written = hand_over(&places.data, own);
        if let Err(e) = &written {
            self.sync_log("sync_stars_failed", json!({"error": e.to_string()}));
        }
        written.ok()
    }

    /// What the program brought, once the library is read again: it knows songs that are new here.
    pub(super) fn take_stars(&mut self) {
        if self.model.library.scanning || self.query.is_some() {
            return;
        }
        let told = SYNC.with_borrow_mut(|s| {
            let told = s.stars_came.as_ref()?.0.try_recv();
            if told == Err(TryRecvError::Empty) {
                return None;
            }
            Some((told.unwrap_or_default(), s.stars_came.take()?.1))
        });
        let Some((Brought { came, cut }, answer)) = told else {
            return;
        };
        let folder = SYNC.with_borrow(|s| s.places.folder.clone());
        let model = &mut self.model;
        // The card does not tell large letters from small ones.
        let tracks = model.library.tracks.iter();
        let songs: HashMap<String, &Track> = tracks
            .filter_map(|track| Some((place(track, &folder)?.to_lowercase(), track)))
            .collect();
        let mut taken = 0;
        for star in &came {
            if let Some(track) = songs.get(&star.path.to_lowercase()) {
                taken += usize::from(model.marks.take(track, star.was, star.rating, star.mac));
            }
        }
        self.sync_log(
            "sync_stars",
            json!({"came": came.len(), "taken": taken, "cut": cut}),
        );
        if cut {
            if let SyncView::Done(done) = &mut self.ui.sync {
                done.stars_cut = true;
                self.dirty.mark_render();
            }
        }
        if taken > 0 {
            self.save_marks_soon();
            self.write_marks();
            self.dirty.mark_render();
        }
        // Not before the stars are on the disk, and never what was not read whole.
        if !cut && !self.model.marks.unsaved() {
            let _ = std::fs::remove_file(answer);
        }
    }
}
