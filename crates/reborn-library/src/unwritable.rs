//! The library when Internal Storage is full or read-only (y2r-w9fx): SQLite does not even open it
//! then, so the player works on a copy in memory. The file stays as it is for the next start.
use super::*;

/// Why the library is in memory.
pub type InMemory = Option<String>;

impl Database {
    /// Like `spawn`, but a library that cannot be written is copied into `spare`, a folder in
    /// memory; without room for the copy it begins empty there and is filled by the scan.
    pub fn spawn_or_copy(
        path: &Path,
        spare: &Path,
        log: Observer,
    ) -> Result<(Self, InMemory), String> {
        let copy = spare.join("library.db");
        // Of a player that ended before this one.
        remove(&copy);
        let reason = match open_library(path, &log).and_then(writable) {
            Ok(connection) => return Ok((Self::serve(connection, log)?, None)),
            Err(future @ OpenFailure::FutureSchema(_)) => return Err(open_message(future)),
            Err(error) => open_message(error),
        };
        let copied = copy_to(path, &copy).map_err(|e| e.to_string());
        let opened = copied
            .clone()
            .and_then(|()| open_library(&copy, &log).map_err(open_message));
        let connection = match opened {
            Ok(connection) => connection,
            Err(_) => {
                remove(&copy);
                open_library(&copy, &log)
                    .map_err(|e| format!("{reason}; in memory: {}", open_message(e)))?
            }
        };
        log.emit(
            Level::Warn,
            "database",
            "in_memory",
            "The library cannot be written; this start uses a copy in memory",
            None,
            json!({"error":reason,"copied":copied.err().unwrap_or_else(|| "yes".into())}),
        );
        Ok((Self::serve(connection, log)?, Some(reason)))
    }
}

/// Opened is not enough: with a block left it opens and fails at the first scan.
fn writable(connection: Connection) -> Result<Connection, OpenFailure> {
    connection
        .execute_batch(&format!(
            "BEGIN IMMEDIATE; PRAGMA user_version={SCHEMA_VERSION}; COMMIT;"
        ))
        .map_err(|error| classify_open_error(error, OpenStage::Setup))?;
    Ok(connection)
}

/// The library and what its last player had not merged into it yet.
fn copy_to(path: &Path, copy: &Path) -> std::io::Result<()> {
    fs::copy(path, copy)?;
    match fs::copy(sidecar(path, "-wal"), sidecar(copy, "-wal")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn remove(copy: &Path) {
    for file in [
        copy.to_path_buf(),
        sidecar(copy, "-wal"),
        sidecar(copy, "-shm"),
    ] {
        let _ = fs::remove_file(file);
    }
}
