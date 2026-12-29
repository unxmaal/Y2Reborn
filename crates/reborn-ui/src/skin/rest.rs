//! A skin's own motion while no music plays: a minute after the pause or the last key it rests, so
//! that nothing is drawn for as long as the screen is lit (y2r-ro3o). Play or a key wakes it.
use crate::{titles::now, Ui};
use reborn_core::{AppModel, PlaybackState};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

pub(crate) const MOVES_FOR: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct Rest {
    /// When the skin's motion ends; none while nothing ends it.
    ends: Cell<Option<Instant>>,
    /// Counts how often it moved again after a rest: texts begin anew then.
    pub(crate) woken: Cell<u32>,
    /// All rests so far: pictures go on where they stood.
    pub(crate) rested: Cell<Duration>,
}

fn playing(m: &AppModel) -> bool {
    use PlaybackState::{Buffering, Playing};
    matches!(m.playback, Playing | Buffering)
}

impl Ui {
    /// A key, or the screen is dark.
    pub(crate) fn skin_wakes(&self) {
        let rested = self
            .rest
            .ends
            .take()
            .and_then(|end| now().checked_duration_since(end));
        if let Some(rested) = rested {
            self.rest.woken.set(self.rest.woken.get() + 1);
            self.rest.rested.set(self.rest.rested.get() + rested);
        }
    }

    pub(crate) fn skin_rests_unless_playing(&self, m: &AppModel) {
        if m.screen_off || playing(m) {
            self.skin_wakes();
        }
    }

    /// When the skin's motion ends, or has ended; none while music plays.
    pub(crate) fn skin_moves_until(&self, m: &AppModel) -> Option<Instant> {
        if playing(m) {
            self.skin_wakes();
            return None;
        }
        let end = self.rest.ends.get().unwrap_or_else(|| now() + MOVES_FOR);
        self.rest.ends.set(Some(end));
        Some(end)
    }
}
