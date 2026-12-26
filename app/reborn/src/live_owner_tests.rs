//! What is read of the music's owner, when, and which scans follow from it.
use super::*;
use std::{fs, path::Path};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("reborn-owner-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Dir(path)
    }

    fn write(&self, name: &str, text: &str) {
        let temporary = self.0.join(".new.tmp");
        fs::write(&temporary, text).unwrap();
        fs::rename(temporary, self.0.join(name)).unwrap();
    }

    fn say(&self, state: &str, began: u32, changed: u64) {
        let text = format!(r#"{{"state":"{state}","boottime_s":{began}.5,"changed":{changed}}}"#);
        self.write("music-owner.json", &text);
    }

    /// An owner whose first scan began with `state`.
    fn scanned(&self, state: &str, changed: u64) -> Owner {
        self.say(state, 10, changed);
        let mut owner = Owner::new(self.0.clone());
        owner.begun(1, 20.);
        owner
    }

    fn live(&self, now: Instant) -> Live {
        Live::new(self.0.clone(), Path::new("/nonexistent").into(), now)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn running_for_more_than_15_minutes_counts_as_incomplete() {
    let dir = Dir::new("stale");
    dir.say("Running", 100, 3);
    let mut owner = Owner::new(dir.0.clone());
    assert!(owner.holds(101.) && owner.holds(1000.));
    assert!(!owner.asks(1000.));
    assert!(!owner.holds(1001.) && owner.asks(1001.));
    owner.begun(1, 1001.);
    owner.read();
    // One scan for this repair, however long it still runs.
    assert!(!owner.holds(1002.) && !owner.asks(9000.));
    dir.say("Ready", 100, 3);
    owner.read();
    assert!(!owner.asks(9001.), "nothing changed after all");
    dir.say("Running", 9100, 3);
    owner.read();
    assert!(owner.holds(9101.), "the next repair is waited for again");
    assert!(owner.asks(10_001.), "and given up by itself");
}

#[test]
fn an_end_asks_for_a_scan_only_with_another_number() {
    for end in ["Ready", "Incomplete"] {
        let dir = Dir::new(end);
        let mut owner = dir.scanned("Ready", 5);
        assert!(!owner.asks(21.));
        dir.say("Running", 30, 5);
        owner.read();
        assert!(owner.holds(31.) && !owner.asks(31.), "{end}");
        dir.say(end, 30, 5);
        owner.read();
        assert!(!owner.holds(32.) && !owner.asks(32.), "{end}, the same");
        for (scans, other) in [(2, 6), (3, 2)] {
            dir.say(end, 40, other);
            owner.read();
            assert!(owner.asks(41.), "{end}, {other}");
            owner.begun(scans, 41.);
            assert!(!owner.asks(42.), "{end}, {other}: once");
        }
    }
}

#[test]
fn two_ends_between_two_looks_ask_for_one_scan() {
    let dir = Dir::new("two-ends");
    let mut owner = dir.scanned("Ready", 0);
    dir.say("Ready", 30, 4);
    dir.say("Incomplete", 40, 9);
    owner.read();
    assert!(owner.asks(41.));
    owner.begun(2, 41.);
    owner.read();
    assert!(!owner.asks(42.));
}

#[test]
fn a_scan_that_began_before_the_end_does_not_count_for_it() {
    let dir = Dir::new("before");
    let mut owner = dir.scanned("Ready", 0);
    dir.say("Ready", 30, 4);
    // The scan began with what was read before.
    owner.begun(2, 31.);
    owner.read();
    assert!(owner.asks(32.));
}

#[test]
fn a_state_that_cannot_be_read_holds_nothing_and_forgets_nothing() {
    let dir = Dir::new("damaged");
    let broken = [
        "",
        r#"{"state":"Running","boottime_s":1"#,
        r#"{"state":"Paused","boottime_s":1,"changed":7}"#,
        r#"{"state":"Running"}"#,
        "[]",
    ];
    for text in broken {
        let mut owner = dir.scanned("Ready", 5);
        assert!(owner.known());
        dir.write("music-owner.json", text);
        owner.read();
        assert!(!owner.known(), "{text}");
        assert!(!owner.holds(2.) && !owner.asks(2.), "{text}");
        owner.begun(2, 2.);
        dir.say("Ready", 50, 5);
        owner.read();
        assert!(!owner.asks(51.), "{text}");
        dir.say("Ready", 60, 6);
        owner.read();
        assert!(owner.asks(61.), "{text}");
    }
    // A later version's additions do no harm.
    dir.write(
        "music-owner.json",
        r#"{"state":"Running","boottime_s":1,"changed":7,"files":3}"#,
    );
    assert!(Owner::new(dir.0.clone()).holds(2.));
    // A beginning that is still to come would be waited for too long.
    dir.say("Running", 5000, 0);
    assert!(!Owner::new(dir.0.clone()).holds(2.));
    // None yet, then the first repair.
    fs::remove_file(dir.0.join("music-owner.json")).unwrap();
    let mut owner = Owner::new(dir.0.clone());
    assert!(!owner.known() && !owner.holds(2.) && !owner.asks(2.));
    owner.begun(1, 2.);
    dir.say("Ready", 3, 5000);
    owner.read();
    assert!(owner.asks(4.));
}

#[test]
fn the_owner_is_read_when_it_changes_and_not_with_the_slow_looks() {
    let dir = Dir::new("looks");
    let start = Instant::now();
    let after = |s| start + Duration::from_secs(s);
    let mut live = dir.live(start);
    live.assume_cable();
    live.due(start, true);
    assert!(live.take_owner(), "a new watch reads everything");
    assert!(!live.take_owner(), "once");
    for seconds in 1..120 {
        live.due(after(seconds), seconds % 2 == 0);
        assert!(!live.take_owner(), "{seconds}");
    }
    dir.write("usb.json", "{}");
    live.due(after(121), true);
    assert!(!live.take_owner());
    dir.say("Ready", 1, 0);
    live.due(after(122), true);
    live.due(after(122), true);
    assert!(live.take_owner(), "kept until it is asked for");
}

#[test]
fn unwatched_the_owner_is_read_when_the_watch_is_tried_again() {
    let start = Instant::now();
    let nowhere = PathBuf::from("/nonexistent");
    let mut live = Live::new(nowhere.clone(), nowhere, start);
    let read: Vec<u64> = (0..=65)
        .filter(|s| {
            live.due(start + Duration::from_secs(*s), true);
            live.take_owner()
        })
        .collect();
    assert_eq!(read, [30, 60]);
}
