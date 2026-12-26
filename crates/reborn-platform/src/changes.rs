//! Waits for the states and the cable, so that neither has to be polled.
#![forbid(unsafe_code)]

use rustix::{
    buffer::spare_capacity,
    event::{
        epoll::{self, EventData, EventFlags},
        Timespec,
    },
    fs::inotify::{self, ReadFlags, WatchFlags},
    io::Errno,
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    mem::MaybeUninit,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::Path,
};
pub use y2p_contract::live::{MusicOwner, MusicOwnerState, MUSIC_OWNER};

pub const FOLDER: &str = "/run/y2-live";
pub const CABLES: &str = "/sys/class/udc";

/// How far internal storage's songs are the player's; none when it is not said, or not readably.
pub fn music_owner(folder: &Path) -> Option<MusicOwner> {
    let state = fs::read(folder.join(format!("{MUSIC_OWNER}.json"))).ok()?;
    serde_json::from_slice(&state).ok()
}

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
    inotify: OwnedFd,
    /// A place stays when its cable is let go, so the numbers of the others hold.
    cables: Vec<Option<OwnedFd>>,
    first: bool,
}

impl Changes {
    pub fn watch(folder: &Path, cables: &Path) -> io::Result<Changes> {
        let inotify =
            inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)?;
        inotify::add_watch(
            &inotify,
            folder,
            WatchFlags::MOVED_TO
                | WatchFlags::DELETE_SELF
                | WatchFlags::MOVE_SELF
                | WatchFlags::ONLYDIR,
        )?;
        let epoll = epoll::create(epoll::CreateFlags::CLOEXEC)?;
        epoll::add(&epoll, &inotify, EventData::new_u64(0), EventFlags::IN)?;
        let mut changes = Changes {
            epoll,
            inotify,
            cables: Vec::new(),
            first: true,
        };
        for entry in fs::read_dir(cables).into_iter().flatten().flatten() {
            // A cable that cannot be opened or waited for is left to polling.
            if let Ok(state) = File::open(entry.path().join("state")) {
                let _ = changes.follow(state.into());
            }
        }
        Ok(changes)
    }

    pub fn follows_cable(&self) -> bool {
        self.cables.iter().any(Option::is_some)
    }

    fn follow(&mut self, cable: OwnedFd) -> io::Result<()> {
        let data = EventData::new_u64(self.cables.len() as u64 + 1);
        epoll::add(&self.epoll, &cable, data, EventFlags::PRI)?;
        // The first read may fail: only one after a notice says that the file is gone.
        let _ = read_from_start(&cable);
        self.cables.push(Some(cable));
        Ok(())
    }

    /// Never waits.
    pub fn take(&mut self) -> News {
        let mut news = News {
            all: std::mem::take(&mut self.first),
            ..News::default()
        };
        self.take_cables(&mut news);
        self.take_states(&mut news);
        news
    }

    fn take_cables(&mut self, news: &mut News) {
        let mut events = Vec::with_capacity(self.cables.len() + 1);
        let now = Timespec::default();
        if epoll::wait(&self.epoll, spare_capacity(&mut events), Some(&now)).is_err() {
            news.all = true;
        }
        for event in events {
            let number = event.data.u64() as usize;
            if let Some(place) = number.checked_sub(1).and_then(|n| self.cables.get_mut(n)) {
                // Closing it also takes it out of the epoll, or it would end every wait.
                if place
                    .as_ref()
                    .is_some_and(|cable| read_from_start(cable).is_err())
                {
                    *place = None;
                }
                news.cable = true;
            }
        }
    }

    fn take_states(&self, news: &mut News) {
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.inotify, &mut buffer);
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => return,
                Err(_) => {
                    news.lost = true;
                    return;
                }
            };
            let flags = event.events();
            news.all |= flags.contains(ReadFlags::QUEUE_OVERFLOW);
            news.lost |= flags
                .intersects(ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF | ReadFlags::IGNORED);
            let name = event.file_name().and_then(|name| name.to_str().ok());
            if let Some(state) = name.and_then(|name| name.strip_suffix(".json")) {
                if !state.starts_with('.') {
                    news.states.insert(state.to_owned());
                }
            }
        }
    }
}

/// The kernel reports a `state` again only after it was read from the start.
fn read_from_start(cable: &OwnedFd) -> rustix::io::Result<()> {
    rustix::io::pread(cable, &mut [0; 64], 0).map(drop)
}

impl AsFd for Changes {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod changes_tests;

#[cfg(test)]
#[path = "changes_gone_tests.rs"]
mod changes_gone_tests;
