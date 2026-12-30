use super::{unwritable::InMemory, *};
use std::collections::BTreeMap;

struct Place(PathBuf);
impl Place {
    fn new(name: &str) -> Place {
        let root =
            std::env::temp_dir().join(format!("reborn-unwritable-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["data", "memory"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        Place(root)
    }
    fn library(&self) -> PathBuf {
        self.0.join("data/library.db")
    }
    fn open(&self) -> Result<(Database, InMemory), String> {
        let log = Observer::new(&self.0.join("logs")).unwrap();
        Database::spawn_or_copy(&self.library(), &self.0.join("memory"), log)
    }
    /// A library with one source, its last write still in the -wal beside it.
    fn with_library(self) -> Place {
        let c = open(&self.library()).ok().unwrap();
        c.execute_batch(
            "PRAGMA wal_autocheckpoint=0; INSERT INTO sources VALUES('card','/media/sd',1);",
        )
        .unwrap();
        let wal = fs::read(sidecar(&self.library(), "-wal")).unwrap();
        let db = fs::read(self.library()).unwrap();
        drop(c);
        fs::write(self.library(), db).unwrap();
        fs::write(sidecar(&self.library(), "-wal"), wal).unwrap();
        let _ = fs::remove_file(sidecar(&self.library(), "-shm"));
        self
    }
    /// SQLite cannot make its -shm, as on a full or read-only disk.
    fn blocked(self) -> Place {
        fs::create_dir(sidecar(&self.library(), "-shm")).unwrap();
        self
    }
    fn on_disk(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fs::read_dir(self.0.join("data"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| (p.clone(), fs::read(p).unwrap()))
            .collect()
    }
    fn sources(&self, folder: &str) -> i64 {
        open(&self.0.join(folder).join("library.db"))
            .ok()
            .unwrap()
            .query_row("SELECT count(*) FROM sources", [], |r| r.get(0))
            .unwrap()
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_library_that_cannot_be_written_is_used_from_memory_and_left_alone() {
    let place = Place::new("copy").with_library().blocked();
    let before = place.on_disk();
    assert_eq!(before.len(), 2, "the library and its -wal");
    let (db, why) = place.open().unwrap();
    assert!(why.is_some());
    db.catalog().unwrap();
    db.shutdown(Duration::from_secs(5)).unwrap();
    assert_eq!(place.sources("memory"), 1, "with what was in the -wal");
    assert_eq!(place.on_disk(), before);
}

#[test]
fn a_library_that_cannot_be_copied_begins_empty_in_memory() {
    let place = Place::new("empty");
    fs::create_dir(place.library()).unwrap();
    let (db, why) = place.open().unwrap();
    assert!(why.is_some());
    db.catalog().unwrap();
    db.shutdown(Duration::from_secs(5)).unwrap();
    assert_eq!(place.sources("memory"), 0);
}

#[test]
fn a_library_that_can_be_written_stays_on_disk() {
    let place = Place::new("disk").with_library();
    fs::write(place.0.join("memory/library.db"), "of the player before").unwrap();
    let (db, why) = place.open().unwrap();
    assert_eq!(why, None);
    db.shutdown(Duration::from_secs(5)).unwrap();
    assert!(!place.0.join("memory/library.db").exists());
    assert_eq!(place.sources("data"), 1);
}

#[test]
fn a_newer_library_is_still_refused() {
    let place = Place::new("newer").with_library();
    open(&place.library())
        .ok()
        .unwrap()
        .execute_batch("PRAGMA user_version=99")
        .unwrap();
    assert!(place.open().is_err_and(|e| e.contains("newer")));
}
