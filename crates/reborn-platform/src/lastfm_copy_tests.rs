//! The app's key comes from the player's copy, then from the image.
use super::*;

const COPIED: &str = "run/y2/lastfm-api.json";
const IMAGE: &str = "usr/share/reborn/lastfm-api.json";
// Made up.
const KEY: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
const OTHER: &str = "00112233445566778899aabbccddeeff";
const SECRET: &str = "13579bdf02468ace13579bdf02468ace";

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lastfm-copy-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for path in [COPIED, IMAGE] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    }
    root
}

fn record(key: &str) -> String {
    format!(r#"{{"api_key":"{key}","shared_secret":"{SECRET}"}}"#)
}

fn key(root: &Path) -> Option<String> {
    app_credentials_under(root).map(|c| c.api_key)
}

#[test]
fn the_copy_is_read_first() {
    let root = root("first");
    fs::write(root.join(COPIED), record(KEY)).unwrap();
    fs::write(root.join(IMAGE), record(OTHER)).unwrap();
    assert_eq!(key(&root).as_deref(), Some(KEY));
    fs::remove_file(root.join(IMAGE)).unwrap();
    assert_eq!(key(&root).as_deref(), Some(KEY));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn without_a_copy_the_old_place_is_read() {
    let root = root("old");
    fs::write(root.join(COPIED), record(KEY)).unwrap();
    fs::write(root.join(IMAGE), record(OTHER)).unwrap();
    assert_eq!(key(&root).as_deref(), Some(KEY));
    fs::remove_file(root.join(COPIED)).unwrap();
    assert_eq!(key(&root).as_deref(), Some(OTHER));
    fs::remove_file(root.join(IMAGE)).unwrap();
    assert_eq!(key(&root), None);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_broken_copy_leaves_the_old_place_and_a_link_is_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = root("broken");
    let copy = root.join(COPIED);
    fs::write(root.join(IMAGE), record(OTHER)).unwrap();
    for broken in ["", &record(KEY)[..40], &record("short")] {
        fs::write(&copy, broken).unwrap();
        assert_eq!(key(&root).as_deref(), Some(OTHER), "{} bytes", broken.len());
    }
    fs::write(&copy, record(KEY)).unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o0)).unwrap();
    // Root opens it all the same.
    if fs::read(&copy).is_err() {
        assert_eq!(key(&root).as_deref(), Some(OTHER), "not readable");
    }
    fs::remove_file(&copy).unwrap();
    symlink(root.join("target"), &copy).unwrap();
    assert_eq!(key(&root).as_deref(), Some(OTHER), "a link to nothing");
    fs::write(root.join("target"), record(KEY)).unwrap();
    assert_eq!(key(&root).as_deref(), Some(KEY), "a link to a record");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_copied_key_and_secret_show_in_no_debug_or_error_text() {
    let root = root("secret");
    fs::write(root.join(COPIED), record(KEY)).unwrap();
    let mut client = Client::new(app_credentials_under(&root).expect("the copy"));
    let mut texts = vec![format!("{:?} {client:?}", client.credentials)];
    client.curl = root.join("no-curl").display().to_string();
    let error = client.token().unwrap_err();
    texts.push(format!("{error:?} {}", error.message()));
    for text in texts {
        assert!(!text.contains(KEY) && !text.contains(SECRET));
    }
    fs::remove_dir_all(root).unwrap();
}
