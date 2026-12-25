//! When the next slow look is due, and that the two slow looks stay together.
use super::*;
use std::fs;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("reborn-late-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("live")).unwrap();
        fs::create_dir_all(path.join("udc")).unwrap();
        Dir(path)
    }

    fn start(&self, now: Instant) -> Live {
        Live::new(self.0.join("live"), self.0.join("udc"), now)
    }

    fn publish(&self, state: &str) {
        let temporary = self.0.join("live/.new.tmp");
        fs::write(&temporary, b"{}").unwrap();
        fs::rename(temporary, self.0.join(format!("live/{state}.json"))).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn after(start: Instant, millis: u64) -> Instant {
    start + Duration::from_millis(millis)
}

#[test]
fn the_next_look_is_never_more_than_five_seconds_after_the_last() {
    let dir = Dir::new("next");
    let start = Instant::now();
    let mut live = dir.start(start);
    live.assume_cable();
    live.due(start, false);
    let left = live.next_look(after(start, 4900)).unwrap();
    assert!(left <= Duration::from_millis(100), "{left:?}");
    assert_eq!(live.next_look(after(start, 6000)), Some(Duration::ZERO));
}

#[test]
fn the_two_slow_looks_come_together() {
    let dir = Dir::new("together");
    let start = Instant::now();
    let mut live = dir.start(start);
    live.assume_cable();
    live.due(start, false);
    dir.publish("usb");
    let usb = Due {
        shutdown: false,
        usb: true,
    };
    assert_eq!(live.due(after(start, 2000), false), usb);
    // The shutdown's look is the first one due.
    let left = live.next_look(after(start, 2000));
    assert_eq!(left, Some(Duration::from_secs(3)));
    let both = Due {
        shutdown: true,
        usb: true,
    };
    assert_eq!(live.due(after(start, 5000), false), both);
    let left = live.next_look(after(start, 5000));
    assert_eq!(left, Some(Duration::from_secs(5)));
}

#[test]
fn not_watched_there_is_no_next_look() {
    let dir = Dir::new("unwatched");
    let start = Instant::now();
    // The folder is watched, the cable is not.
    let mut live = dir.start(start);
    live.due(start, false);
    assert!(live.fd().is_some());
    assert_eq!(live.next_look(start), None);
    fs::remove_dir(dir.0.join("live")).unwrap();
    live.assume_cable();
    live.due(after(start, 100), false);
    assert_eq!(live.next_look(after(start, 100)), None);
}
