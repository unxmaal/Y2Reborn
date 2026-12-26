//! What the player has to look at now: shutdown, and cable and USB.
use reborn_platform::changes::Changes;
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
        }
    }

    /// What is answered as due counts as looked at.
    pub fn due(&mut self, now: Instant, dark: bool) -> Due {
        if self.changes.is_none() && now.saturating_duration_since(self.tried) >= WATCH_AGAIN {
            self.tried = now;
            // A new watch says `all` at its first take.
            self.changes = Changes::watch(&self.folder, &self.cables).ok();
        }
        let news = self.changes.as_mut().map(Changes::take).unwrap_or_default();
        if news.lost {
            self.changes = None;
            self.tried = now;
        }
        let everything = news.all || news.lost;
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
        false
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
pub struct Owner {}

impl Owner {
    pub fn new(_folder: PathBuf) -> Owner {
        Owner {}
    }

    pub fn read(&mut self) {}

    pub fn known(&self) -> bool {
        false
    }

    /// Scans of internal storage wait, `now` in seconds since the start of the system.
    pub fn holds(&self, _now: f64) -> bool {
        false
    }

    /// A scan has to follow what was repaired.
    pub fn asks(&self, _now: f64) -> bool {
        false
    }

    /// `scans` of internal storage have begun, the last one with what was read before.
    pub fn begun(&mut self, _scans: u64, _now: f64) {}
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
