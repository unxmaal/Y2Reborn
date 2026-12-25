use super::*;
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::PathBuf,
};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path =
            std::env::temp_dir().join(format!("reborn-changes-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("live")).unwrap();
        fs::create_dir_all(path.join("udc")).unwrap();
        Dir(path)
    }

    fn live(&self) -> PathBuf {
        self.0.join("live")
    }

    fn watch(&self) -> Changes {
        Changes::watch(&self.live(), &self.0.join("udc")).unwrap()
    }

    /// As a writer does it: a temporary name, then a rename.
    fn rename_in(&self, name: &str) {
        let temporary = self.live().join(".new.tmp");
        fs::write(&temporary, b"{}").unwrap();
        fs::rename(temporary, self.live().join(name)).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ready_within(changes: &Changes, millis: i64) -> bool {
    let timeout = Timespec {
        tv_sec: millis / 1000,
        tv_nsec: (millis % 1000) * 1_000_000,
    };
    let mut fds = [PollFd::new(changes, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).unwrap() == 1
}

fn names(news: &News) -> Vec<&str> {
    news.states.iter().map(String::as_str).collect()
}

#[test]
fn a_new_state_wakes_the_wait_and_is_named_once() {
    let dir = Dir::new("named");
    let mut changes = dir.watch();
    changes.take();
    assert!(!ready_within(&changes, 0));
    dir.rename_in("usb.json");
    dir.rename_in("shutdown.json");
    dir.rename_in("usb.json");
    assert!(ready_within(&changes, 1000));
    let news = changes.take();
    assert_eq!(names(&news), ["shutdown", "usb"]);
    assert!(!news.all && !news.lost && !news.cable);
    assert!(!ready_within(&changes, 0));
    assert_eq!(changes.take(), News::default());
}

#[test]
fn a_state_published_before_the_first_take_is_not_lost() {
    let dir = Dir::new("early");
    let mut changes = dir.watch();
    dir.rename_in("usb.json");
    assert!(changes.take().all);
    assert!(!changes.take().all);
}

#[test]
fn a_file_that_is_still_being_written_is_no_state() {
    let dir = Dir::new("writing");
    let mut changes = dir.watch();
    changes.take();
    fs::write(dir.live().join(".usb.tmp"), b"{").unwrap();
    fs::write(dir.live().join("usb.json"), b"{").unwrap();
    assert!(!ready_within(&changes, 100));
    assert_eq!(changes.take(), News::default());
    dir.rename_in(".usb.json");
    dir.rename_in("usb.txt");
    assert_eq!(changes.take(), News::default());
}

#[test]
fn too_many_changes_mean_read_everything() {
    let dir = Dir::new("overflow");
    let mut changes = dir.watch();
    changes.take();
    let limit: usize = fs::read_to_string("/proc/sys/fs/inotify/max_queued_events")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    for n in 0..limit + 10 {
        dir.rename_in(["usb.json", "shutdown.json"][n % 2]);
    }
    let news = changes.take();
    assert!(news.all);
    assert!(!news.lost);
}

#[test]
fn a_folder_that_goes_away_is_said() {
    let removed = Dir::new("removed");
    let mut changes = removed.watch();
    changes.take();
    fs::remove_dir(removed.live()).unwrap();
    assert!(ready_within(&changes, 1000));
    assert!(changes.take().lost);

    let renamed = Dir::new("renamed");
    let mut changes = renamed.watch();
    changes.take();
    fs::rename(renamed.live(), renamed.0.join("elsewhere")).unwrap();
    assert!(ready_within(&changes, 1000));
    assert!(changes.take().lost);
}

#[test]
fn without_the_folder_there_is_nothing_to_watch() {
    let dir = Dir::new("missing");
    fs::remove_dir(dir.live()).unwrap();
    assert!(Changes::watch(&dir.live(), &dir.0.join("udc")).is_err());
    fs::write(dir.live(), b"").unwrap();
    assert!(Changes::watch(&dir.live(), &dir.0.join("udc")).is_err());
}

#[test]
fn a_cable_that_cannot_be_waited_for_is_left_to_polling() {
    let dir = Dir::new("plain");
    fs::create_dir(dir.0.join("udc/musb")).unwrap();
    fs::write(dir.0.join("udc/musb/state"), b"configured\n").unwrap();
    let changes = dir.watch();
    assert!(!changes.follows_cable());
}

#[test]
fn a_cable_that_changes_wakes_the_wait() {
    let dir = Dir::new("cable");
    let mut changes = dir.watch();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (cable, _) = listener.accept().unwrap();
    changes.follow(cable.into()).unwrap();
    assert!(changes.follows_cable());
    assert!(!changes.take().cable);
    assert!(!ready_within(&changes, 0));
    rustix::net::send(&other, b"!", rustix::net::SendFlags::OOB).unwrap();
    assert!(ready_within(&changes, 1000));
    assert!(changes.take().cable);
}
