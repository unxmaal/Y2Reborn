//! Waits for the states and the cable, so that neither has to be polled.
#![forbid(unsafe_code)]

use std::{
    collections::BTreeSet,
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::Path,
};

pub const FOLDER: &str = "/run/y2-live";
pub const CABLES: &str = "/sys/class/udc";

/// What changed since the last look.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct News {
    pub states: BTreeSet<String>,
    pub cable: bool,
    /// Changes may have gone unseen: read everything.
    pub all: bool,
    /// The folder is gone: this watch says nothing more.
    pub lost: bool,
}

pub struct Changes {
    epoll: OwnedFd,
}

impl Changes {
    pub fn watch(_folder: &Path, _cables: &Path) -> io::Result<Changes> {
        todo!()
    }

    pub fn follows_cable(&self) -> bool {
        todo!()
    }

    fn follow(&mut self, _cable: OwnedFd) -> io::Result<()> {
        todo!()
    }

    /// Never waits.
    pub fn take(&mut self) -> News {
        todo!()
    }
}

impl AsFd for Changes {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod changes_tests;
