use super::*;
use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    net::{send, SendFlags},
};
use std::net::{TcpListener, TcpStream};

fn ready_within(changes: &Changes, millis: i64) -> bool {
    let timeout = Timespec {
        tv_sec: millis / 1000,
        tv_nsec: (millis % 1000) * 1_000_000,
    };
    let mut fds = [PollFd::new(changes, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).unwrap() == 1
}

#[test]
fn a_cable_that_cannot_be_read_again_is_let_go() {
    let dir = std::env::temp_dir().join(format!("reborn-changes-{}-gone", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut changes = Changes::watch(&dir, &dir.join("udc")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (cable, _) = listener.accept().unwrap();
    changes.follow(cable.into()).unwrap();
    changes.take();
    send(&other, b"!", SendFlags::OOB).unwrap();
    assert!(ready_within(&changes, 1000));
    assert!(changes.take().cable);
    assert!(!changes.follows_cable());
    // The other end may already know that this one is closed.
    let _ = send(&other, b"?", SendFlags::OOB);
    assert!(!ready_within(&changes, 100));
    fs::remove_dir_all(dir).unwrap();
}
