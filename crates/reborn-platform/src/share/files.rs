//! What Wi-Fi Share may touch: paths inside a storage's music folder, and nothing reached through a
//! link or a name that starts with a dot.
use serde::Serialize;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub time: i64,
}

fn refused(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, what.to_owned())
}

/// A name that may be on the card already: one path component, nothing hidden.
fn visible(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.starts_with('.') && !name.contains(['/', '\0'])
}

/// A file or folder name a listener may give.
pub fn name_ok(name: &str) -> bool {
    visible(name) && !name.contains('\\') && name.trim() == name
}

/// `relative` ("/Albums/One") inside `root`, or a refusal: no `..`, no hidden names, and no link
/// anywhere on the way (the part that exists is walked; a link could lead out of the storage).
pub fn resolve(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let mut path = root.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        if !visible(part) {
            return Err(refused("name"));
        }
        path.push(part);
        match path.symlink_metadata() {
            Ok(info) if info.file_type().is_symlink() => return Err(refused("link")),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if !name_ok(part) {
                    return Err(refused("name"));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(path)
}

/// A folder's visible entries, folders first, then by name without regard to case.
pub fn list(folder: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = vec![];
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(info) = entry.path().symlink_metadata() else {
            continue;
        };
        if !visible(&name) || !(info.is_dir() || info.is_file()) {
            continue;
        }
        entries.push(Entry {
            name,
            folder: info.is_dir(),
            size: if info.is_dir() { 0 } else { info.len() },
            time: info.mtime(),
        });
    }
    entries.sort_by_key(|e| (!e.folder, e.name.to_lowercase()));
    Ok(entries)
}

/// Free and total bytes of the file system holding `path` (asked of `df`: no call of our own into
/// the C library for one number).
pub fn space(path: &Path) -> (u64, u64) {
    let output = std::process::Command::new("df")
        .arg("-k")
        .arg(path)
        .output();
    let text = output.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let row = text.as_ref().ok().and_then(|t| t.lines().last());
    // "Filesystem 1K-blocks Used Available Use% Mounted on": from the right, so a long device name
    // on a line of its own does not shift the columns.
    let numbers: Vec<u64> = row
        .map(|r| {
            r.split_whitespace()
                .rev()
                .filter_map(|f| f.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    match numbers[..] {
        [available, _used, total, ..] => (available * 1024, total * 1024),
        _ => (0, 0),
    }
}

/// Rename, also where only the case changes: a card that ignores case takes that for the same name.
pub fn rename(path: &Path, target: &Path) -> io::Result<()> {
    let Ok(there) = target.symlink_metadata() else {
        return fs::rename(path, target);
    };
    let own = path.symlink_metadata()?;
    if path == target
        || (own.dev(), own.ino()) != (there.dev(), there.ino())
        || own.nlink() > 1 && own.is_file()
    {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    // Not a hidden name: a power cut in between must not make an album disappear.
    let between = (1..100).map(|n| path.with_file_name(format!("Renaming {n}")));
    let between = between.into_iter().find(|p| p.symlink_metadata().is_err());
    let between = between.ok_or(io::ErrorKind::AlreadyExists)?;
    fs::rename(path, &between)?;
    fs::rename(&between, target).inspect_err(|_| {
        let _ = fs::rename(&between, path);
    })
}

/// Delete a file, or a folder with everything in it, until `stop`. Links are removed, never followed.
pub fn delete(path: &Path, stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    if !path.symlink_metadata()?.is_dir() {
        return fs::remove_file(path);
    }
    for entry in fs::read_dir(path)? {
        delete(&entry?.path(), stop)?;
    }
    fs::remove_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_storage() {
        let root = std::env::temp_dir().join(format!("share-paths-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Albums/One")).unwrap();
        fs::write(root.join("Albums/One/a.flac"), b"abc").unwrap();
        fs::write(root.join(".hidden"), b"x").unwrap();
        std::os::unix::fs::symlink("/etc", root.join("Albums/out")).unwrap();
        assert_eq!(
            resolve(&root, "/Albums/One").unwrap(),
            root.join("Albums/One")
        );
        assert_eq!(resolve(&root, "").unwrap(), root);
        // A new name is fine; what must not work does not.
        assert!(resolve(&root, "/Albums/New Folder/b.mp3").is_ok());
        for bad in [
            "/../etc",
            "/Albums/../../etc",
            "/.hidden",
            "/Albums/out/passwd",
            "/a\\b",
        ] {
            assert!(resolve(&root, bad).is_err(), "{bad}");
        }
        let names: Vec<String> = list(&root).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Albums"]);
        let inside = list(&root.join("Albums")).unwrap();
        // The link is not listed; the folder is, with no size of its own.
        assert_eq!(inside.len(), 1);
        assert!(inside[0].folder && inside[0].size == 0);
        assert!(space(&root).1 > 0);
        delete(&root.join("Albums"), &AtomicBool::new(false)).unwrap();
        assert!(fs::metadata("/etc").is_ok() && !root.join("Albums").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
