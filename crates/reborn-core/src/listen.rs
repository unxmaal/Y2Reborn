//! How each song was left, for a computer that keeps the play and skip counts (Sync Music).
//! Pure logic: the player feeds observations, nothing here does I/O.
use crate::Track;
use std::path::PathBuf;

/// A song left before this was only passed by.
const PASSED_MS: u64 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It played to its end.
    Finished,
    /// Next was pressed.
    Next,
    Other,
}

/// One pass of a song, from its first sound; the times are milliseconds since the boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub path: PathBuf,
    pub entry: u64,
    pub duration_ms: u64,
    pub left_at_ms: u64,
    pub end: End,
    pub started_ms: u64,
    pub ended_ms: u64,
}

#[derive(Default)]
pub struct Listening {
    now: Option<Heard>,
    end: Option<End>,
}
impl Listening {
    /// Said before the queue moves: why the song playing ends.
    pub fn ends(&mut self, end: End) {
        self.end = Some(end);
    }
    /// The queue entry playing and its position, every pass; the pass of a song that ended with it.
    pub fn observe(
        &mut self,
        current: Option<(u64, &Track)>,
        playing: bool,
        position_ms: u64,
        now_ms: u64,
    ) -> Option<Heard> {
        let end = self.end.take();
        let same = self.now.as_ref().is_some_and(|heard| {
            let again = position_ms < PASSED_MS && heard.left_at_ms >= 2 * PASSED_MS;
            let entry = current.map(|(entry, _)| entry);
            entry == Some(heard.entry) && end != Some(End::Finished) && !again
        });
        if same {
            if let Some(heard) = self.now.as_mut().filter(|_| playing) {
                heard.left_at_ms = position_ms;
                heard.ended_ms = now_ms;
            }
            return None;
        }
        let left = self.now.take();
        if let Some((entry, track)) = current.filter(|(_, t)| playing && !t.is_radio()) {
            self.now = Some(Heard {
                path: track.path.clone(),
                entry,
                duration_ms: track.duration_ms,
                left_at_ms: position_ms,
                end: End::Other,
                started_ms: now_ms,
                ended_ms: now_ms,
            });
        }
        let mut left = left?;
        left.end = end.unwrap_or(End::Other);
        if left.end == End::Finished {
            left.left_at_ms = left.duration_ms;
            left.ended_ms = now_ms;
        }
        (left.duration_ms > 0 && left.left_at_ms >= PASSED_MS).then_some(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(name: &str) -> Track {
        Track {
            path: name.into(),
            duration_ms: 200_000,
            ..Track::default()
        }
    }
    /// Entry 1 plays from 0 to `to`.
    fn played(to: u64) -> Listening {
        let mut listening = Listening::default();
        assert_eq!(
            listening.observe(Some((1, &song("a"))), true, 0, 1_000),
            None
        );
        assert_eq!(
            listening.observe(Some((1, &song("a"))), true, to, 1_000 + to),
            None
        );
        listening
    }

    #[test]
    fn a_song_that_ends_is_finished_and_next_is_a_skip() {
        let mut l = played(199_000);
        l.ends(End::Finished);
        let heard = l.observe(Some((2, &song("b"))), true, 0, 201_000).unwrap();
        assert_eq!((heard.end, heard.left_at_ms), (End::Finished, 200_000));
        assert_eq!((heard.started_ms, heard.ended_ms), (1_000, 201_000));
        assert_eq!((heard.path, heard.entry), ("a".into(), 1));
        l.observe(Some((2, &song("b"))), true, 9_000, 210_000);
        l.ends(End::Next);
        let heard = l.observe(Some((3, &song("c"))), true, 0, 210_100).unwrap();
        assert_eq!((heard.end, heard.left_at_ms), (End::Next, 9_000));
    }

    #[test]
    fn every_pass_of_a_repeated_song_is_its_own() {
        let mut l = played(199_000);
        for pass in 1..3 {
            l.ends(End::Finished);
            let at = pass * 300_000;
            let heard = l.observe(Some((1, &song("a"))), true, 0, at).unwrap();
            assert_eq!(heard.end, End::Finished);
            assert_eq!(
                l.observe(Some((1, &song("a"))), true, 199_000, at + 199_000),
                None
            );
        }
    }

    #[test]
    fn next_that_changed_nothing_is_forgotten() {
        let mut l = played(100_000);
        l.ends(End::Next);
        assert_eq!(
            l.observe(Some((1, &song("a"))), true, 101_000, 102_000),
            None
        );
        let heard = l.observe(Some((2, &song("b"))), true, 0, 103_000).unwrap();
        assert_eq!(heard.end, End::Other);
    }

    #[test]
    fn a_pause_is_not_an_end_and_a_song_only_passed_is_none() {
        let mut l = played(50_000);
        assert_eq!(
            l.observe(Some((1, &song("a"))), false, 50_000, 9_000_000),
            None
        );
        let heard = l.observe(None, false, 0, 9_000_001).unwrap();
        assert_eq!((heard.end, heard.ended_ms), (End::Other, 51_000));
        assert_eq!(l.observe(Some((2, &song("b"))), true, 0, 9_100_000), None);
        l.ends(End::Next);
        assert_eq!(l.observe(Some((3, &song("c"))), true, 0, 9_101_000), None);
    }

    #[test]
    fn a_song_waiting_at_the_start_or_started_over_is_told_apart() {
        let mut l = Listening::default();
        assert_eq!(l.observe(Some((1, &song("a"))), false, 80_000, 1_000), None);
        assert_eq!(l.observe(Some((1, &song("a"))), true, 80_000, 60_000), None);
        l.observe(Some((1, &song("a"))), true, 90_000, 70_000);
        let heard = l.observe(Some((1, &song("a"))), true, 0, 70_100).unwrap();
        assert_eq!(
            (heard.end, heard.left_at_ms, heard.started_ms),
            (End::Other, 90_000, 60_000)
        );
    }
}
