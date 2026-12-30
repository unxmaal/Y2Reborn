//! Internal Storage full or read-only at the start (y2r-w9fx): the player starts all the same and
//! plays, says once that nothing is saved, and each save is tried again until there is room.
use crate::*;
use std::io::{self, ErrorKind};

/// Nothing is wrong with the file or folder; the storage takes nothing.
fn takes_nothing(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::ReadOnlyFilesystem
    )
}

fn if_it_takes_any(result: io::Result<()>) -> Result<(), String> {
    match result {
        Err(e) if !takes_nothing(e.kind()) => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// A folder of the player's own, closed to others. Without room it may be missing; a link or a file
/// in its place is still refused.
pub(crate) fn secure_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = fs::symlink_metadata(path) {
        if !m.is_dir() || m.file_type().is_symlink() {
            return Err(format!(
                "persistent path is not a real directory: {}",
                path.display()
            ));
        }
    }
    if_it_takes_any(
        fs::create_dir_all(path)
            .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700))),
    )
}

/// The library, in memory if it cannot be written; then whether the storage is read-only, or full.
pub(crate) fn library(
    root: &Path,
    socket: &Path,
    log: &Observer,
) -> Result<(Database, Option<bool>), String> {
    let spare = socket.parent().unwrap_or(Path::new("/run/reborn"));
    let _ = fs::create_dir_all(spare);
    let (db, in_memory) = Database::spawn_or_copy(&root.join("library.db"), spare, log.clone())?;
    let trouble = in_memory.and_then(|_| read_only(try_write(&root.join("state/.room"))));
    Ok((db, trouble))
}

/// As much as SQLite needs to open a library.
fn try_write(file: &Path) -> io::Result<()> {
    let written = fs::write(file, [1; 64 << 10]).and_then(|()| fs::File::open(file)?.sync_all());
    let _ = fs::remove_file(file);
    written
}

fn read_only(written: io::Result<()>) -> Option<bool> {
    let kind = written.err()?.kind();
    takes_nothing(kind).then_some(kind == ErrorKind::ReadOnlyFilesystem)
}

impl Runtime {
    /// Said once, on Home.
    pub(crate) fn say_not_saved(&mut self) -> bool {
        let said = self
            .not_saved
            .is_some_and(|read_only| self.ui.say_not_saved(&self.model, read_only));
        if said {
            self.not_saved = None;
        }
        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(kind: ErrorKind) -> io::Result<()> {
        Err(kind.into())
    }

    #[test]
    fn storage_that_takes_nothing_stops_no_start_and_other_faults_do() {
        for kind in [ErrorKind::StorageFull, ErrorKind::ReadOnlyFilesystem] {
            assert_eq!(if_it_takes_any(failed(kind)), Ok(()));
        }
        assert!(if_it_takes_any(failed(ErrorKind::PermissionDenied)).is_err());
        assert_eq!(read_only(failed(ErrorKind::ReadOnlyFilesystem)), Some(true));
        assert_eq!(read_only(failed(ErrorKind::StorageFull)), Some(false));
        assert_eq!(read_only(Ok(())), None, "only the library is at fault");
    }

    #[test]
    fn a_link_in_a_folder_s_place_is_refused() {
        let root = std::env::temp_dir().join(format!("reborn-unsaved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink("/etc", root.join("state")).unwrap();
        assert!(secure_dir(&root.join("state")).is_err());
        assert!(secure_dir(&root.join("logs")).is_ok());
        fs::remove_dir_all(&root).unwrap();
    }
}
