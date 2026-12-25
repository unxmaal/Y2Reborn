use super::*;
use std::fs;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("reborn-live-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("live")).unwrap();
        fs::create_dir_all(path.join("udc")).unwrap();
        Dir(path)
    }

    fn folder(&self) -> PathBuf {
        self.0.join("live")
    }

    fn start(&self, now: Instant) -> Live {
        Live::new(self.folder(), self.0.join("udc"), now)
    }

    fn publish(&self, state: &str) {
        let temporary = self.folder().join(".new.tmp");
        fs::write(&temporary, b"{}").unwrap();
        fs::rename(temporary, self.folder().join(format!("{state}.json"))).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BOTH: Due = Due {
    shutdown: true,
    usb: true,
};
const NONE: Due = Due {
    shutdown: false,
    usb: false,
};
const SHUTDOWN: Due = Due {
    shutdown: true,
    usb: false,
};
const USB: Due = Due {
    shutdown: false,
    usb: true,
};

fn after(start: Instant, millis: u64) -> Instant {
    start + Duration::from_millis(millis)
}

#[test]
fn unwatched_it_looks_as_often_as_before() {
    let dir = Dir::new("unwatched");
    fs::remove_dir(dir.folder()).unwrap();
    let start = Instant::now();
    let mut live = dir.start(start);
    assert_eq!(live.due(start, false), BOTH);
    assert!(!live.watched() && live.fd().is_none());
    assert_eq!(live.due(start, false), NONE);
    assert_eq!(live.due(after(start, 249), false), NONE);
    assert_eq!(live.due(after(start, 250), false), SHUTDOWN);
    assert_eq!(live.due(after(start, 499), false), NONE);
    assert_eq!(live.due(after(start, 500), false), BOTH);
    // Dark: the cable once a second.
    assert_eq!(live.due(after(start, 1499), true), SHUTDOWN);
    assert_eq!(live.due(after(start, 1500), true), USB);
    // The screen lights: what is overdue at the lit rate is due at once.
    assert_eq!(live.due(after(start, 2100), true), SHUTDOWN);
    assert_eq!(live.due(after(start, 2100), false), USB);
}

#[test]
fn watched_it_looks_every_five_seconds() {
    let dir = Dir::new("watched");
    let start = Instant::now();
    let mut live = dir.start(start);
    live.assume_cable();
    assert_eq!(live.due(start, false), BOTH);
    assert!(live.watched() && live.fd().is_some());
    assert_eq!(live.due(start, false), NONE);
    assert_eq!(live.due(after(start, 4999), false), NONE);
    assert_eq!(live.due(after(start, 4999), true), NONE);
    assert_eq!(live.due(after(start, 5000), true), BOTH);
    assert_eq!(live.due(after(start, 9999), false), NONE);
    assert_eq!(live.due(after(start, 10_000), false), BOTH);
}

#[test]
fn a_state_is_looked_at_at_once() {
    let dir = Dir::new("state");
    let start = Instant::now();
    let mut live = dir.start(start);
    live.assume_cable();
    assert_eq!(live.due(start, false), BOTH);
    dir.publish("shutdown");
    assert_eq!(live.due(after(start, 1000), false), SHUTDOWN);
    assert_eq!(live.due(after(start, 1000), false), NONE);
    dir.publish("usb");
    assert_eq!(live.due(after(start, 2000), true), USB);
    dir.publish("other");
    assert_eq!(live.due(after(start, 3000), false), NONE);
    // A slow look takes both; the five seconds count from the first.
    assert_eq!(live.due(after(start, 6000), false), BOTH);
    assert_eq!(live.due(after(start, 7000), false), NONE);
}

#[test]
fn after_a_loss_everything_is_looked_at() {
    let dir = Dir::new("loss");
    let start = Instant::now();
    let mut live = dir.start(start);
    live.assume_cable();
    assert_eq!(live.due(start, false), BOTH);
    fs::remove_dir(dir.folder()).unwrap();
    let lost = after(start, 100);
    assert_eq!(live.due(lost, false), BOTH);
    assert!(!live.watched() && live.fd().is_none());
    assert_eq!(live.due(after(lost, 250), false), SHUTDOWN);
    assert_eq!(live.due(after(lost, 500), false), BOTH);
    // No folder at the first new try: the next one is 30 s later.
    assert_eq!(live.due(after(lost, 30_000), false), BOTH);
    assert!(!live.watched());
    fs::create_dir(dir.folder()).unwrap();
    assert_eq!(live.due(after(lost, 59_999), false), BOTH);
    assert!(!live.watched() && live.fd().is_none());
    assert_eq!(live.due(after(lost, 60_000), false), BOTH);
    assert!(live.watched() && live.fd().is_some());
    assert_eq!(live.due(after(lost, 60_000), false), NONE);
    assert_eq!(live.due(after(lost, 60_500), false), NONE);

    // A folder that was not there at the start is found the same way.
    let late = Dir::new("late");
    fs::remove_dir(late.folder()).unwrap();
    let mut live = late.start(start);
    live.assume_cable();
    assert_eq!(live.due(start, false), BOTH);
    fs::create_dir(late.folder()).unwrap();
    assert_eq!(live.due(after(start, 29_999), false), BOTH);
    assert!(!live.watched());
    assert_eq!(live.due(after(start, 30_000), false), BOTH);
    assert!(live.watched());
}

#[test]
fn a_cable_that_cannot_be_waited_for_is_polled() {
    let dir = Dir::new("plain");
    fs::create_dir(dir.0.join("udc/musb")).unwrap();
    fs::write(dir.0.join("udc/musb/state"), b"configured\n").unwrap();
    let start = Instant::now();
    let mut live = dir.start(start);
    assert_eq!(live.due(start, false), BOTH);
    assert!(!live.watched() && live.fd().is_some());
    assert_eq!(live.due(after(start, 499), false), NONE);
    assert_eq!(live.due(after(start, 500), false), USB);
    assert_eq!(live.due(after(start, 1499), true), NONE);
    assert_eq!(live.due(after(start, 1500), true), USB);
    assert_eq!(live.due(after(start, 4999), false), USB);
    assert_eq!(live.due(after(start, 5000), false), SHUTDOWN);
    dir.publish("shutdown");
    assert_eq!(live.due(after(start, 5100), false), SHUTDOWN);
}
