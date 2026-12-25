//! What the player has to look at now: shutdown, and cable and USB.
use std::{
    os::fd::BorrowedFd,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub shutdown: bool,
    pub usb: bool,
}

pub struct Live;

impl Live {
    pub fn new(_folder: PathBuf, _cables: PathBuf, _now: Instant) -> Live {
        Live
    }

    pub fn due(&mut self, _now: Instant, _dark: bool) -> Due {
        todo!()
    }

    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        todo!()
    }

    /// Shutdown and cable both.
    pub fn watched(&self) -> bool {
        todo!()
    }

    #[cfg(test)]
    pub(crate) fn assume_cable(&mut self) {}
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod live_tests;
