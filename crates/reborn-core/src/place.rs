//! Where the player is in the saved session, in `place.json` beside it (y2r-by0b). A song change
//! moves the place alone; the session, megabytes with a long queue, is written when anything else
//! changed. A Reborn that does not know the file goes back to the song the session was saved with.
use crate::{queue::HistoryEntry, session_stamp, AppModel, SessionStamp};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    hash::{DefaultHasher, Hasher},
    io::{self, Write},
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// Longer than any `Place` as text, and well inside one disk block.
const PLACE_BYTES: usize = 1024;

#[derive(Serialize, Deserialize)]
struct Place {
    session: SessionStamp,
    queue_position: usize,
    track_id: i64,
    ms: u64,
    /// The queue's songs that went into the history since the session, oldest first.
    played: Vec<usize>,
}

/// The session file as it was last written or read.
#[derive(Debug, Clone)]
pub struct Saved {
    stamp: SessionStamp,
    /// All of it but the place; none for one that was read.
    rest: Option<u64>,
    history: Vec<HistoryEntry>,
}

struct Digest(DefaultHasher);
impl Write for Digest {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn path_beside(session: &Path) -> PathBuf {
    session.with_file_name("place.json")
}

impl AppModel {
    /// What the session holds besides the place.
    pub(crate) fn rest(&mut self) -> io::Result<u64> {
        let place = (
            std::mem::take(&mut self.queue_position),
            std::mem::take(&mut self.position_ms),
            std::mem::take(&mut self.history),
        );
        let mut digest = Digest(DefaultHasher::new());
        let told = serde_json::to_writer(&mut digest, self);
        (self.queue_position, self.position_ms, self.history) = place;
        told?;
        Ok(digest.0.finish())
    }

    /// The session at `path` holds all of this model.
    pub(crate) fn session_written(&mut self, path: &Path, rest: Option<u64>) {
        self.saved = session_stamp(path).ok().map(|stamp| Saved {
            stamp,
            rest,
            history: self.history.clone(),
        });
    }

    /// Whether the session at `path` differs from this model in its place only.
    pub(crate) fn only_moved(&self, path: &Path, rest: u64) -> bool {
        self.saved.as_ref().is_some_and(|s| {
            s.rest == Some(rest) && session_stamp(path).is_ok_and(|now| now == s.stamp)
        })
    }

    /// Save only the place, beside the session at `path`, which stays as it is. A cut write is no
    /// valid file, and a session written later has another stamp; both leave the session's own.
    pub(crate) fn save_place(&self, path: &Path) -> io::Result<()> {
        let track = self
            .current()
            .ok_or_else(|| io::Error::other("no current song"))?;
        let saved = self
            .saved
            .as_ref()
            .filter(|s| session_stamp(path).is_ok_and(|now| now == s.stamp))
            .ok_or_else(|| io::Error::other("no session to put the place beside"))?;
        let text = serde_json::to_string(&Place {
            session: saved.stamp,
            queue_position: self.queue_position,
            track_id: track.id,
            ms: self.position_ms,
            played: self
                .played_since(&saved.history)
                .ok_or_else(|| io::Error::other("another history"))?,
        })?;
        if text.len() >= PLACE_BYTES {
            return Err(io::Error::other("place too large"));
        }
        // One size, written in place: no new file, no rename, one flush.
        let beside = path_beside(path);
        let new = !beside.exists();
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&beside)?;
        file.write_all_at(
            format!("{text:<width$}\n", width = PLACE_BYTES - 1).as_bytes(),
            0,
        )?;
        file.sync_data()?;
        // A new file's name is on disk with its folder.
        match beside.parent().filter(|_| new) {
            Some(folder) => fs::File::open(folder)?.sync_all(),
            None => Ok(()),
        }
    }

    /// The queue's songs whose playing makes the history out of `then`.
    fn played_since(&self, then: &[HistoryEntry]) -> Option<Vec<usize>> {
        let now = &self.history;
        (0..=now.len()).find_map(|n| {
            let new = &now[now.len() - n..];
            let mut made = then.to_vec();
            for entry in new {
                crate::queue::note(&mut made, entry.clone());
            }
            (made == *now).then(|| new.iter().map(|e| self.queued_at(e)).collect())
        })?
    }

    /// Where `entry` stands in the queue, looked for from the current song backwards first.
    fn queued_at(&self, entry: &HistoryEntry) -> Option<usize> {
        let is = |i: &usize| {
            let t = &self.queue[*i];
            t.path == entry.path && t.source_id == entry.source_id
        };
        let here = self.queue_position.min(self.queue.len());
        (0..here)
            .rev()
            .find(is)
            .or_else(|| (here..self.queue.len()).find(is))
    }

    /// The place saved after the session at `path`, if it fits it.
    pub(crate) fn take_place(&mut self, path: &Path) {
        let read = || -> Option<Place> {
            let place: Place = serde_json::from_slice(&fs::read(path_beside(path)).ok()?).ok()?;
            let there = self.queue.get(place.queue_position)?.id == place.track_id;
            (there
                && place.session == session_stamp(path).ok()?
                && place.played.iter().all(|i| *i < self.queue.len()))
            .then_some(place)
        };
        let Some(place) = read() else { return };
        (self.queue_position, self.position_ms) = (place.queue_position, place.ms);
        for i in place.played {
            let entry = HistoryEntry {
                source_id: self.queue[i].source_id.clone(),
                path: self.queue[i].path.clone(),
            };
            crate::queue::note(&mut self.history, entry);
        }
    }
}

#[cfg(test)]
#[path = "place_tests.rs"]
mod place_tests;
