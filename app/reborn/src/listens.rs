//! Remembers how each synced song was left, for the counts of the computer it came from.
use crate::{sync::SYNC, Runtime};
use reborn_core::listen::{End, Listening};
use reborn_observability::Level;
use reborn_platform::{listens, scrobble::boottime_ms};
use serde_json::json;
use std::cell::RefCell;

thread_local! {
    static LISTENING: RefCell<Listening> = RefCell::default();
}

impl Runtime {
    /// Said before the queue moves.
    pub(crate) fn listen_ends(&self, end: End) {
        LISTENING.with_borrow_mut(|l| l.ends(end));
    }

    pub(crate) fn listens_tick(&mut self) {
        let position = self.model.queue_position;
        let entry = self.model.queue_entry_ids.get(position).map(|e| e.0);
        let current = entry.zip(self.model.queue.get(position));
        let playing = self.model.playback == reborn_core::PlaybackState::Playing;
        let at = self.model.position_ms;
        let heard = LISTENING.with_borrow_mut(|l| l.observe(current, playing, at, boottime_ms()));
        let Some(heard) = heard else {
            return;
        };
        self.note_left(&heard);
        let (data, folder) = SYNC.with_borrow(|s| (s.places.data.clone(), s.places.folder.clone()));
        let Some(path) = heard
            .path
            .strip_prefix(folder)
            .ok()
            .and_then(|p| p.to_str())
        else {
            return;
        };
        if !data.join("pairing.json").is_file() {
            return;
        }
        if let Err(e) = listens::add(&data, &listens::boot_id(), path, &heard) {
            let fields = json!({"error": e.to_string()});
            let text = "Song not noted for the computer";
            self.log
                .emit(Level::Warn, "library", "listen_failed", text, None, fields);
        }
    }
}
