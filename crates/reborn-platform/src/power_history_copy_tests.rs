//! The power history comes whole from the player's copies, or whole from Y2DATA.
use super::*;
use serde_json::json;
use std::path::PathBuf;

const COPIED: &str = "run/y2/history";
const OLD: &str = "data/system/platform";

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("history-copy-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for path in [COPIED, OLD] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    root
}

fn put_boot(root: &Path, folder: &str) {
    let boot = json!({"schema":1,"boot_id":"now","previous_boot_id":"before"});
    fs::write(root.join(folder).join("boot.json"), boot.to_string()).unwrap();
}

/// This start slept `asleep` seconds, the one before ten more.
fn put(root: &Path, folder: &str, asleep: u64) {
    put_boot(root, folder);
    for (name, id, asleep) in [
        ("energy.json", "now", asleep),
        ("energy.previous.json", "before", asleep + 10),
    ] {
        let record = json!({"schema":1,"boot_id":id,"seconds":{"asleep":asleep}});
        fs::write(root.join(folder).join(name), record.to_string()).unwrap();
    }
}

fn asleep(root: &Path) -> (Option<u64>, Option<u64>) {
    let history = read_under(root);
    (
        history.current.map(|run| run.asleep),
        history.previous.map(|run| run.asleep),
    )
}

#[test]
fn the_copy_is_read_first() {
    let root = root("first");
    put(&root, COPIED, 100);
    put(&root, OLD, 500);
    assert_eq!(asleep(&root), (Some(100), Some(110)));
    // Never one file from here and one from there.
    fs::remove_file(root.join(COPIED).join("energy.json")).unwrap();
    assert_eq!(asleep(&root), (None, Some(110)));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn without_a_copy_the_old_place_is_read() {
    let root = root("old");
    put(&root, COPIED, 100);
    put(&root, OLD, 500);
    assert_eq!(asleep(&root), (Some(100), Some(110)));
    // The two others alone do not count.
    fs::remove_file(root.join(COPIED).join("boot.json")).unwrap();
    assert_eq!(asleep(&root), (Some(500), Some(510)));
    fs::remove_dir_all(root.join(COPIED)).unwrap();
    assert_eq!(asleep(&root), (Some(500), Some(510)));
    fs::remove_dir_all(root).unwrap();
}

/// Before the power daemon's first write, energy.json is still the start before.
#[test]
fn a_history_copy_of_an_older_start_is_not_shown_as_this_one() {
    let root = root("older");
    for folder in [COPIED, OLD] {
        put_boot(&root, folder);
        for (name, id) in [("energy.json", "before"), ("energy.previous.json", "older")] {
            let record = json!({"schema":1,"boot_id":id,"seconds":{"asleep":70}});
            fs::write(root.join(folder).join(name), record.to_string()).unwrap();
        }
    }
    assert_eq!(asleep(&root), (None, Some(70)));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_broken_copy_shows_no_run_and_a_link_is_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = root("broken");
    put(&root, OLD, 500);
    for broken in ["", "{\"boot_id\":\"no"] {
        put(&root, COPIED, 100);
        fs::write(root.join(COPIED).join("energy.json"), broken).unwrap();
        assert_eq!(asleep(&root), (None, Some(110)), "{broken:?}");
        fs::write(root.join(COPIED).join("boot.json"), broken).unwrap();
        assert_eq!(asleep(&root), (None, None), "{broken:?}");
    }
    put(&root, COPIED, 100);
    let boot = root.join(COPIED).join("boot.json");
    fs::set_permissions(&boot, fs::Permissions::from_mode(0o0)).unwrap();
    // Root opens it all the same.
    if fs::read(&boot).is_err() {
        assert_eq!(asleep(&root), (None, None), "not readable");
    }
    fs::remove_file(&boot).unwrap();
    symlink(root.join("target"), &boot).unwrap();
    assert_eq!(asleep(&root), (Some(500), Some(510)), "a link to nothing");
    fs::copy(root.join(OLD).join("boot.json"), root.join("target")).unwrap();
    assert_eq!(asleep(&root), (Some(100), Some(110)), "a link to a record");
    fs::remove_dir_all(root).unwrap();
}
