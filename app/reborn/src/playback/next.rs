//! The song after the one playing, opened on a thread of its own: the decode thread goes on
//! sending sound meanwhile. An opening that took longer than the queued audio (a large cover, a
//! slow card) left the output dry about 0.6 s after a start (F99, reports 2026-12-31).
use super::*;

/// The next song that opened, as an index into the job's tracks; none when none does.
type Opened = Option<(usize, BoundDecoder)>;

/// What an opening needs of its job.
#[derive(Clone)]
pub(super) struct Opener {
    log: Observer,
    music_root: PathBuf,
    output: OutputSpec,
    dsp: DspConfig,
    cancel: Cancel,
    id: u64,
    /// The queue entries whose file did not open.
    unopened: Unopened,
}

impl Opener {
    pub(super) fn new(log: &Observer, job: &Job, output: OutputSpec, unopened: &Unopened) -> Self {
        Self {
            log: log.clone(),
            music_root: job.music_root.clone(),
            output,
            dsp: job.dsp.clone(),
            cancel: job.cancel.clone(),
            id: job.id,
            unopened: unopened.clone(),
        }
    }

    /// The first track from `first` on that opens; one that does not is logged and skipped.
    fn open(&self, tracks: &[Track], entries: &[QueueEntryId], first: usize) -> Opened {
        for (candidate, track) in tracks.iter().enumerate().skip(first) {
            match BoundDecoder::open(
                track,
                &self.music_root,
                self.output,
                self.dsp.clone(),
                self.cancel.clone(),
            ) {
                Ok(next) => return Some((candidate, next)),
                // A stopped or replaced job makes every open exit at once: no file failed (F29,
                // ten of these per quick Next).
                Err(e) if open_cancelled(&e) || self.cancel.is_cancelled() => return None,
                Err(e) => {
                    let mut unopened = self.unopened.lock().unwrap_or_else(|e| e.into_inner());
                    unopened.extend(entries.get(candidate));
                    drop(unopened);
                    self.log.emit(
                        Level::Warn,
                        "playback",
                        "next_track_open_failed",
                        &e,
                        Some(self.id),
                        json!({"track_id":track.id,"recovery":"skip_to_next_track"}),
                    )
                }
            }
        }
        None
    }

    /// Start opening the first track from `first` on.
    pub(super) fn start(
        &self,
        tracks: &[Track],
        entries: &[QueueEntryId],
        first: usize,
    ) -> Opening {
        let (done, opened) = sync_channel(1);
        let (opener, list, ids) = (self.clone(), tracks.to_vec(), entries.to_vec());
        // Without a thread `done` is dropped, and `Opening::poll` opens the song itself.
        let _ = thread::Builder::new()
            .name("next-song".into())
            .spawn(move || {
                let _ = done.send(opener.open(&list, &ids, first));
            });
        Opening {
            opened,
            first,
            entries: entries.to_vec(),
        }
    }
}

/// An opening under way, and the queue it was started for.
pub(super) struct Opening {
    opened: Receiver<Opened>,
    first: usize,
    entries: Vec<QueueEntryId>,
}

impl Opening {
    /// What opened, once it has (waiting for it up to `wait`).
    pub(super) fn poll(&self, wait: Duration, opener: &Opener, tracks: &[Track]) -> Option<Opened> {
        match self.opened.recv_timeout(wait) {
            Ok(opened) => Some(opened),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                Some(opener.open(tracks, &self.entries, self.first))
            }
        }
    }

    /// Whether the queue still begins with the song being opened.
    pub(super) fn starts_with(&self, entries: &[QueueEntryId]) -> bool {
        self.entries.get(self.first) == entries.get(self.first)
    }

    /// Whether `opened` is still the answer for a queue edited meanwhile: nothing up to the song
    /// that opened (everything, if none did) has changed.
    pub(super) fn holds(&self, opened: &Opened, entries: &[QueueEntryId]) -> bool {
        match opened {
            Some((index, _)) => self.entries.get(..=*index) == entries.get(..=*index),
            None => self.entries == entries,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[u64]) -> Vec<QueueEntryId> {
        ids.iter().copied().map(QueueEntryId).collect()
    }

    /// An opening that is still under way holds nobody up, and one for a queue edited meanwhile is
    /// only used if the song it was for still comes next.
    #[test]
    fn an_opening_under_way_is_not_waited_for_and_an_edited_queue_is_noticed() {
        let root = std::env::temp_dir().join(format!("reborn-next-{}", std::process::id()));
        let opener = Opener {
            log: Observer::new(&root).unwrap(),
            music_root: root.clone(),
            output: OutputSpec {
                rate: 44100,
                format: PcmFormat::S16LE,
            },
            dsp: DspConfig::with_volume(100),
            cancel: Cancel::new().unwrap(),
            id: 1,
            unopened: Default::default(),
        };
        let (done, opened) = sync_channel(1);
        let opening = Opening {
            opened,
            first: 1,
            entries: ids(&[1, 2, 3]),
        };
        assert!(opening.poll(Duration::ZERO, &opener, &[]).is_none());
        assert!(opening.starts_with(&ids(&[1, 2, 9])));
        assert!(!opening.starts_with(&ids(&[1, 9, 2, 3])));
        assert!(!opening.starts_with(&ids(&[1])));
        done.send(None).unwrap();
        let none = opening.poll(Duration::ZERO, &opener, &[]).unwrap();
        assert!(none.is_none());
        assert!(opening.holds(&none, &ids(&[1, 2, 3])));
        assert!(
            !opening.holds(&none, &ids(&[1, 2, 3, 4])),
            "a song added since may open"
        );
        // Its thread is gone without an answer: the song is opened by the caller.
        drop(done);
        assert!(opening
            .poll(Duration::ZERO, &opener, &[])
            .unwrap()
            .is_none());
    }
}
