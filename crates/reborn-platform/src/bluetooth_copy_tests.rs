//! Bluetooth's switch comes from the player's copy, then from Y2DATA.
use super::*;
use std::fs;

const COPIED: &str = "run/y2/bluetooth-enabled";
const OWNER: &str = "data/bluetooth/enabled";

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("bluetooth-copy-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for path in [COPIED, OWNER] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    }
    root
}

fn put(root: &Path, path: &str, text: &str) {
    fs::write(root.join(path), text).unwrap();
}

#[test]
fn the_copy_is_read_first() {
    let root = root("first");
    for (copy, old, on) in [("1\n", "0\n", true), ("0\n", "1\n", false)] {
        put(&root, COPIED, copy);
        put(&root, OWNER, old);
        assert_eq!(enabled_under(&root), on);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn without_a_copy_the_old_place_is_read() {
    let root = root("old");
    put(&root, COPIED, "0\n");
    put(&root, OWNER, "1\n");
    assert!(!enabled_under(&root));
    fs::remove_file(root.join(COPIED)).unwrap();
    assert!(enabled_under(&root));
    put(&root, OWNER, "0\n");
    assert!(!enabled_under(&root));
    fs::remove_file(root.join(OWNER)).unwrap();
    assert!(!enabled_under(&root));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_broken_copy_leaves_the_old_place_and_a_link_is_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = root("broken");
    let copy = root.join(COPIED);
    put(&root, OWNER, "1\n");
    for broken in ["", "\n", "on"] {
        put(&root, COPIED, broken);
        assert!(enabled_under(&root), "{broken:?}");
    }
    // Only the line's end cut off.
    put(&root, COPIED, "0");
    assert!(!enabled_under(&root));
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o0)).unwrap();
    // Root opens it all the same.
    if fs::read(&copy).is_err() {
        assert!(enabled_under(&root), "not readable");
    }
    fs::remove_file(&copy).unwrap();
    symlink(root.join("target"), &copy).unwrap();
    assert!(enabled_under(&root), "a link to nothing");
    put(&root, "target", "0\n");
    assert!(!enabled_under(&root), "a link to a switch");
    fs::remove_dir_all(root).unwrap();
}
