//! Whose cover Now Playing shows, so that opening the same song again (a seek, a resume after the
//! pause released its sink) does not blank the picture and decode it anew.
use crate::main_loop::track_art::job as cover_job;
use crate::*;
use std::collections::{HashMap, HashSet};

/// A song in the queue as its picture is asked for (`track_art::playing_key`): the queue entry and
/// the library id. The entry tells two occurrences of one song apart.
pub(crate) type ArtOwner = (QueueEntryId, i64);

/// The song a `load` is about to open.
pub(crate) fn art_owner_of(model: &AppModel) -> Option<ArtOwner> {
    Some((model.current_entry_id()?, model.current()?.id))
}

/// How long the last song's cover stays on screen for the next song, whose picture is decoded once
/// its first audio plays (Y2Linux #181).
pub(crate) const ART_HOLD: std::time::Duration = std::time::Duration::from_secs(3);

/// Until when the cover on screen (`shown`, if `art`) is held for the song now current (`next`):
/// `None` when it belongs to that song, or nothing that can be held (a station's logo) is shown.
pub(crate) fn held_until(
    art: bool,
    shown: Option<ArtOwner>,
    next: Option<ArtOwner>,
    now: Instant,
) -> Option<Instant> {
    (art && shown.is_some() && !keeps_art(shown, next)).then(|| now + ART_HOLD)
}

impl Runtime {
    /// Another song is current: the last one's cover stays on screen until the new picture comes
    /// (`show_art`), the song turns out to have none (`no_art`) or `ART_HOLD` has passed.
    /// Blanked at once, every skin showed its "no cover" picture between two songs (Y2Linux #181).
    pub(crate) fn hold_art(&mut self) {
        let next = art_owner_of(&self.model);
        if keeps_art(self.art_owner, next) {
            return;
        }
        // Nobody sees it, and at the next light it would be another song's.
        if self.model.screen_off {
            self.drop_art();
            self.art_held = None;
            return;
        }
        match held_until(self.art, self.art_owner, next, Instant::now()) {
            // Several skips in a row: held from the first, never longer.
            Some(until) => _ = self.art_held.get_or_insert(until),
            None => self.art = false,
        }
    }

    /// The station's logo, shown or asked for, is forgotten.
    pub(crate) fn forget_logo(&mut self) {
        self.radio_art = None;
        self.radio_art_pending = None;
    }

    /// No picture any more, whoever it belonged to: the current song's is asked for again.
    pub(crate) fn drop_art(&mut self) {
        self.art = false;
        self.asked_art = None;
    }

    /// The song `owner` has no picture: a cover held for it goes.
    pub(crate) fn no_art(&mut self, owner: ArtOwner) {
        self.art_held = None;
        if self.art && self.art_owner != Some(owner) {
            self.art = false;
            self.dirty.mark_render();
        }
    }

    /// A scan ended: a folder's cover may be new or replaced though no song changed. Those that
    /// were not found are asked for again, those on screen are replaced only if they changed.
    pub(crate) fn look_for_covers_again(&mut self) {
        self.ui.doubt_missing_covers();
        let Some(worker) = &mut self.thumbs else {
            return;
        };
        worker.forget_failures();
        let centre = self.ui.collection_art.get();
        let playing = self.model.current().map(|t| t.id);
        let held: HashMap<(u64, artwork::Slot), artwork::Made> = worker
            .made()
            .into_iter()
            .filter(|((thumb, slot), made)| match &self.graphics {
                _ if *slot == artwork::Slot::Playing => self.art && playing == Some(made.id),
                _ if *slot == artwork::Slot::Centre => centre == Some(*thumb),
                Some(renderer) => renderer.thumb_resident(*thumb),
                None => true,
            })
            .collect();
        let songs: HashSet<(i64, &str)> = held
            .values()
            .map(|made| (made.id, made.source.as_str()))
            .collect();
        let songs: HashMap<(i64, &str), &Track> = self
            .model
            .library
            .tracks
            .iter()
            .map(|t| ((t.id, t.source_id.as_str()), t))
            .filter(|(song, _)| songs.contains(song))
            .collect();
        let cache = self.root.join("cache");
        let jobs = held
            .iter()
            .filter_map(|((thumb, slot), made)| {
                let track = songs.get(&(made.id, made.source.as_str()))?;
                Some((cover_job(&self.model, track, *thumb, cache.clone()), *slot))
            })
            .collect();
        worker.recheck(jobs);
    }

    /// A held cover whose time is up goes.
    pub(crate) fn expire_held_art(&mut self, now: Instant) {
        if self.art_held.is_some_and(|until| now >= until) {
            self.art_held = None;
            if self.art {
                self.art = false;
                self.dirty.mark_render();
            }
        }
    }
}

/// Whether the picture shown (`shown`: whose it is, `None` for a station's logo) still belongs
/// to the song about to open (`next`).
pub(crate) fn keeps_art(shown: Option<ArtOwner>, next: Option<ArtOwner>) -> bool {
    shown.is_some() && shown == next
}

#[cfg(test)]
#[path = "../main_tests/art_owner_tests.rs"]
mod tests;
