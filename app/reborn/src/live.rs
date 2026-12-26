//! What the player has to look at now: shutdown, and cable and USB.
use reborn_platform::changes::{music_owner, Changes, MusicOwner, MusicOwnerState, MUSIC_OWNER};
use std::{
    os::fd::{AsFd, BorrowedFd},
    path::PathBuf,
    time::{Duration, Instant},
};

const WATCHED: Duration = Duration::from_secs(5);
const SHUTDOWN_POLL: Duration = Duration::from_millis(250);
const USB_POLL: Duration = Duration::from_millis(500);
const USB_POLL_DARK: Duration = Duration::from_secs(1);
const WATCH_AGAIN: Duration = Duration::from_secs(30);
/// A repair of the music's owner that takes longer is not waited for.
const REPAIR: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub shutdown: bool,
    pub usb: bool,
}

pub struct Live {
    folder: PathBuf,
    cables: PathBuf,
    changes: Option<Changes>,
    /// When the watch was last tried or lost.
    tried: Instant,
    cable_assumed: bool,
    shutdown_looked: Option<Instant>,
    usb_looked: Option<Instant>,
    /// The music's owner has to be read.
    owner_said: bool,
}

impl Live {
    pub fn new(folder: PathBuf, cables: PathBuf, now: Instant) -> Live {
        let changes = Changes::watch(&folder, &cables).ok();
        Live {
            folder,
            cables,
            changes,
            tried: now,
            cable_assumed: false,
            shutdown_looked: None,
            usb_looked: None,
            owner_said: false,
        }
    }

    /// What is answered as due counts as looked at.
    pub fn due(&mut self, now: Instant, dark: bool) -> Due {
        if self.changes.is_none() && now.saturating_duration_since(self.tried) >= WATCH_AGAIN {
            self.tried = now;
            self.owner_said = true;
            // A new watch says `all` at its first take.
            self.changes = Changes::watch(&self.folder, &self.cables).ok();
        }
        let news = self.changes.as_mut().map(Changes::take).unwrap_or_default();
        if news.lost {
            self.changes = None;
            self.tried = now;
        }
        let everything = news.all || news.lost;
        self.owner_said |= everything || news.states.contains(MUSIC_OWNER);
        let shutdown_every = if self.changes.is_some() {
            WATCHED
        } else {
            SHUTDOWN_POLL
        };
        let watched = self.watched();
        // One slow look that is due takes the other along, so one wake serves both.
        let late = watched
            && [self.shutdown_looked, self.usb_looked]
                .into_iter()
                .flatten()
                .any(|at| now.saturating_duration_since(at) >= WATCHED);
        let usb_every = if watched {
            WATCHED
        } else if dark {
            USB_POLL_DARK
        } else {
            USB_POLL
        };
        let shutdown_said = late || everything || news.states.contains("shutdown");
        let usb_said = late || everything || news.cable || news.states.contains("usb");
        Due {
            shutdown: look(
                &mut self.shutdown_looked,
                now,
                shutdown_every,
                shutdown_said,
            ),
            usb: look(&mut self.usb_looked, now, usb_every, usb_said),
        }
    }

    /// Whether the owner's state has to be read; answered once.
    pub fn take_owner(&mut self) -> bool {
        std::mem::take(&mut self.owner_said)
    }

    /// How long until the first slow look is due; none while not watched.
    pub fn next_look(&self, now: Instant) -> Option<Duration> {
        let left = |looked: Option<Instant>| {
            looked.map_or(Duration::ZERO, |at| {
                (at + WATCHED).saturating_duration_since(now)
            })
        };
        self.watched()
            .then(|| left(self.shutdown_looked).min(left(self.usb_looked)))
    }

    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.changes.as_ref().map(AsFd::as_fd)
    }

    /// Shutdown and cable both.
    pub fn watched(&self) -> bool {
        let followed = |changes: &Changes| changes.follows_cable() || self.cable_assumed;
        self.changes.as_ref().is_some_and(followed)
    }

    #[cfg(test)]
    pub(crate) fn assume_cable(&mut self) {
        self.cable_assumed = true;
    }
}

/// How far internal storage's songs are the player's, and the scans that follow from it.
pub struct Owner {
    folder: PathBuf,
    state: Option<MusicOwner>,
    /// `changed` as known when the last scan began.
    scanned: u64,
    scans: u64,
    /// When the repair began that was scanned for without its end.
    given_up: Option<f64>,
}

impl Owner {
    pub fn new(folder: PathBuf) -> Owner {
        let state = music_owner(&folder);
        Owner {
            folder,
            state,
            scanned: 0,
            scans: 0,
            given_up: None,
        }
    }

    pub fn read(&mut self) {
        self.state = music_owner(&self.folder);
    }

    pub fn known(&self) -> bool {
        self.state.is_some()
    }

    fn running(&self) -> Option<f64> {
        let state = self.state.as_ref()?;
        (state.state == MusicOwnerState::Running).then_some(state.boottime_s)
    }

    /// Scans of internal storage wait, `now` in seconds since the start of the system.
    pub fn holds(&self, now: f64) -> bool {
        // One that begins later than now, but for rounding, is damaged.
        self.running()
            .is_some_and(|began| (-60. ..REPAIR.as_secs_f64()).contains(&(now - began)))
    }

    /// A scan has to follow what was repaired.
    pub fn asks(&self, now: f64) -> bool {
        match (&self.state, self.running()) {
            (_, Some(began)) => !self.holds(now) && self.given_up != Some(began),
            (Some(ended), None) => ended.changed != self.scanned,
            (None, None) => false,
        }
    }

    /// `scans` of internal storage have begun, the last one with what was read before.
    pub fn begun(&mut self, scans: u64, now: f64) {
        if scans == self.scans {
            return;
        }
        self.scans = scans;
        if let Some(state) = &self.state {
            self.scanned = state.changed;
        }
        if !self.holds(now) {
            self.given_up = self.running().or(self.given_up);
        }
    }
}

fn look(looked: &mut Option<Instant>, now: Instant, every: Duration, said: bool) -> bool {
    let due = said || looked.is_none_or(|at| now.saturating_duration_since(at) >= every);
    if due {
        *looked = Some(now);
    }
    due
}

#[cfg(test)]
#[path = "live_late_tests.rs"]
mod live_late_tests;

#[cfg(test)]
#[path = "live_owner_tests.rs"]
mod live_owner_tests;

#[cfg(test)]
#[path = "live_tests.rs"]
mod live_tests;
