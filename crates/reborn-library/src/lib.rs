#![forbid(unsafe_code)]
pub mod benchmark;
mod files;
pub mod history;
#[cfg(test)]
mod music_owner_tests;
#[cfg(test)]
mod platform_tests;
pub use files::supported;
#[cfg(test)]
use platform_tests::scan_sources;
pub mod photo_helper;
pub mod tag_helper;
pub mod unplayable;
mod unread;
pub mod unwritable;
#[cfg(test)]
mod unwritable_tests;
use reborn_core::{MediaSource, Source, Track};
use reborn_media::{Cancel, MediaFile};
use reborn_observability::{HealthState, Level, Observer};
use reborn_platform::storage::file_mtime;
use rusqlite::{params, Connection, ErrorCode, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};
const SQLITE_CANTOPEN_PERM_EXTENDED: i32 = rusqlite::ffi::SQLITE_CANTOPEN | (3 << 8);
pub const SCHEMA_VERSION: i64 = 1;
/// 3: genre is read and stored; 4: Vorbis/APE "ALBUM ARTIST" (with a space) is
/// read as the album artist; 5: the year (Y2Reborn #66); 6: a film the player cannot
/// show (HEVC, AV1, …) is a film ("hevc/aac"), not a song; 7: an audiobook's series tags
/// (Y2Linux #144), re-read for books only (`books_only_reread`). Every older row re-reads
/// its tags once, in the background at the scanner's usual speed.
const METADATA_REVISION: i64 = 7;
/// The tags read since then have a stamp of their own (`tags_revision`, and in `tags_mtime` the
/// file time they were read at), so an older Reborn, which comes back after a failed update,
/// still finds every row current; what it reads anew keeps an old time here and is read again.
/// 1: composer, compilation, rating.
const TAGS_REVISION: i64 = 1;
/// Which files a walk takes (1: films too; 2: a folder's playlists beyond the cap; 3: long films in pieces, refused before, again). A quick scan trusts a volume's folder records only
/// when they were written under the same rules: `VOLUME_REVISION` is kept with them, so the
/// first scan after this changes walks every folder once and finds the files left out before.
const WALK_REVISION: i64 = 3;
const VOLUME_REVISION: i64 = METADATA_REVISION | WALK_REVISION << 16 | TAGS_REVISION << 32;
pub const MAX_LIBRARY_TRACKS: usize = 250_000;
pub const CATALOG_PAGE_SIZE: usize = 512;
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScanMetrics {
    /// Playlist files met on the way, per storage walked whole (its root):
    /// Playlists need not walk a 120 000-song card again (Beta 8.39).
    #[serde(skip)]
    pub playlists: Vec<(PathBuf, Vec<PathBuf>)>,
    /// The files behind `unreadable`, those of folders not opened again too. Not in logs or reports.
    #[serde(skip)]
    pub unread_files: Vec<PathBuf>,
    pub discovered: u64,
    pub reused: u64,
    pub rescanned: u64,
    #[serde(default)]
    pub removed: u64,
    pub failures: u64,
    /// Supported files FFmpeg could not open. Their rows (if any) are kept and
    /// they do not make a scan incomplete: one broken file must not stop
    /// pruning of the files that were really deleted.
    #[serde(default)]
    pub unreadable: u64,
    pub elapsed_ms: u64,
    pub tracks_per_sec: f64,
    pub complete: bool,
    /// Folders left out for their depth.
    #[serde(default)]
    pub too_deep: u64,
    #[serde(default)]
    pub db_us: u64,
    #[serde(default)]
    pub metadata_us: u64,
    #[serde(default)]
    pub ffmpeg_open_us: u64,
    #[serde(default)]
    pub ffmpeg_probe_us: u64,
    #[serde(default)]
    pub ffmpeg_info_runs: u64,
    #[serde(default)]
    pub ffmpeg_io_bytes: u64,
    /// The walk trusted the folders of the last complete walk (`Folder`).
    #[serde(default)]
    pub quick: bool,
    /// Folders not read again: their modification time had not changed.
    #[serde(default)]
    pub folders_skipped: u64,
    /// Audio files left out because Reborn cannot play their type, per type (Y2Reborn #104).
    #[serde(default)]
    pub unplayable: unplayable::Counts,
    /// Helper processes started to read tags (`tag_helper`).
    #[serde(default)]
    pub helper_starts: u64,
}
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub folder: Option<String>,
    pub offset: usize,
    pub limit: usize,
}
enum DbCommand {
    /// The scan with this token is over, finished or not.
    EndScan(i64),
    Sources(Vec<Source>),
    List(Filter, SyncSender<Result<Vec<Track>, String>>),
    Catalog(SyncSender<Result<Vec<Track>, String>>),
    Begin(String, SyncSender<Result<i64, String>>),
    Probe(
        String,
        i64,
        Vec<FileStamp>,
        bool,
        SyncSender<Result<Vec<bool>, String>>,
    ),
    Batch(Vec<Track>, i64, SyncSender<Result<(), String>>),
    Retain(String, i64, Vec<PathBuf>, SyncSender<Result<(), String>>),
    Finish(Source, i64, bool, SyncSender<Result<ScanFinish, String>>),
    Folders(String, u64, SyncSender<Result<Option<Vec<Folder>>, String>>),
    SeenFolders(String, i64, Vec<String>, SyncSender<Result<(), String>>),
    SaveFolders(String, Option<(u64, Vec<Folder>)>),
    DoubtUnreadable(String),
    Test(SyncSender<Result<serde_json::Value, String>>),
    #[cfg(test)]
    TestSql(String, SyncSender<Result<(), String>>),
    Stop,
    PrepareSleep(SyncSender<Result<(), String>>),
    Shutdown(SyncSender<Result<(), String>>),
}
/// A database command that takes longer is written down: the list it fills is waited for.
const SLOW_QUERY_MS: f64 = 1000.;

impl DbCommand {
    fn name(&self) -> &'static str {
        match self {
            DbCommand::EndScan(..) => "scan_end",
            DbCommand::DoubtUnreadable(..) => "doubt_unreadable",
            DbCommand::Sources(..) => "sources",
            DbCommand::List(..) => "list",
            DbCommand::Catalog(..) => "catalog",
            DbCommand::Begin(..) => "scan_begin",
            DbCommand::Probe(..) => "scan_probe",
            DbCommand::Batch(..) => "scan_batch",
            DbCommand::Retain(..) => "scan_retain",
            DbCommand::Finish(..) => "scan_finish",
            DbCommand::Folders(..) => "folders",
            DbCommand::SeenFolders(..) => "seen_folders",
            DbCommand::SaveFolders(..) => "save_folders",
            DbCommand::Test(..) => "test",
            #[cfg(test)]
            DbCommand::TestSql(..) => "test_sql",
            DbCommand::Stop => "stop",
            DbCommand::PrepareSleep(..) => "prepare_sleep",
            DbCommand::Shutdown(..) => "shutdown",
        }
    }
}
#[derive(Clone)]
pub struct Database {
    tx: SyncSender<DbCommand>,
}
fn err(e: rusqlite::Error) -> String {
    format!("SQLite: {e}")
}
#[derive(Debug, PartialEq, Eq)]
enum OpenFailure {
    Corrupt(String),
    FutureSchema(i64),
    Busy(String),
    ReadOnly(String),
    DiskFull(String),
    Io(String),
    Permission(String),
    WalShm(String),
    Migration(String),
    Setup(String),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenStage {
    Open,
    Setup,
    WalShm,
    Migration,
    Integrity,
}
fn classify_open_error(error: rusqlite::Error, stage: OpenStage) -> OpenFailure {
    let code = error.sqlite_error_code();
    let extended_code = match &error {
        rusqlite::Error::SqliteFailure(code, _) => Some(code.extended_code),
        _ => None,
    };
    let message = err(error);
    match code {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => OpenFailure::Corrupt(message),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => OpenFailure::Busy(message),
        Some(ErrorCode::ReadOnly) => OpenFailure::ReadOnly(message),
        Some(ErrorCode::DiskFull) => OpenFailure::DiskFull(message),
        Some(ErrorCode::PermissionDenied) => OpenFailure::Permission(message),
        Some(ErrorCode::CannotOpen) if extended_code == Some(SQLITE_CANTOPEN_PERM_EXTENDED) => {
            OpenFailure::Permission(message)
        }
        Some(ErrorCode::SystemIoFailure) if stage == OpenStage::WalShm => {
            OpenFailure::WalShm(message)
        }
        Some(ErrorCode::SystemIoFailure) => OpenFailure::Io(message),
        Some(ErrorCode::CannotOpen) if stage == OpenStage::WalShm => OpenFailure::WalShm(message),
        _ if stage == OpenStage::Migration => OpenFailure::Migration(message),
        _ => OpenFailure::Setup(message),
    }
}
fn open_message(error: OpenFailure) -> String {
    match error {
        OpenFailure::Corrupt(message)
        | OpenFailure::Busy(message)
        | OpenFailure::ReadOnly(message)
        | OpenFailure::DiskFull(message)
        | OpenFailure::Io(message)
        | OpenFailure::Permission(message)
        | OpenFailure::WalShm(message)
        | OpenFailure::Migration(message)
        | OpenFailure::Setup(message) => message,
        OpenFailure::FutureSchema(version) => {
            format!("database schema {version} is newer than Reborn")
        }
    }
}
fn quick_check(connection: &Connection) -> Result<(), OpenFailure> {
    let result: String = connection
        .query_row("PRAGMA quick_check(10)", [], |row| row.get(0))
        .map_err(|error| classify_open_error(error, OpenStage::Integrity))?;
    if result == "ok" {
        Ok(())
    } else {
        Err(OpenFailure::Corrupt(result))
    }
}
fn open(path: &Path) -> Result<Connection, OpenFailure> {
    let c = Connection::open(path).map_err(|error| classify_open_error(error, OpenStage::Open))?;
    c.busy_timeout(Duration::from_secs(2))
        .map_err(|error| classify_open_error(error, OpenStage::Setup))?;
    let version: i64 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|error| classify_open_error(error, OpenStage::Setup))?;
    if version > SCHEMA_VERSION {
        return Err(OpenFailure::FutureSchema(version));
    }
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA cache_size=-2048; PRAGMA temp_store=MEMORY;")
        .map_err(|error| classify_open_error(error, OpenStage::WalShm))?;
    if version == 0 {
        c.execute_batch("BEGIN IMMEDIATE;
 CREATE TABLE sources(id TEXT PRIMARY KEY, root TEXT NOT NULL, online INTEGER NOT NULL);
 CREATE TABLE tracks(id INTEGER PRIMARY KEY, source_id TEXT NOT NULL REFERENCES sources(id),path TEXT NOT NULL,filename TEXT NOT NULL,size INTEGER NOT NULL,mtime INTEGER NOT NULL,title TEXT NOT NULL,artist TEXT NOT NULL,album TEXT NOT NULL,album_artist TEXT NOT NULL,track INTEGER NOT NULL,disc INTEGER NOT NULL,duration_ms INTEGER NOT NULL,codec TEXT NOT NULL,sample_rate INTEGER NOT NULL,channels INTEGER NOT NULL,bitrate INTEGER NOT NULL,artwork INTEGER NOT NULL,seen INTEGER NOT NULL,deleted INTEGER NOT NULL DEFAULT 0,UNIQUE(source_id,path));
 CREATE INDEX tracks_album ON tracks(album_artist,album,disc,track);CREATE INDEX tracks_artist ON tracks(artist);
 PRAGMA user_version=1;COMMIT;")
            .map_err(|error| classify_open_error(error, OpenStage::Migration))?;
    }
    // An additive cache stamp keeps schema-1 consumers/row IDs readable.
    // Each successful old row refreshes once; failed files do not invalidate
    // already upgraded rows elsewhere in the library.
    if !has_column(&c, "metadata_revision")? {
        c.execute_batch(
            "ALTER TABLE tracks ADD COLUMN metadata_revision INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    }
    // Additive like metadata_revision: older rows keep '' until their tags are
    // re-read (METADATA_REVISION 3), schema-1 readers ignore the column.
    // Additive like genre: the year of each song's date tag (METADATA_REVISION 5, Y2Reborn #66).
    if !has_column(&c, "year")? {
        c.execute_batch("ALTER TABLE tracks ADD COLUMN year INTEGER NOT NULL DEFAULT 0;")
            .map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    }
    if !has_column(&c, "genre")? {
        c.execute_batch("ALTER TABLE tracks ADD COLUMN genre TEXT NOT NULL DEFAULT '';")
            .map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    }
    // Additive like year: an audiobook's series tags (METADATA_REVISION 7, Y2Linux #144).
    if !has_column(&c, "series")? {
        c.execute_batch(
            "ALTER TABLE tracks ADD COLUMN series TEXT NOT NULL DEFAULT '';
             ALTER TABLE tracks ADD COLUMN series_part TEXT NOT NULL DEFAULT '';",
        )
        .map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    }
    if !has_column(&c, "tags_revision")? {
        c.execute_batch(
            "BEGIN IMMEDIATE;
             ALTER TABLE tracks ADD COLUMN composer TEXT NOT NULL DEFAULT '';
             ALTER TABLE tracks ADD COLUMN compilation INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE tracks ADD COLUMN tag_rating INTEGER;
             ALTER TABLE tracks ADD COLUMN tags_mtime INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE tracks ADD COLUMN tags_revision INTEGER NOT NULL DEFAULT 0;
             COMMIT;",
        )
        .map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    }
    // Additive like year: the scan that first met each song (Recently Added); older rows stay at 0.
    if !has_column(&c, "added")? {
        c.execute_batch("ALTER TABLE tracks ADD COLUMN added INTEGER NOT NULL DEFAULT 0;")
            .map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    }
    scanned_sources(&c).map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    books_only_reread(&c).map_err(|e| classify_open_error(e, OpenStage::Migration))?;
    quick_check(&c)?;
    // Additive indexes preserve the v1 file format and rollback compatibility.
    // Y2 20k-track measurements: ordered pages ~95 -> 5 ms, artist ~42 -> 5 ms,
    // album ~38 -> 1.4 ms. The small album index avoids another ~1.5 MiB and
    // extra title-index maintenance compared with a second covering index.
    let browse_indexes: i64 = c
        .query_row("SELECT count(*) FROM sqlite_schema WHERE type='index' AND name IN ('tracks_browse', 'tracks_browse_album')", [], |row| row.get(0))
        .map_err(|error| classify_open_error(error, OpenStage::Migration))?;
    if browse_indexes != 2 {
        c.execute_batch("BEGIN IMMEDIATE;
 CREATE INDEX IF NOT EXISTS tracks_browse ON tracks(artist,album,disc,track,title,path) WHERE deleted=0;
 CREATE INDEX IF NOT EXISTS tracks_browse_album ON tracks(album) WHERE deleted=0;
 COMMIT;")
            .map_err(|error| classify_open_error(error, OpenStage::Migration))?;
    }
    // Additive (quick scan, Beta 8.42): older Reborn ignores both tables.
    c.execute_batch("CREATE TABLE IF NOT EXISTS scan_folders(source_id TEXT NOT NULL,path TEXT NOT NULL,parent TEXT NOT NULL,mtime INTEGER NOT NULL,files INTEGER NOT NULL,unreadable INTEGER NOT NULL,playlists TEXT NOT NULL,PRIMARY KEY(source_id,path)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS scan_volumes(source_id TEXT PRIMARY KEY,free_bytes INTEGER NOT NULL,revision INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS scan_folder_unplayable(source_id TEXT NOT NULL,path TEXT
        NOT NULL,mtime INTEGER NOT NULL,counts TEXT NOT NULL,PRIMARY KEY(source_id,path))
        WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS scan_folder_unread(source_id TEXT NOT NULL,path TEXT
        NOT NULL,mtime INTEGER NOT NULL,files TEXT NOT NULL,PRIMARY KEY(source_id,path))
        WITHOUT ROWID;")
        .map_err(|error| classify_open_error(error, OpenStage::Migration))?;
    c.execute_batch("CREATE TEMP TABLE scan_seen(id INTEGER PRIMARY KEY);
        CREATE TEMP TABLE scan_candidates(position INTEGER PRIMARY KEY,path TEXT NOT NULL,size INTEGER NOT NULL,mtime INTEGER NOT NULL);")
        .map_err(|error| classify_open_error(error, OpenStage::Setup))?;
    Ok(c)
}
/// The sources a whole scan has read, each with its last `Track::added`; those with older rows count.
fn scanned_sources(c: &Connection) -> rusqlite::Result<()> {
    if c.prepare("SELECT serial FROM scanned_sources").is_ok() {
        return Ok(());
    }
    c.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE scanned_sources(source_id TEXT PRIMARY KEY,serial INTEGER NOT NULL);
         INSERT INTO scanned_sources SELECT DISTINCT source_id,0 FROM tracks;
         COMMIT;",
    )
}
/// The `Track::added` of songs new to this scan; 0 in a source's first one, where file dates order them.
fn scan_serial(c: &Connection, source: &str) -> rusqlite::Result<i64> {
    c.query_row(
        "SELECT CASE WHEN EXISTS(SELECT 1 FROM scanned_sources WHERE source_id=?1)
            THEN (SELECT max(serial)+1 FROM scanned_sources) ELSE 0 END",
        [source],
        |r| r.get(0),
    )
}
/// The year a date tag starts with ("2024", "2024-02-29", "2024-02-29T10:00"); 0 for none.
fn year_of(date: &str) -> u16 {
    date.trim()
        .get(..4)
        .filter(|y| y.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|y| y.parse().ok())
        .filter(|y| (1000..=2999).contains(y))
        .unwrap_or(0)
}

/// Revision 7 only adds the series tags, which only books use: a revision-6
/// row that is no book is current as it is, so a 120 000-song card re-reads
/// its audiobooks, not every song.
fn books_only_reread(c: &Connection) -> rusqlite::Result<()> {
    let mut rows = c.prepare("SELECT id,path,genre FROM tracks WHERE metadata_revision=6")?;
    let songs: Vec<i64> = rows
        .query_map([], |r| {
            let track = Track {
                path: PathBuf::from(r.get::<_, String>(1)?),
                genre: r.get(2)?,
                ..Track::default()
            };
            Ok((r.get(0)?, reborn_core::books::is_book(&track)))
        })?
        .filter_map(|row| row.ok().filter(|(_, book)| !book).map(|(id, _)| id))
        .collect();
    if songs.is_empty() {
        return Ok(());
    }
    let tx = c.unchecked_transaction()?;
    {
        let mut update = tx.prepare(&format!(
            "UPDATE tracks SET metadata_revision={METADATA_REVISION} WHERE id=?1"
        ))?;
        for id in songs {
            update.execute([id])?;
        }
    }
    tx.commit()
}

/// Whether `tracks` has the column `name` (the additive migrations).
fn has_column(c: &Connection, name: &str) -> Result<bool, OpenFailure> {
    let migration = |e| classify_open_error(e, OpenStage::Migration);
    let names = c
        .prepare("PRAGMA table_info(tracks)")
        .map_err(migration)?
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(migration)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(migration)?;
    Ok(names.iter().any(|n| n == name))
}
fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    let mut track = Track {
        id: r.get(0)?,
        source_id: r.get(1)?,
        path: PathBuf::from(r.get::<_, String>(2)?),
        filename: r.get(3)?,
        size: r.get(4)?,
        mtime: r.get(5)?,
        title: r.get(6)?,
        artist: r.get(7)?,
        album: r.get(8)?,
        album_artist: r.get(9)?,
        track: r.get(10)?,
        disc: r.get(11)?,
        duration_ms: r.get(12)?,
        codec: r.get(13)?,
        sample_rate: r.get(14)?,
        channels: r.get(15)?,
        bitrate: r.get(16)?,
        artwork: r.get(17)?,
        online: r.get(18)?,
        genre: r.get(19)?,
        year: r.get(20)?,
        series: r.get(21)?,
        series_part: r.get(22)?,
        book: false,
        added: r.get(23)?,
        podcast: false,
        own_album_artist: None,
        composer: r.get(24)?,
        compilation: r.get(25)?,
        tag_rating: r.get(26)?,
        shared_folder: false,
        album_covers: None,
    };
    reborn_core::books::mark(&mut track);
    Ok(track)
}
const SELECT:&str="SELECT t.id,t.source_id,t.path,t.filename,t.size,t.mtime,t.title,t.artist,t.album,t.album_artist,t.track,t.disc,t.duration_ms,t.codec,t.sample_rate,t.channels,t.bitrate,t.artwork,s.online,t.genre,t.year,t.series,t.series_part,t.added,t.composer,t.compilation,t.tag_rating FROM tracks t JOIN sources s ON s.id=t.source_id";
fn list(c: &Connection, f: &Filter) -> Result<Vec<Track>, String> {
    let mut sql = format!("{SELECT} WHERE t.deleted=0");
    // Keep values bound, but expose actual predicates to SQLite so it can seek
    // to an artist/album instead of scanning optional-parameter OR branches.
    if f.artist.is_some() {
        sql.push_str(" AND t.artist=?1");
    }
    if f.album.is_some() {
        sql.push_str(" AND t.album=?2");
    }
    if f.folder.is_some() {
        sql.push_str(" AND substr(t.path,1,length(?3))=?3");
    }
    sql.push_str(" ORDER BY t.artist,t.album,t.disc,t.track,t.title,t.path LIMIT ?4 OFFSET ?5");
    let mut q = c.prepare_cached(&sql).map_err(err)?;
    let rows = q
        .query_map(
            params![
                f.artist,
                f.album,
                f.folder,
                f.limit.clamp(1, CATALOG_PAGE_SIZE),
                f.offset
            ],
            from_row,
        )
        .map_err(err)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
}
#[derive(Clone)]
struct FileStamp {
    path: PathBuf,
    size: u64,
    mtime: i64,
    metadata: Option<fs::Metadata>,
}
// The scanner sends at most 64 fingerprints, never a scan-wide Track map.
fn probe(
    c: &mut Connection,
    source: &str,
    files: &[FileStamp],
    reuse: bool,
) -> Result<Vec<bool>, String> {
    if files.len() > 64 {
        return Err("scan probe exceeds batch limit".into());
    }
    if !reuse {
        return Ok(vec![false; files.len()]);
    }
    let tx = c.transaction().map_err(err)?;
    tx.execute("DELETE FROM scan_candidates", []).map_err(err)?;
    {
        let mut q = tx
            .prepare_cached("INSERT INTO scan_candidates VALUES(?1,?2,?3,?4)")
            .map_err(err)?;
        for (position, f) in files.iter().enumerate() {
            q.execute(params![position, f.path.to_string_lossy(), f.size, f.mtime])
                .map_err(err)?;
        }
    }
    // One lookup per candidate through UNIQUE(source_id,path). The matches
    // are then marked seen by id: an `INSERT … SELECT … WHERE t.id IS NOT
    // NULL` over the same join was planned as a walk over every track of the
    // source per batch (28 600 songs: 1.7 s per 64 files, 12.6 min for a
    // rescan that found no change).
    let ids = {
        let mut q = tx
            .prepare_cached(&format!(
                "SELECT t.id FROM scan_candidates c LEFT JOIN tracks t ON t.source_id=?1 AND t.path=c.path AND t.size=c.size AND t.mtime=c.mtime AND t.deleted=0 AND t.metadata_revision={METADATA_REVISION} AND t.tags_revision={TAGS_REVISION} AND t.tags_mtime=t.mtime ORDER BY c.position"
            ))
            .map_err(err)?;
        let rows = q
            .query_map([source], |r| r.get::<_, Option<i64>>(0))
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
    };
    {
        let mut q = tx
            .prepare_cached("INSERT OR IGNORE INTO scan_seen VALUES(?1)")
            .map_err(err)?;
        for id in ids.iter().flatten() {
            q.execute([id]).map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(ids.iter().map(Option::is_some).collect())
}
#[derive(Clone)]
struct ScanFinish {
    verified: bool,
    removed: u64,
}
/// A card fully scanned under its CID id: its rows under the bare `uuid:` id
/// from before card ids carried the CID (an earlier image) are a second,
/// never online copy of every song (Y2Reborn issue #15). Only that bare id,
/// offline at the same root, is retired; an id with another CID is another
/// card and stays.
fn retire_pre_cid_copy(c: &Connection, source: &Source) -> Result<u64, String> {
    let MediaSource::SdCard(uuid) = &source.kind else {
        return Ok(0);
    };
    let bare = format!("uuid:{uuid}");
    if source.id == bare {
        return Ok(0);
    }
    c.execute(
        "UPDATE tracks SET deleted=1 WHERE source_id=?1 AND deleted=0 AND EXISTS (SELECT 1 FROM sources WHERE id=?1 AND root=?2 AND online=0)",
        params![bare, source.root.to_string_lossy()],
    )
    .map(|n| n as u64)
    .map_err(err)
}
/// Rows of files that are present but could not be read stay in the library:
/// they count as seen, so a complete scan prunes only files that are gone.
fn retain(c: &mut Connection, source: &str, paths: &[PathBuf]) -> Result<(), String> {
    let tx = c.transaction().map_err(err)?;
    {
        let mut q = tx
            .prepare_cached("INSERT OR IGNORE INTO scan_seen SELECT id FROM tracks WHERE source_id=?1 AND path=?2")
            .map_err(err)?;
        for path in paths {
            q.execute(params![source, path.to_string_lossy()])
                .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}
const GONE: &str =
    "source_id=?1 AND deleted=0 AND NOT EXISTS (SELECT 1 FROM scan_seen WHERE id=tracks.id)";
/// A song this scan met at a new place while its old one is gone was moved, not added.
fn keep_added_of_moved(tx: &Connection, source: &str) -> rusqlite::Result<()> {
    let serial: i64 = tx
        .query_row(
            "SELECT serial FROM scanned_sources WHERE source_id=?1",
            [source],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    if serial == 0 {
        return Ok(());
    }
    let file = |r: &rusqlite::Row<'_>| -> rusqlite::Result<((String, i64, i64), i64)> {
        Ok(((r.get(0)?, r.get(1)?, r.get(2)?), r.get(3)?))
    };
    let gone: HashMap<_, i64> = tx
        .prepare(&format!(
            "SELECT filename,size,mtime,added FROM tracks WHERE {GONE}"
        ))?
        .query_map([source], file)?
        .collect::<rusqlite::Result<_>>()?;
    if gone.is_empty() {
        return Ok(());
    }
    let new: Vec<_> = tx
        .prepare("SELECT filename,size,mtime,id FROM tracks WHERE source_id=?1 AND deleted=0 AND added=?2 AND id IN (SELECT id FROM scan_seen)")?
        .query_map(params![source, serial], file)?
        .collect::<rusqlite::Result<_>>()?;
    let mut update = tx.prepare("UPDATE tracks SET added=?1 WHERE id=?2")?;
    for (key, id) in new {
        if let Some(added) = gone.get(&key) {
            update.execute([added, &id])?;
        }
    }
    Ok(())
}
fn finish(c: &mut Connection, source: &Source, complete: bool) -> Result<ScanFinish, String> {
    let prune = complete && source_identity_is_current(source);
    let tx = c.transaction().map_err(err)?;
    let removed = if prune {
        keep_added_of_moved(&tx, &source.id).map_err(err)?;
        tx.execute(
            "INSERT OR IGNORE INTO scanned_sources VALUES(?1,0)",
            [&source.id],
        )
        .map_err(err)?;
        tx.execute(
            &format!("UPDATE tracks SET deleted=1 WHERE {GONE}"),
            [&source.id],
        )
        .map_err(err)? as u64
            + retire_pre_cid_copy(&tx, source)?
    } else {
        0
    };
    tx.execute("DELETE FROM scan_seen", []).map_err(err)?;
    tx.execute("DELETE FROM scan_candidates", []).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(ScanFinish {
        verified: prune,
        removed,
    })
}
/// A folder as the last complete walk of its storage found it. A quick scan
/// (`Scanner::scan`) does not read a folder again while its modification time
/// is unchanged: its songs, subfolders and playlists are taken from here.
#[derive(Clone, Debug, Default, PartialEq)]
struct Folder {
    path: String,
    parent: String,
    mtime: i64,
    /// Supported files directly inside, and how many of them were unreadable.
    files: u64,
    unreadable: u64,
    /// Those files' names; None: not recorded, read the folder again.
    unread: Option<Vec<String>>,
    playlists: Vec<String>,
    /// Unplayable audio directly inside (`unplayable`); None: not counted, read the folder again.
    unplayable: Option<unplayable::Counts>,
}
/// The folders of `source` if its storage still has the free space it had
/// after the walk that recorded them (and tags are read as then).
fn folders(c: &Connection, source: &str, free: u64) -> Result<Option<Vec<Folder>>, String> {
    let volume = c
        .query_row(
            "SELECT free_bytes,revision FROM scan_volumes WHERE source_id=?1",
            [source],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()
        .map_err(err)?;
    if volume != Some((free as i64, VOLUME_REVISION)) {
        return Ok(None);
    }
    let mut q = c
        .prepare_cached("SELECT f.path,f.parent,f.mtime,f.files,f.unreadable,f.playlists,u.counts,r.files FROM scan_folders f LEFT JOIN scan_folder_unplayable u ON u.source_id=f.source_id AND u.path=f.path AND u.mtime=f.mtime LEFT JOIN scan_folder_unread r ON r.source_id=f.source_id AND r.path=f.path AND r.mtime=f.mtime WHERE f.source_id=?1")
        .map_err(err)?;
    let rows = q
        .query_map([source], |r| {
            Ok(Folder {
                path: r.get(0)?,
                parent: r.get(1)?,
                mtime: r.get(2)?,
                files: r.get::<_, i64>(3)? as u64,
                unreadable: r.get::<_, i64>(4)? as u64,
                playlists: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
                unplayable: unplayable::parse(r.get(6)?),
                unread: unread::parse(r.get(7)?),
            })
        })
        .map_err(err)?;
    let found = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    Ok((!found.is_empty()).then_some(found))
}
/// The rows of the files directly inside skipped folders count as seen.
fn seen_folders(c: &mut Connection, source: &str, folders: &[String]) -> Result<(), String> {
    let tx = c.transaction().map_err(err)?;
    {
        // A range on UNIQUE(source_id,path): '/' sorts just before '0'.
        let mut q = tx
            .prepare_cached("INSERT OR IGNORE INTO scan_seen SELECT id FROM tracks WHERE source_id=?1 AND path>?2 AND path<?3 AND instr(substr(path,length(?2)+1),'/')=0")
            .map_err(err)?;
        for folder in folders {
            q.execute(params![source, format!("{folder}/"), format!("{folder}0")])
                .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}
/// A folder without counts is read again (`unplayable`); its record stays, its parent leads to it.
fn doubt_unreadable(c: &Connection, source: &str) -> Result<(), String> {
    let sql = "DELETE FROM scan_folder_unplayable WHERE source_id=?1 AND path IN \
               (SELECT path FROM scan_folders WHERE source_id=?1 AND unreadable>0)";
    c.execute(sql, [source]).map(drop).map_err(err)
}
/// Replace the folders of `source` after a complete walk, or forget them.
fn save_folders(
    c: &mut Connection,
    source: &str,
    walked: Option<(u64, Vec<Folder>)>,
) -> Result<(), String> {
    let tx = c.transaction().map_err(err)?;
    tx.execute("DELETE FROM scan_folders WHERE source_id=?1", [source])
        .map_err(err)?;
    tx.execute("DELETE FROM scan_volumes WHERE source_id=?1", [source])
        .map_err(err)?;
    unplayable::forget(&tx, source)?;
    unread::forget(&tx, source)?;
    if let Some((free, folders)) = walked {
        {
            let mut q = tx
                .prepare_cached("INSERT INTO scan_folders VALUES(?1,?2,?3,?4,?5,?6,?7)")
                .map_err(err)?;
            for f in &folders {
                q.execute(params![
                    source,
                    f.path,
                    f.parent,
                    f.mtime,
                    f.files as i64,
                    f.unreadable as i64,
                    serde_json::to_string(&f.playlists).map_err(|e| e.to_string())?
                ])
                .map_err(err)?;
                if let Some(counts) = &f.unplayable {
                    unplayable::record(&tx, source, &f.path, f.mtime, counts)?;
                }
                unread::record(&tx, source, f)?;
            }
        }
        tx.execute(
            "INSERT INTO scan_volumes VALUES(?1,?2,?3)",
            params![source, free as i64, VOLUME_REVISION],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}
fn update_sources(c: &mut Connection, sources: &[Source]) -> Result<(), String> {
    let tx = c.transaction().map_err(err)?;
    // A tiny source list is the only materialized identity set here.
    let offline = {
        let mut q = tx
            .prepare_cached("SELECT id FROM sources WHERE online<>0")
            .map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
    };
    for id in offline
        .iter()
        .filter(|id| !sources.iter().any(|s| &s.id == *id && s.online))
    {
        tx.execute("UPDATE sources SET online=0 WHERE id=?1", [id])
            .map_err(err)?;
    }
    {
        let mut q = tx.prepare_cached("INSERT INTO sources(id,root,online) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET root=excluded.root,online=excluded.online WHERE sources.root IS NOT excluded.root OR sources.online IS NOT excluded.online").map_err(err)?;
        for s in sources {
            q.execute(params![s.id, s.root.to_string_lossy(), s.online])
                .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}
fn catalog(c: &mut Connection) -> Result<Vec<Track>, String> {
    let tx = c.transaction().map_err(err)?;
    let mut tracks: Vec<Track> = Vec::new();
    // The rowid tie-breaker handles identical paths/tags on different media.
    // Keyset pages avoid walking all preceding rows for every next page.
    loop {
        let cursor = tracks.last();
        let predicate = if cursor.is_some() {
            " AND (t.artist,t.album,t.disc,t.track,t.title,t.path,t.id)>(?1,?2,?3,?4,?5,?6,?7)"
        } else {
            ""
        };
        let sql = format!("{SELECT} WHERE t.deleted=0{predicate} ORDER BY t.artist,t.album,t.disc,t.track,t.title,t.path,t.id LIMIT {CATALOG_PAGE_SIZE}");
        let page = {
            let mut q = tx.prepare_cached(&sql).map_err(err)?;
            let rows = if let Some(t) = cursor {
                q.query_map(
                    params![
                        t.artist,
                        t.album,
                        t.disc,
                        t.track,
                        t.title,
                        t.path.to_string_lossy(),
                        t.id
                    ],
                    from_row,
                )
            } else {
                q.query_map([], from_row)
            }
            .map_err(err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
        };
        let done = page.len() < CATALOG_PAGE_SIZE;
        if tracks.len() + page.len() > MAX_LIBRARY_TRACKS {
            return Err("library exceeds 250000-track limit".into());
        }
        tracks.extend(page);
        if done {
            break;
        }
    }
    tx.commit().map_err(err)?;
    // After the last page: the cursor compares with the names as stored.
    tracks.iter_mut().for_each(compose_names);
    Ok(tracks)
}
/// One name written in two Unicode forms (a Mac's decomposed accents) is one name.
fn compose_names(t: &mut Track) {
    use unicode_normalization::{is_nfc, UnicodeNormalization};
    let names = [
        &mut t.title,
        &mut t.artist,
        &mut t.album,
        &mut t.album_artist,
        &mut t.genre,
        &mut t.series,
    ];
    for name in names {
        if !name.is_ascii() && !is_nfc(name) {
            *name = name.nfc().collect();
        }
    }
}
fn batch(c: &mut Connection, tracks: Vec<Track>, seen: i64) -> Result<(), String> {
    batch_tracked(c, tracks, seen, false)
}
fn batch_tracked(
    c: &mut Connection,
    tracks: Vec<Track>,
    seen: i64,
    mark_seen: bool,
) -> Result<(), String> {
    let tx = c.transaction().map_err(err)?;
    {
        let mut q=tx.prepare_cached("INSERT INTO tracks(source_id,path,filename,size,mtime,title,artist,album,album_artist,track,disc,duration_ms,codec,sample_rate,channels,bitrate,artwork,seen,metadata_revision,genre,year,series,series_part,added,composer,compilation,tag_rating,tags_mtime,tags_revision) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?5,?28) ON CONFLICT(source_id,path) DO UPDATE SET filename=excluded.filename,size=excluded.size,mtime=excluded.mtime,title=excluded.title,artist=excluded.artist,album=excluded.album,album_artist=excluded.album_artist,track=excluded.track,disc=excluded.disc,duration_ms=excluded.duration_ms,codec=excluded.codec,sample_rate=excluded.sample_rate,channels=excluded.channels,bitrate=excluded.bitrate,artwork=excluded.artwork,seen=excluded.seen,metadata_revision=excluded.metadata_revision,genre=excluded.genre,year=excluded.year,series=excluded.series,series_part=excluded.series_part,composer=excluded.composer,compilation=excluded.compilation,tag_rating=excluded.tag_rating,tags_mtime=excluded.tags_mtime,tags_revision=excluded.tags_revision,added=CASE WHEN tracks.deleted<>0 THEN excluded.added ELSE tracks.added END,deleted=0 WHERE tracks.deleted<>0 OR tracks.metadata_revision IS NOT excluded.metadata_revision OR
 tracks.filename IS NOT excluded.filename OR tracks.size IS NOT excluded.size OR tracks.mtime IS NOT excluded.mtime OR
 tracks.title IS NOT excluded.title OR tracks.artist IS NOT excluded.artist OR tracks.album IS NOT excluded.album OR
 tracks.album_artist IS NOT excluded.album_artist OR tracks.track IS NOT excluded.track OR tracks.disc IS NOT excluded.disc OR
 tracks.duration_ms IS NOT excluded.duration_ms OR tracks.codec IS NOT excluded.codec OR tracks.sample_rate IS NOT excluded.sample_rate OR
 tracks.channels IS NOT excluded.channels OR tracks.bitrate IS NOT excluded.bitrate OR tracks.artwork IS NOT excluded.artwork OR tracks.genre IS NOT excluded.genre OR tracks.year IS NOT excluded.year OR tracks.series IS NOT excluded.series OR tracks.series_part IS NOT excluded.series_part OR
 tracks.composer IS NOT excluded.composer OR
 tracks.compilation IS NOT excluded.compilation OR tracks.tag_rating IS NOT excluded.tag_rating OR
 tracks.tags_mtime IS NOT excluded.tags_mtime OR
 tracks.tags_revision IS NOT excluded.tags_revision").map_err(err)?;
        let mut presence = tx.prepare_cached("INSERT OR IGNORE INTO scan_seen SELECT id FROM tracks WHERE source_id=?1 AND path=?2").map_err(err)?;
        if let Some(new) = tracks.first().filter(|t| t.added > 0) {
            tx.execute(
                "UPDATE scanned_sources SET serial=?1 WHERE source_id=?2 AND serial<?1",
                params![new.added, new.source_id],
            )
            .map_err(err)?;
        }
        for t in tracks {
            q.execute(params![
                t.source_id,
                t.path.to_string_lossy(),
                t.filename,
                t.size,
                t.mtime,
                t.title,
                t.artist,
                t.album,
                t.album_artist,
                t.track,
                t.disc,
                t.duration_ms,
                t.codec,
                t.sample_rate,
                t.channels,
                t.bitrate,
                t.artwork,
                seen,
                METADATA_REVISION,
                t.genre,
                t.year,
                t.series,
                t.series_part,
                t.added,
                t.composer,
                t.compilation,
                t.tag_rating,
                TAGS_REVISION
            ])
            .map_err(err)?;
            if mark_seen {
                presence
                    .execute(params![t.source_id, t.path.to_string_lossy()])
                    .map_err(err)?;
            }
        }
    }
    tx.commit().map_err(err)
}
fn validate(c: &Connection) -> Result<serde_json::Value, String> {
    let result: String = c
        .query_row("PRAGMA quick_check(10)", [], |r| r.get(0))
        .map_err(err)?;
    if result != "ok" {
        return Err(result);
    }
    let count: i64 = c
        .query_row("SELECT count(*) FROM tracks WHERE deleted=0", [], |r| {
            r.get(0)
        })
        .map_err(err)?;
    c.execute_batch("SAVEPOINT reborn_diagnostic; CREATE TEMP TABLE reborn_write_test(value INTEGER); INSERT INTO reborn_write_test VALUES(42); ROLLBACK TO reborn_diagnostic; RELEASE reborn_diagnostic;").map_err(err)?;
    Ok(
        json!({"passed":true,"schema":SCHEMA_VERSION,"quick_check":result,"tracks":count,"write_test":"rolled_back"}),
    )
}
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}
fn restore_quarantine_moves(
    moved: &[(PathBuf, PathBuf)],
    rename: &mut impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Vec<String> {
    moved
        .iter()
        .rev()
        .filter_map(|(original, archived)| {
            rename(archived, original)
                .err()
                .map(|error| format!("{} -> {}: {error}", archived.display(), original.display()))
        })
        .collect()
}
fn quarantine_marker(path: &Path) -> PathBuf {
    path.join("INCOMPLETE")
}
fn recover_interrupted_quarantines(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("library.db");
    let prefix = format!("{name}.corrupt-");
    for entry in fs::read_dir(parent).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let candidate = entry.path();
        if !entry.file_name().to_string_lossy().starts_with(&prefix)
            || !candidate.is_dir()
            || !quarantine_marker(&candidate).exists()
        {
            continue;
        }
        for filename in [
            name.to_string(),
            format!("{name}-wal"),
            format!("{name}-shm"),
        ] {
            let archived = candidate.join(&filename);
            if !archived.exists() {
                continue;
            }
            let original = parent.join(&filename);
            if original.exists() {
                return Err(format!(
                    "interrupted database quarantine has conflicting copies of {}; preserved at {}",
                    original.display(),
                    candidate.display()
                ));
            }
            fs::rename(&archived, &original).map_err(|error| {
                format!(
                    "cannot recover interrupted database quarantine {}: {error}",
                    candidate.display()
                )
            })?;
        }
        fs::remove_file(quarantine_marker(&candidate)).map_err(|error| {
            format!(
                "cannot clear recovered database quarantine marker {}: {error}",
                candidate.display()
            )
        })?;
        fs::remove_dir(&candidate).map_err(|error| {
            format!(
                "cannot remove recovered database quarantine directory {}: {error}",
                candidate.display()
            )
        })?;
    }
    Ok(())
}
fn quarantine_database(path: &Path) -> Result<PathBuf, String> {
    quarantine_database_with(path, |source, destination| fs::rename(source, destination))
}
fn quarantine_database_with(
    path: &Path,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("library.db");
    let stamp = reborn_observability::wall_ms();
    let mut quarantine = None;
    for suffix in 0..100 {
        let candidate = parent.join(format!("{name}.corrupt-{stamp}-{suffix}"));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                quarantine = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!("cannot create quarantine directory: {error}"));
            }
        }
    }
    let quarantine = quarantine.ok_or("cannot allocate unique quarantine directory")?;
    let marker = quarantine_marker(&quarantine);
    if let Err(error) = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .and_then(|mut file| {
            use std::io::Write;
            file.write_all(b"database quarantine is incomplete")?;
            file.sync_all()
        })
    {
        let _ = fs::remove_dir_all(&quarantine);
        return Err(format!("cannot mark quarantine transaction: {error}"));
    }
    let artifacts = [
        path.to_path_buf(),
        sidecar(path, "-wal"),
        sidecar(path, "-shm"),
    ];
    let mut moved = Vec::<(PathBuf, PathBuf)>::new();
    for source in artifacts {
        match fs::symlink_metadata(&source) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                let reason = format!(
                    "cannot inspect database artifact {}: {error}",
                    source.display()
                );
                let rollback_errors = restore_quarantine_moves(&moved, &mut rename);
                if rollback_errors.is_empty() {
                    let _ = fs::remove_dir_all(&quarantine);
                    return Err(format!(
                        "{reason}; previously moved artifacts were restored"
                    ));
                }
                return Err(format!(
                    "{reason}; rollback incomplete, evidence remains at {}: {}",
                    quarantine.display(),
                    rollback_errors.join("; ")
                ));
            }
        }
        let destination = quarantine.join(
            source
                .file_name()
                .ok_or("database artifact has no filename")?,
        );
        if let Err(error) = rename(&source, &destination) {
            let rollback_errors = restore_quarantine_moves(&moved, &mut rename);
            if rollback_errors.is_empty() {
                let _ = fs::remove_dir_all(&quarantine);
                return Err(format!(
                    "cannot quarantine {}: {error}; previously moved artifacts were restored",
                    source.display()
                ));
            }
            return Err(format!(
                "cannot quarantine {}: {error}; rollback incomplete, evidence remains at {}: {}",
                source.display(),
                quarantine.display(),
                rollback_errors.join("; ")
            ));
        }
        moved.push((source, destination));
    }
    if let Err(error) = fs::remove_file(&marker) {
        let rollback_errors = restore_quarantine_moves(&moved, &mut rename);
        if rollback_errors.is_empty() {
            let _ = fs::remove_dir_all(&quarantine);
            return Err(format!(
                "cannot finalize database quarantine: {error}; original artifacts were restored"
            ));
        }
        return Err(format!(
            "cannot finalize database quarantine: {error}; rollback incomplete, recoverable evidence remains at {}: {}",
            quarantine.display(),
            rollback_errors.join("; ")
        ));
    }
    Ok(quarantine)
}
/// Opens the library; a damaged one is set aside and begun anew.
fn open_library(path: &Path, log: &Observer) -> Result<Connection, OpenFailure> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| OpenFailure::Setup(e.to_string()))?;
    }
    recover_interrupted_quarantines(path).map_err(OpenFailure::Setup)?;
    let error = match open(path) {
        Err(error @ OpenFailure::Corrupt(_)) if path.exists() => open_message(error),
        opened => return opened,
    };
    let quarantined = quarantine_database(path).map_err(|quarantine_error| {
        OpenFailure::Setup(format!(
            "{error}; database quarantine failed: {quarantine_error}"
        ))
    })?;
    let connection = open(path).map_err(|rebuild| {
        OpenFailure::Setup(format!(
            "corrupt database was preserved at {}; clean database creation failed: {}",
            quarantined.display(),
            open_message(rebuild)
        ))
    })?;
    log.emit(
        Level::Warn,
        "database",
        "corrupt_quarantined",
        "Database was quarantined and recreated; media will be rescanned",
        None,
        json!({"error":error,"quarantined":quarantined}),
    );
    Ok(connection)
}
impl Database {
    pub fn spawn(path: PathBuf, log: Observer) -> Result<Self, String> {
        Self::serve(open_library(&path, &log).map_err(open_message)?, log)
    }
    fn serve(mut c: Connection, log: Observer) -> Result<Self, String> {
        let (tx, rx) = sync_channel(32);
        thread::Builder::new()
            .name("database".into())
            .spawn(move || {
                let mut generation = 0_i64;
                let mut active_scan: Option<(String, i64)> = None;
                let mut added = 0;
                log.health_set("database", HealthState::Ok, true, "schema ready");
                loop {
                    let idle = log.idle("database", 15);
                    let Ok(msg): Result<DbCommand, _> = rx.recv() else {
                        break;
                    };
                    drop(idle);
                    let now = Instant::now();
                    let command = msg.name();
                    let result: Result<(), String> = match msg {
                        DbCommand::Stop => break,
                        DbCommand::PrepareSleep(reply) => {
                            // FIFO delivery drains earlier commands. The caller
                            // already quiesced producers; a scan/transaction
                            // must explicitly finish before whole-system sleep.
                            let ready = if active_scan.is_none() && c.is_autocommit() {
                                Ok(())
                            } else {
                                Err("database_operation_active".into())
                            };
                            let _ = reply.try_send(ready);
                            Ok(())
                        }
                        DbCommand::Shutdown(reply) => {
                            let checkpoint = c
                                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                                    r.get::<_, i64>(0)
                                })
                                .map_err(err)
                                .and_then(|busy| {
                                    if busy == 0 {
                                        Ok(())
                                    } else {
                                        Err("checkpoint busy".into())
                                    }
                                });
                            let closed = c.close().map_err(|(_, e)| err(e));
                            let _ = reply.try_send(checkpoint.and(closed));
                            break;
                        }
                        DbCommand::Sources(sources) => update_sources(&mut c, &sources),
                        DbCommand::List(f, reply) => {
                            let _ = reply.try_send(list(&c, &f));
                            Ok(())
                        }
                        DbCommand::Catalog(reply) => {
                            // One album, one album artist in the lists (#45),
                            // worked out here, off the UI thread; the file
                            // keeps every song's own tags.
                            let mut tracks = catalog(&mut c);
                            if let Ok(tracks) = &mut tracks {
                                reborn_core::albums::unify_album_artists(tracks);
                                reborn_core::albums::mark_shared_folders(tracks);
                                reborn_core::albums::mark_covers(tracks);
                            }
                            let _ = reply.try_send(tracks);
                            Ok(())
                        }
                        DbCommand::Begin(source, reply) => {
                            generation += 1;
                            active_scan = None;
                            let r = c
                                .execute_batch(
                                    "DELETE FROM scan_seen; DELETE FROM scan_candidates;",
                                )
                                .map_err(err);
                            let r = r.and_then(|()| scan_serial(&c, &source).map_err(err));
                            if let Ok(serial) = r {
                                added = serial;
                                active_scan = Some((source, generation));
                            }
                            let r = r.map(|_| ());
                            // Nobody waits any more: no scan will follow.
                            if reply.try_send(r.clone().map(|()| generation)).is_err() {
                                active_scan = None;
                            }
                            r
                        }
                        DbCommand::EndScan(token) => {
                            active_scan.take_if(|(_, active)| *active == token);
                            Ok(())
                        }
                        DbCommand::Probe(source, token, files, reuse, reply) => {
                            let r = if active_scan.as_ref() == Some(&(source.clone(), token)) {
                                probe(&mut c, &source, &files, reuse)
                            } else {
                                Err("scan superseded".into())
                            };
                            let _ = reply.try_send(r.clone());
                            r.map(|_| ())
                        }
                        DbCommand::Batch(mut v, token, reply) => {
                            v.iter_mut().for_each(|t| t.added = added);
                            let r = if active_scan.as_ref().is_some_and(|(source, active)| {
                                *active == token && v.iter().all(|t| &t.source_id == source)
                            }) {
                                batch_tracked(&mut c, v, token, true)
                            } else {
                                Err("scan superseded".into())
                            };
                            let _ = reply.try_send(r.clone());
                            r
                        }
                        DbCommand::Retain(source, token, paths, reply) => {
                            let r = if active_scan.as_ref() == Some(&(source.clone(), token)) {
                                retain(&mut c, &source, &paths)
                            } else {
                                Err("scan superseded".into())
                            };
                            let _ = reply.try_send(r.clone());
                            r
                        }
                        DbCommand::Finish(source, token, complete, reply) => {
                            let r = if active_scan.as_ref() == Some(&(source.id.clone(), token)) {
                                finish(&mut c, &source, complete)
                            } else {
                                Err("scan superseded".into())
                            };
                            active_scan = None;
                            let _ = reply.try_send(r.clone());
                            if let Ok(n) = c.query_row(
                                "SELECT count(*) FROM tracks WHERE deleted=0",
                                [],
                                |r| r.get::<_, i64>(0),
                            ) {
                                log.gauge("library_tracks", n as f64);
                            }
                            r.map(|_| ())
                        }
                        DbCommand::Folders(source, free, reply) => {
                            let r = folders(&c, &source, free);
                            let _ = reply.try_send(r.clone());
                            r.map(|_| ())
                        }
                        DbCommand::SeenFolders(source, token, paths, reply) => {
                            let r = if active_scan.as_ref() == Some(&(source.clone(), token)) {
                                seen_folders(&mut c, &source, &paths)
                            } else {
                                Err("scan superseded".into())
                            };
                            let _ = reply.try_send(r.clone());
                            r
                        }
                        DbCommand::SaveFolders(source, walked) => {
                            save_folders(&mut c, &source, walked)
                        }
                        DbCommand::DoubtUnreadable(source) => doubt_unreadable(&c, &source),
                        DbCommand::Test(reply) => {
                            let _ = reply.try_send(validate(&c));
                            Ok(())
                        }
                        #[cfg(test)]
                        DbCommand::TestSql(sql, reply) => {
                            let r = c.execute_batch(&sql).map_err(err);
                            let _ = reply.try_send(r.clone());
                            r
                        }
                    };
                    let took = now.elapsed().as_secs_f64() * 1000.;
                    log.gauge("database_query_latency_ms", took);
                    if took > SLOW_QUERY_MS {
                        log.emit(
                            Level::Warn,
                            "database",
                            "slow_query",
                            command,
                            None,
                            json!({"ms":took.round()}),
                        );
                    }
                    if let Err(e) = result {
                        log.health_set("database", HealthState::Failed, true, &e);
                        log.emit(
                            Level::Error,
                            "database",
                            "operation_failed",
                            &e,
                            None,
                            json!({"recovery_attempted":false}),
                        );
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { tx })
    }
    pub fn sources(&self, s: Vec<Source>) -> Result<(), String> {
        self.tx
            .try_send(DbCommand::Sources(s))
            .map_err(|e| e.to_string())
    }
    pub fn list(&self, f: Filter) -> Result<Receiver<Result<Vec<Track>, String>>, String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .try_send(DbCommand::List(f, tx))
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
    pub fn test(&self) -> Result<Receiver<Result<serde_json::Value, String>>, String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .try_send(DbCommand::Test(tx))
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
    #[cfg(test)]
    fn execute_test_sql(&self, sql: String) -> Result<(), String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .send(DbCommand::TestSql(sql, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|e| e.to_string())?
    }
    /// Product v2 owns one resident catalog; SQL and its row batches remain on
    /// the existing worker. Return a coherent snapshot, never a silent 20k slice.
    pub fn catalog(&self) -> Result<Receiver<Result<Vec<Track>, String>>, String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .try_send(DbCommand::Catalog(tx))
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
    fn begin_scan(&self, source: String) -> Result<i64, String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .send(DbCommand::Begin(source, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|e| e.to_string())?
    }
    fn probe(
        &self,
        source: String,
        token: i64,
        files: Vec<FileStamp>,
        reuse: bool,
    ) -> Result<Vec<bool>, String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .send(DbCommand::Probe(source, token, files, reuse, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|e| e.to_string())?
    }
    fn folders(&self, source: String, free: u64) -> Result<Option<Vec<Folder>>, String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .send(DbCommand::Folders(source, free, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|e| e.to_string())?
    }
    /// The next scan reads the folders of `source` again that hold a file it could not open.
    fn doubt_unreadable(&self, source: String) -> Result<(), String> {
        let command = DbCommand::DoubtUnreadable(source);
        self.tx.send(command).map_err(|e| e.to_string())
    }
    fn seen_folders(&self, source: String, token: i64, paths: Vec<String>) -> Result<(), String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .send(DbCommand::SeenFolders(source, token, paths, tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|e| e.to_string())?
    }
    fn save_folders(
        &self,
        source: String,
        walked: Option<(u64, Vec<Folder>)>,
    ) -> Result<(), String> {
        self.tx
            .send(DbCommand::SaveFolders(source, walked))
            .map_err(|e| e.to_string())
    }
    pub fn stop(&self) {
        let _ = self.tx.try_send(DbCommand::Stop);
    }
    /// Drain earlier work after producers have stopped submitting mutations.
    /// The normal filesystem sync preserves SQLite's committed WAL; no extra
    /// checkpoint or recurring disk write is introduced merely to sleep.
    pub fn prepare_sleep(&self, timeout: Duration) -> Result<(), String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .try_send(DbCommand::PrepareSleep(tx))
            .map_err(|e| format!("database sleep queue: {e}"))?;
        rx.recv_timeout(timeout)
            .map_err(|e| format!("database sleep barrier: {e}"))?
    }
    pub fn shutdown(&self, timeout: Duration) -> Result<(), String> {
        let (tx, rx) = sync_channel(1);
        self.tx
            .try_send(DbCommand::Shutdown(tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(timeout)
            .map_err(|e| format!("database shutdown: {e}"))?
    }
}
/// Folders macOS keeps on removable media (search index, change log, bin).
/// They never hold the owner's music and are often unreadable.
/// A folder the scan skips: hidden or a system folder (`playlists::hidden_or_system`, #258).
pub fn system_folder(name: &std::ffi::OsStr) -> bool {
    reborn_platform::playlists::hidden_or_system(&name.to_string_lossy())
}
pub fn unchanged(old: &Track, size: u64, mtime: i64) -> bool {
    old.size == size && old.mtime == mtime
}
/// The mount `path` is on, as a card's `Source` names it.
pub fn mount_id(path: &Path) -> Option<u64> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    mount_id_for_path(path, &mountinfo)
}
fn mount_id_for_path(path: &Path, mountinfo: &str) -> Option<u64> {
    mount_for_path(path, mountinfo).map(|(id, _)| id)
}
/// The mount holding `path`: its id and filesystem type.
fn mount_for_path(path: &Path, mountinfo: &str) -> Option<(u64, String)> {
    mountinfo
        .lines()
        .filter_map(|line| {
            let (mount, rest) = line.split_once(" - ")?;
            let filesystem = rest.split_whitespace().next()?.to_owned();
            let fields = mount.split_whitespace().collect::<Vec<_>>();
            let id = fields.first()?.parse::<u64>().ok()?;
            let mount_path = fields
                .get(4)?
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\");
            let mount_path = Path::new(&mount_path);
            path.starts_with(mount_path).then_some((
                mount_path.components().count(),
                id,
                filesystem,
            ))
        })
        .max_by_key(|(length, _, _)| *length)
        .map(|(_, id, filesystem)| (id, filesystem))
}
/// Free bytes of the storage at `root` when a quick scan may trust its folder
/// times, else None (every folder is read). Linux updates a folder's time when
/// an entry is added, removed or renamed in it; other systems writing to a
/// card may not, so the free space must be unchanged as well. exFAT counts it
/// from the card's own allocation bitmap at mount and ext4 keeps exact
/// counters, whoever wrote last. FAT32 keeps a free count (FSInfo) that other
/// systems often leave stale, so a FAT32 card is always walked whole.
fn quick_fingerprint(root: &Path) -> Option<u64> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let (_, filesystem) = mount_for_path(root, &mountinfo)?;
    if !matches!(filesystem.as_str(), "exfat" | "ext4") {
        return None;
    }
    reborn_platform::free_bytes(root).ok()
}
fn sd_id_matches_uuid(id: &str, uuid: &str) -> bool {
    let base = format!("uuid:{uuid}");
    id == base
        || id
            .strip_prefix(&format!("{base}:cid:"))
            .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
}
fn source_identity_matches_at(source: &Source, mountinfo: &str) -> bool {
    match &source.kind {
        MediaSource::Internal => true,
        MediaSource::SdCard(uuid) => {
            sd_id_matches_uuid(&source.id, uuid)
                && !uuid.starts_with("device:")
                && source.mount_id.is_some_and(|expected| {
                    mount_id_for_path(&source.root, mountinfo) == Some(expected)
                })
        }
    }
}
fn source_identity_is_current(source: &Source) -> bool {
    if matches!(&source.kind, MediaSource::Internal) {
        return true;
    }
    fs::read_to_string("/proc/self/mountinfo")
        .is_ok_and(|mountinfo| source_identity_matches_at(source, &mountinfo))
}
/// How a scan treats what is already indexed; the most thorough first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ScanMode {
    /// Every file is read again (Rebuild Library).
    Rebuild,
    /// Every folder is read; unchanged files keep their rows (Scan for Music).
    Walk,
    /// Like Walk, but a folder whose modification time is unchanged since the
    /// last complete walk is not read again while the storage's free space is
    /// exactly as then (`quick_fingerprint`). Edits on a computer that keep
    /// a file within its clusters (most tag edits) show after Scan for Music.
    Quick,
}
/// A scan to run. `retry`: open the internal files again that could not be opened.
struct Order {
    sources: Vec<Source>,
    mode: ScanMode,
    retry: bool,
    at: Instant,
}
/// Internal storage while its files may not be the player's yet.
#[derive(Default)]
struct Internal {
    held: bool,
    /// The scan it is owed.
    owed: Option<ScanMode>,
}
pub struct Scanner {
    tx: SyncSender<Order>,
    pub results: Receiver<Result<ScanMetrics, String>>,
    cancel: Arc<AtomicBool>,
    prepared: Arc<AtomicBool>,
    pending: Arc<AtomicUsize>,
    internal: Mutex<Internal>,
    begun: AtomicU64,
}
impl Scanner {
    pub fn spawn(db: Database, log: Observer) -> Result<Self, String> {
        Self::spawn_with(db, log, tag_helper::Helpers::default())
    }
    /// Tags are read in helper processes: a file that crashes the reader costs that file only.
    pub fn spawn_with(
        db: Database,
        log: Observer,
        mut helpers: tag_helper::Helpers,
    ) -> Result<Self, String> {
        let (tx, rx) = sync_channel::<Order>(1);
        let (rt, rr) = sync_channel(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let prepared = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(AtomicUsize::new(0));
        let running = pending.clone();
        thread::Builder::new()
            .name("scanner".into())
            .spawn(move || {
                let mut unreadable = Unreadable::default();
                let mut mounts = Mounts::default();
                while !stop.load(Ordering::Relaxed) {
                    let idle = log.idle("scanner", 30);
                    let Ok(order) = rx.recv() else {
                        break;
                    };
                    drop(idle);
                    if order.retry {
                        forget_unreadable(&db, &order.sources, &mut unreadable);
                    }
                    for id in mounts.gone(&order.sources) {
                        forget_doubtful(&db, id, order.at, &mut unreadable);
                    }
                    let result = scan_with(
                        &db,
                        &order.sources,
                        &log,
                        &stop,
                        source_identity_is_current,
                        order.mode,
                        quick_fingerprint,
                        &mut unreadable,
                        &mut helpers,
                    );
                    let _ = rt.try_send(result);
                    running.fetch_sub(1, Ordering::AcqRel);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx,
            results: rr,
            cancel,
            prepared,
            pending,
            internal: Mutex::default(),
            begun: AtomicU64::new(0),
        })
    }
    /// Automatic incremental scan (start, storage change, after a USB copy):
    /// unchanged folders and files keep their indexed metadata (`ScanMode::Quick`).
    pub fn scan(&self, s: Vec<Source>) -> Result<(), String> {
        self.submit(s, ScanMode::Quick)
    }
    /// Scan for Music: every folder is read; unchanged files keep their metadata.
    pub fn scan_all(&self, s: Vec<Source>) -> Result<(), String> {
        self.submit(s, ScanMode::Walk)
    }
    /// Rebuild every supported file, preserving rows until replacement publication.
    pub fn rebuild(&self, s: Vec<Source>) -> Result<(), String> {
        self.submit(s, ScanMode::Rebuild)
    }
    fn submit(&self, sources: Vec<Source>, mode: ScanMode) -> Result<(), String> {
        if self.prepared.load(Ordering::Acquire) {
            return Err("sleep_operation_in_progress".into());
        }
        self.pending.fetch_add(1, Ordering::AcqRel);
        if self.prepared.load(Ordering::Acquire) {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            return Err("sleep_operation_in_progress".into());
        }
        let sent = self.send(sources, mode);
        if sent != Ok(true) {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
        sent.map(drop)
    }
    /// Whether a scan was handed over: held, internal storage is left out and owed one.
    fn send(&self, sources: Vec<Source>, mode: ScanMode) -> Result<bool, String> {
        let mut internal = self.internal();
        let has_internal = sources.iter().any(is_internal);
        let waits = internal.held && has_internal;
        let thorough = internal.owed.map_or(mode, |owed| owed.min(mode));
        let mut order = Order {
            sources,
            mode,
            retry: false,
            at: Instant::now(),
        };
        if waits {
            order.sources.retain(|source| !is_internal(source));
            // The card is read again with the scan owed: not every file of it twice.
            order.mode = mode.max(ScanMode::Walk);
        } else if !internal.held {
            order.mode = thorough;
            order.retry = internal.owed.is_some();
        }
        let sends = !waits || !order.sources.is_empty();
        if sends {
            self.tx.try_send(order).map_err(|_| "scanner busy")?;
        }
        if waits {
            internal.owed = Some(thorough);
        } else if !internal.held {
            internal.owed = None;
        }
        let begins = u64::from(has_internal && !waits);
        self.begun.fetch_add(begins, Ordering::AcqRel);
        Ok(sends)
    }
    fn internal(&self) -> MutexGuard<'_, Internal> {
        self.internal.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// While `held`, scans of internal storage wait: the first one after it does for all of them.
    pub fn hold(&self, held: bool) {
        self.internal().held = held;
    }
    /// Internal storage needs a scan that opens again what could not be opened.
    pub fn owe(&self) {
        self.internal().owed.get_or_insert(ScanMode::Quick);
    }
    /// A scan of internal storage waits.
    pub fn owes(&self) -> bool {
        self.internal().owed.is_some()
    }
    /// How many scans of internal storage have begun.
    pub fn internal_scans(&self) -> u64 {
        self.begun.load(Ordering::Acquire)
    }
    /// No scan runs or stands in line.
    pub fn idle(&self) -> bool {
        self.pending.load(Ordering::Acquire) == 0
    }
    pub fn quiesce(&self) -> bool {
        self.prepared.store(true, Ordering::Release);
        self.pending.load(Ordering::Acquire) == 0
    }
    pub fn resume(&self) {
        self.prepared.store(false, Ordering::Release);
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
/// A log event holds 4096 bytes, and only ten equal ones are kept in ten seconds.
const NAMED_LINES: usize = 8;
const NAMED_BYTES: usize = 3000;
/// The songs a scan could not read, by name.
fn name_failed(log: &Observer, id: u64, source: &Source, failed: &[UnreadableKey]) {
    let (mut lines, mut line, mut bytes, mut named) = (Vec::new(), Vec::new(), 0, 0);
    for (_, path, ..) in failed {
        let name = path.strip_prefix(&source.root).unwrap_or(path);
        let name = json!(name.to_string_lossy());
        let size = name.to_string().len() + 1;
        if bytes > 0 && bytes + size > NAMED_BYTES {
            lines.push(std::mem::take(&mut line));
            bytes = 0;
            if lines.len() == NAMED_LINES {
                break;
            }
        }
        bytes += size;
        named += 1;
        line.push(name);
    }
    lines.push(line);
    for files in lines.iter().filter(|files| !files.is_empty()) {
        log.emit(
            Level::Info,
            "scanner",
            "files_failed",
            "Files this scan could not read",
            Some(id),
            json!({"source":source.id,"files":files,"not_named":failed.len() - named}),
        );
    }
}

/// A pulled card gives read errors before its mount is gone: a file that failed this shortly
/// before is opened again when the card is back. One that failed earlier is broken.
const DOUBTFUL: Duration = Duration::from_secs(30);
/// The mount each source had in the last scan.
#[derive(Default)]
struct Mounts(HashMap<String, Option<u64>>);
impl Mounts {
    /// The sources that left, or left and came back, since the last scan.
    fn gone(&mut self, sources: &[Source]) -> Vec<String> {
        let now: HashMap<_, _> = sources
            .iter()
            .filter(|s| s.online)
            .map(|s| (s.id.clone(), s.mount_id))
            .collect();
        let before = std::mem::replace(&mut self.0, now);
        let left = |(id, mount): &(String, _)| self.0.get(id) != Some(mount);
        before.into_iter().filter(left).map(|(id, _)| id).collect()
    }
}
fn forget_doubtful(db: &Database, source: String, left: Instant, unreadable: &mut Unreadable) {
    let known = unreadable.len();
    unreadable.retain(|(id, ..), failed| *id != source || *failed + DOUBTFUL < left);
    if unreadable.len() < known {
        // A database that fails here fails the scan too.
        let _ = db.doubt_unreadable(source);
    }
}
/// The internal files that could not be opened are opened by the next scan.
fn forget_unreadable(db: &Database, sources: &[Source], unreadable: &mut Unreadable) {
    for source in sources.iter().filter(|source| is_internal(source)) {
        unreadable.retain(|(id, ..), _| *id != source.id);
        // A database that fails here fails the scan too.
        let _ = db.doubt_unreadable(source.id.clone());
    }
}
fn is_internal(source: &Source) -> bool {
    source.kind == MediaSource::Internal
}
fn same_file(before: &fs::Metadata, after: &fs::Metadata) -> bool {
    before.dev() == after.dev()
        && before.ino() == after.ino()
        && before.len() == after.len()
        && before.mtime() == after.mtime()
        && before.mtime_nsec() == after.mtime_nsec()
        && before.ctime() == after.ctime()
        && before.ctime_nsec() == after.ctime_nsec()
}
/// Files (source, path, size, mtime) that FFmpeg could not open during this
/// process: an incremental scan does not open them again until they change.
/// A rebuild retries every file.
type UnreadableKey = (String, PathBuf, u64, i64);
type Unreadable = HashMap<UnreadableKey, Instant>;
enum Decoded {
    Track(Box<Track>),
    /// The file changed while it was read: try again on the next scan.
    Changed,
    Unreadable,
}
/// One file's tags, read off the scanner thread (`read_parallel`, `tag_helper`).
#[derive(Serialize, Deserialize)]
enum TagRead {
    Parsed {
        metadata: Box<reborn_media::Metadata>,
        elapsed_us: u64,
        /// The file changed while it was read.
        changed: bool,
    },
    Failed {
        error: String,
        elapsed_us: u64,
    },
    /// Not about this file (no cancel token): ends the batch, as before.
    Fatal(String),
    /// A bug while reading this file: it counts as unreadable.
    Panicked,
    /// Never opened (the storage went, too many crashes): try again on the next scan.
    Unread,
}
/// A file whose tags are to be read, and where to open it.
type Pending = (FileStamp, UnreadableKey, PathBuf);

fn changed_since(path: &Path, before: Option<&fs::Metadata>) -> bool {
    !before.is_some_and(|before| fs::metadata(path).is_ok_and(|after| same_file(before, &after)))
}

/// Open `path`, take its tags and close it; touches nothing shared.
fn read_tags(path: &Path, before: Option<&fs::Metadata>) -> TagRead {
    let cancel = match Cancel::new() {
        Ok(cancel) => cancel,
        Err(error) => return TagRead::Fatal(error),
    };
    let started = Instant::now();
    let parsed = MediaFile::open(path, cancel);
    let elapsed_us = started.elapsed().as_micros() as u64;
    match parsed {
        Ok(mut media) => {
            let mut metadata = Box::new(std::mem::take(&mut media.metadata));
            if metadata.codec == "mp3" && metadata.tag_rating.is_none() {
                metadata.tag_rating = reborn_media::id3_rating(path);
            }
            TagRead::Parsed {
                metadata,
                elapsed_us,
                changed: changed_since(path, before),
            }
        }
        Err(error) => TagRead::Failed { error, elapsed_us },
    }
}

/// Tag reads for a new library (28 600 songs: about 35 ms each, 12 minutes on
/// one core) spread over the cores the scan lease brought online, one left
/// for the UI and playback. Read after the lease: an idle player has parked
/// every core but CPU0.
fn scan_workers() -> usize {
    thread::available_parallelism()
        .map_or(1, |n| n.get())
        .saturating_sub(1)
        .clamp(1, 3)
}

/// An MP4 (a long M4B audiobook) at least this large builds a frame index of
/// tens of MB while its tags are read (24 bytes a frame, ≈140 MB at peak for
/// 10 h); such files are read one at a time, never three at once.
const HEAVY_MP4_BYTES: u64 = 64 * 1024 * 1024;
fn heavy_mp4(path: &Path, bytes: u64) -> bool {
    bytes >= HEAVY_MP4_BYTES
        && path.extension().is_some_and(|e| {
            ["m4a", "m4b", "mp4"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        })
}

/// `read_tags` for every pending file on up to `workers` threads, results in
/// input order. Workers run at a lower priority than playback and the UI.
fn read_parallel(pending: &[Pending], workers: usize, stop: &AtomicBool) -> Vec<TagRead> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<TagRead>>> = pending.iter().map(|_| Mutex::new(None)).collect();
    let heavy = Mutex::new(());
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= pending.len() || stop.load(Ordering::Relaxed) {
            break;
        }
        let (file, _, path) = &pending[i];
        let _alone =
            heavy_mp4(path, file.size).then(|| heavy.lock().unwrap_or_else(|e| e.into_inner()));
        let read = reborn_observability::isolated(|| read_tags(path, file.metadata.as_ref()))
            .unwrap_or(TagRead::Panicked);
        *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(read);
    };
    match workers.min(pending.len()) {
        0 => {}
        1 => work(),
        n => thread::scope(|scope| {
            for _ in 0..n {
                scope.spawn(|| {
                    reborn_platform::lower_thread_priority();
                    work()
                });
            }
        }),
    }
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or(TagRead::Panicked)
        })
        .collect()
}

struct ScanBatch<'a, 'b> {
    db: &'a Database,
    source: &'a Source,
    token: i64,
    pinned_root: &'a Path,
    reuse: bool,
    stats: &'a mut ScanMetrics,
    complete: &'a mut bool,
    log: &'a Observer,
    id: u64,
    stop: &'a AtomicBool,
    unreadable: &'a mut Unreadable,
    /// Files that failed in this scan: remembered once the storage is known to be still there.
    failed: &'a mut Vec<UnreadableKey>,
    /// Unreadable files per folder, for the folder records (`Folder`).
    unreadable_in: &'a mut HashMap<PathBuf, Vec<String>>,
    reader: &'a mut tag_helper::TagReader<'b>,
}
impl ScanBatch<'_, '_> {
    fn process(&mut self, files: Vec<FileStamp>) -> Result<(), String> {
        let started = Instant::now();
        let reused = self.db.probe(
            self.source.id.clone(),
            self.token,
            files.clone(),
            self.reuse,
        )?;
        self.stats.db_us += started.elapsed().as_micros() as u64;
        let mut changes = Vec::new();
        let mut retained = Vec::new();
        let mut pending = Vec::new();
        for (file, reuse) in files.into_iter().zip(reused) {
            if self.stop.load(Ordering::Relaxed) {
                return Err("scan cancelled".into());
            }
            if reuse {
                self.stats.reused += 1;
                continue;
            }
            let key = (
                self.source.id.clone(),
                file.path.clone(),
                file.size,
                file.mtime,
            );
            if self.reuse && self.unreadable.contains_key(&key) {
                self.stats.unreadable += 1;
                self.count_unreadable(&file.path);
                retained.push(file.path);
                continue;
            }
            let path = self.pinned_root.join(
                file.path
                    .strip_prefix(&self.source.root)
                    .map_err(|e| e.to_string())?,
            );
            pending.push((file, key, path));
        }
        // Tags are read on several cores; the results are applied in file order.
        let here = || source_identity_is_current(self.source);
        let reads = self.reader.read(&pending, self.stop, &here);
        self.stats.helper_starts = self.reader.starts();
        if self.stop.load(Ordering::Relaxed) {
            return Err("scan cancelled".into());
        }
        for ((file, key, _), read) in pending.into_iter().zip(reads) {
            // A bug on one odd file makes it unreadable, not the player.
            let decoded = match read {
                TagRead::Panicked => Ok(Decoded::Unreadable),
                read => self.apply(&file, read),
            };
            match decoded? {
                Decoded::Track(track) => {
                    self.unreadable.remove(&key);
                    changes.push(*track);
                }
                Decoded::Changed => {}
                Decoded::Unreadable => {
                    self.stats.unreadable += 1;
                    self.count_unreadable(&file.path);
                    self.unreadable.remove(&key);
                    self.failed.push(key);
                    retained.push(file.path);
                }
            }
        }
        if !retained.is_empty() {
            let (reply, result) = sync_channel(1);
            self.db
                .tx
                .send(DbCommand::Retain(
                    self.source.id.clone(),
                    self.token,
                    retained,
                    reply,
                ))
                .map_err(|e| e.to_string())?;
            result
                .recv_timeout(Duration::from_secs(15))
                .map_err(|e| e.to_string())??;
        }
        if !changes.is_empty() {
            // Decoder reads may outlive media removal. Recheck immediately
            // before publishing; Finish independently rechecks before pruning.
            if !source_identity_is_current(self.source) {
                *self.complete = false;
                self.stats.failures += 1;
                return Ok(());
            }
            let started = Instant::now();
            let (reply, result) = sync_channel(1);
            self.db
                .tx
                .send(DbCommand::Batch(changes, self.token, reply))
                .map_err(|e| e.to_string())?;
            result
                .recv_timeout(Duration::from_secs(15))
                .map_err(|e| e.to_string())??;
            self.stats.db_us += started.elapsed().as_micros() as u64;
        }
        Ok(())
    }
    fn count_unreadable(&mut self, path: &Path) {
        self.stats.unread_files.push(path.to_path_buf());
        if let Some(folder) = path.parent() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.unreadable_in
                .entry(folder.to_path_buf())
                .or_default()
                .push(name.into_owned());
        }
    }
    /// Account for one file's `read_tags` result and turn it into a track.
    fn apply(&mut self, file: &FileStamp, read: TagRead) -> Result<Decoded, String> {
        let logical_path = &file.path;
        let size = file.size;
        let mtime = file.mtime;
        let (parsed, elapsed_us) = match read {
            TagRead::Parsed {
                metadata,
                elapsed_us,
                changed,
            } => (Ok((metadata, changed)), elapsed_us),
            TagRead::Failed { error, elapsed_us } => (Err(error), elapsed_us),
            TagRead::Fatal(error) => return Err(error),
            TagRead::Panicked => return Ok(Decoded::Unreadable),
            TagRead::Unread => {
                *self.complete = false;
                self.stats.failures += 1;
                return Ok(Decoded::Changed);
            }
        };
        self.stats.metadata_us += elapsed_us;
        let track = match parsed {
            Ok((m, changed)) => {
                self.stats.ffmpeg_open_us += m.open_us;
                self.stats.ffmpeg_probe_us += m.probe_us;
                self.stats.ffmpeg_info_runs += m.info_runs as u64;
                self.stats.ffmpeg_io_bytes += m.io_bytes;
                if changed {
                    *self.complete = false;
                    self.stats.failures += 1;
                    return Ok(Decoded::Changed);
                }
                self.stats.rescanned += 1;
                let filename = logical_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                Track {
                    id: 0,
                    source_id: self.source.id.clone(),
                    path: logical_path.to_path_buf(),
                    filename: filename.clone(),
                    size,
                    mtime,
                    title: if m.title.is_empty() {
                        filename
                    } else {
                        m.title
                    },
                    artist: m.artist,
                    album: m.album,
                    album_artist: m.album_artist,
                    track: m.track,
                    disc: m.disc,
                    duration_ms: m.duration_ms,
                    codec: m.codec,
                    sample_rate: m.sample_rate,
                    channels: m.channels,
                    bitrate: m.bitrate,
                    artwork: m.artwork,
                    online: true,
                    genre: m.genre.trim().to_owned(),
                    year: year_of(&m.date),
                    series: m.series.trim().to_owned(),
                    series_part: m.series_part.trim().to_owned(),
                    composer: m.composer.trim().to_owned(),
                    compilation: m.compilation,
                    tag_rating: m.tag_rating,
                    // Not stored: `from_row` derives it when the catalog loads.
                    book: false,
                    podcast: false,
                    own_album_artist: None,
                    added: 0,
                    shared_folder: false,
                    album_covers: None,
                }
            }
            Err(e) => {
                self.log.add("library_scan_errors", 1.);
                self.log.emit(
                    Level::Warn,
                    "scanner",
                    "file_failed",
                    &e,
                    Some(self.id),
                    json!({"path":logical_path.to_string_lossy(),"recovery":"retain_source_rows",
                        // The path never leaves the player; the kind of file may.
                        "extension":Path::new(&logical_path).extension()
                            .map(|e| e.to_string_lossy().to_lowercase())}),
                );
                return Ok(Decoded::Unreadable);
            }
        };
        Ok(Decoded::Track(Box::new(track)))
    }
}
#[cfg(test)]
fn scan_sources_with_identity(
    db: &Database,
    sources: &[Source],
    log: &Observer,
    stop: &AtomicBool,
    identity_is_current: impl Fn(&Source) -> bool,
) -> Result<ScanMetrics, String> {
    scan_sources_with_identity_and_reuse(
        db,
        sources,
        log,
        stop,
        identity_is_current,
        true,
        &mut Unreadable::default(),
    )
}
#[cfg(test)]
fn scan_sources_with_identity_and_reuse(
    db: &Database,
    sources: &[Source],
    log: &Observer,
    stop: &AtomicBool,
    identity_is_current: impl Fn(&Source) -> bool,
    reuse: bool,
    unreadable: &mut Unreadable,
) -> Result<ScanMetrics, String> {
    let mode = if reuse {
        ScanMode::Walk
    } else {
        ScanMode::Rebuild
    };
    scan_sources(
        db,
        sources,
        log,
        stop,
        identity_is_current,
        mode,
        |_| None,
        unreadable,
    )
}
/// A directory being walked: its entries, or (unchanged since the last
/// complete walk) its recorded subfolders.
enum Listing {
    Read(fs::ReadDir),
    Known(std::vec::IntoIter<String>),
}
struct Frame {
    listing: Listing,
    depth: usize,
    /// Its record in `FolderWalk::walked`.
    folder: usize,
}
/// The folder records of one storage: those the last complete walk left
/// (quick scan only) and those of this walk.
#[derive(Default)]
struct FolderWalk {
    known: HashMap<String, Folder>,
    children: HashMap<String, Vec<String>>,
    walked: Vec<Folder>,
    /// Skipped folders whose rows are not yet marked seen.
    skipped: Vec<String>,
}
impl FolderWalk {
    fn new(known: Vec<Folder>) -> Self {
        let mut walk = Self::default();
        for folder in known {
            walk.children
                .entry(folder.parent.clone())
                .or_default()
                .push(folder.path.clone());
            walk.known.insert(folder.path.clone(), folder);
        }
        walk
    }
    /// Start the folder `logical` (at `physical`): its time first, then its
    /// record when the time is unchanged, else its entries. None: unreadable.
    fn enter(
        &mut self,
        physical: &Path,
        logical: &Path,
        parent: &str,
        depth: usize,
        stats: &mut ScanMetrics,
        playlists: &mut Vec<PathBuf>,
    ) -> Option<Frame> {
        let mtime = file_mtime(&fs::metadata(physical).ok()?)?;
        let path = logical.to_string_lossy().into_owned();
        let folder = self.walked.len();
        let counted = |known: &&Folder| {
            known.mtime == mtime && known.unplayable.is_some() && known.names_unread()
        };
        if let Some(known) = self.known.get(&path).filter(counted) {
            if let Some(counts) = &known.unplayable {
                unplayable::add(&mut stats.unplayable, counts);
            }
            stats.discovered += known.files;
            stats.reused += known.files.saturating_sub(known.unreadable);
            stats.unreadable += known.unreadable;
            let unread = known.unread.iter().flatten();
            stats.unread_files.extend(unread.map(|f| logical.join(f)));
            stats.folders_skipped += 1;
            for playlist in &known.playlists {
                if playlists.len() < reborn_platform::playlists::MAX_PLAYLISTS {
                    playlists.push(PathBuf::from(playlist));
                }
            }
            let children = self.children.get(&path).cloned().unwrap_or_default();
            self.walked.push(Folder {
                parent: parent.to_owned(),
                ..known.clone()
            });
            self.skipped.push(path);
            return Some(Frame {
                listing: Listing::Known(children.into_iter()),
                depth,
                folder,
            });
        }
        let entries = fs::read_dir(physical).ok()?;
        self.walked.push(Folder {
            path,
            parent: parent.to_owned(),
            mtime,
            unplayable: Some(unplayable::Counts::new()),
            ..Default::default()
        });
        Some(Frame {
            listing: Listing::Read(entries),
            depth,
            folder,
        })
    }
}
enum Entry {
    /// A recorded subfolder of an unchanged folder (logical path).
    Known(String),
    Read(fs::DirEntry),
}
/// A scan left early must not stay open in the database worker: an open scan refuses sleep.
struct OpenScan<'a> {
    db: &'a Database,
    token: i64,
}
impl Drop for OpenScan<'_> {
    fn drop(&mut self) {
        let _ = self.db.tx.send(DbCommand::EndScan(self.token));
    }
}
#[allow(clippy::too_many_arguments)]
fn scan_with(
    db: &Database,
    sources: &[Source],
    log: &Observer,
    stop: &AtomicBool,
    identity_is_current: impl Fn(&Source) -> bool,
    mode: ScanMode,
    fingerprint: impl Fn(&Path) -> Option<u64>,
    unreadable: &mut Unreadable,
    helpers: &mut tag_helper::Helpers,
) -> Result<ScanMetrics, String> {
    let reuse = mode != ScanMode::Rebuild;
    let mut workload = reborn_platform::workload::CpuWorkloadLease::acquire_workload_hint(
        reborn_platform::workload::Class::LibraryScan,
    );
    let mut reader = tag_helper::TagReader::new(helpers, scan_workers(), log);
    let start = Instant::now();
    let id = log.correlation();
    let mut stats = ScanMetrics {
        complete: true,
        ..Default::default()
    };
    log.emit(
        Level::Info,
        "scanner",
        "scan_started",
        if reuse {
            "Incremental library scan"
        } else {
            "Full library rebuild"
        },
        Some(id),
        json!({"sources":sources.len(),"reuse":reuse,"mode":format!("{mode:?}")}),
    );
    for source in sources.iter().filter(|s| s.online) {
        if !identity_is_current(source) {
            stats.complete = false;
            stats.failures += 1;
            continue;
        }
        let root_handle = match fs::File::open(&source.root) {
            Ok(handle) => handle,
            Err(_) => {
                stats.complete = false;
                stats.failures += 1;
                continue;
            }
        };
        // Traverse through the open directory descriptor so a path reused by
        // a replacement mount cannot redirect in-flight reads to another FS.
        let pinned_root = PathBuf::from(format!("/proc/self/fd/{}", root_handle.as_raw_fd()));
        if !identity_is_current(source) {
            stats.complete = false;
            stats.failures += 1;
            continue;
        }
        // Taken before the walk: a change while it runs makes the next scan a walk.
        let free = fingerprint(&source.root);
        let mut walk = match (mode, free) {
            // Without a usable record the walk reads every folder.
            (ScanMode::Quick, Some(free)) => FolderWalk::new(
                db.folders(source.id.clone(), free)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
            ),
            _ => FolderWalk::default(),
        };
        stats.quick |= !walk.known.is_empty();
        let seen = db.begin_scan(source.id.clone())?;
        let _open = OpenScan { db, token: seen };
        let mut unreadable_in = HashMap::new();
        let mut failed = Vec::new();
        let mut batch_items = Vec::with_capacity(64);
        let mut complete = true;
        let mut playlists = vec![];
        let mut directories = match walk.enter(
            &pinned_root,
            &source.root,
            "",
            0,
            &mut stats,
            &mut playlists,
        ) {
            Some(frame) => vec![frame],
            None => {
                stats.complete = false;
                stats.failures += 1;
                continue;
            }
        };
        while let Some(frame) = directories.last_mut() {
            workload.renew();
            log.heartbeat("scanner", 30);
            if stop.load(Ordering::Relaxed) {
                return Err("scan cancelled".into());
            }
            let depth = frame.depth;
            let folder = frame.folder;
            let next = match &mut frame.listing {
                Listing::Known(children) => children.next().map(Entry::Known),
                Listing::Read(entries) => match entries.next() {
                    Some(Ok(entry)) => Some(Entry::Read(entry)),
                    Some(Err(_)) => {
                        complete = false;
                        stats.failures += 1;
                        continue;
                    }
                    None => None,
                },
            };
            let Some(next) = next else {
                directories.pop();
                continue;
            };
            if walk.skipped.len() >= 64 {
                db.seen_folders(source.id.clone(), seen, std::mem::take(&mut walk.skipped))?;
            }
            if stats.discovered > 250000 {
                return Err("scan file limit exceeded".into());
            }
            let (path, logical_dir) = match next {
                Entry::Known(child) => {
                    let logical = PathBuf::from(child);
                    // A quick scan's recorded folders may hold one found before it was skipped (#258).
                    if logical.file_name().is_some_and(system_folder) {
                        continue;
                    }
                    let Ok(inside) = logical.strip_prefix(&source.root) else {
                        complete = false;
                        stats.failures += 1;
                        continue;
                    };
                    (pinned_root.join(inside), Some(logical))
                }
                Entry::Read(entry) => {
                    let file_type = match entry.file_type() {
                        Ok(kind) => kind,
                        Err(_) => {
                            complete = false;
                            stats.failures += 1;
                            continue;
                        }
                    };
                    if file_type.is_symlink() {
                        continue;
                    }
                    let path = entry.path();
                    if file_type.is_dir() {
                        let memos = || path == pinned_root.join(reborn_platform::memos::FOLDER);
                        if system_folder(&entry.file_name()) || memos() {
                            continue;
                        }
                        if walk.note_odd_name(folder, &path, &mut stats) {
                            continue;
                        }
                        let logical = source
                            .root
                            .join(path.strip_prefix(&pinned_root).map_err(|e| e.to_string())?);
                        (path, Some(logical))
                    } else {
                        if file_type.is_file() && reborn_platform::playlists::is_playlist(&path) {
                            if let Ok(inside) = path.strip_prefix(&pinned_root) {
                                let logical = source.root.join(inside);
                                if reborn_platform::playlists::listed(&source.root, &logical) {
                                    walk.walked[folder]
                                        .playlists
                                        .push(logical.to_string_lossy().into_owned());
                                    if playlists.len() < reborn_platform::playlists::MAX_PLAYLISTS {
                                        playlists.push(logical);
                                    }
                                }
                            }
                            continue;
                        }
                        if !file_type.is_file() || !supported(&path) {
                            walk.note_unplayable(folder, &path, file_type.is_file(), &mut stats);
                            continue;
                        }
                        if walk.note_odd_name(folder, &path, &mut stats) {
                            continue;
                        }
                        let logical_path = source
                            .root
                            .join(path.strip_prefix(&pinned_root).map_err(|e| e.to_string())?);
                        let meta = match entry.metadata() {
                            Ok(meta) => meta,
                            Err(_) => {
                                complete = false;
                                stats.failures += 1;
                                continue;
                            }
                        };
                        stats.discovered += 1;
                        walk.walked[folder].files += 1;
                        let Some(mtime) = file_mtime(&meta) else {
                            complete = false;
                            stats.failures += 1;
                            continue;
                        };
                        batch_items.push(FileStamp {
                            path: logical_path,
                            size: meta.len(),
                            mtime,
                            metadata: Some(meta),
                        });
                        if batch_items.len() == 64 {
                            if !identity_is_current(source) {
                                complete = false;
                                stats.failures += 1;
                                break;
                            }
                            ScanBatch {
                                db,
                                source,
                                token: seen,
                                pinned_root: &pinned_root,
                                reuse,
                                stats: &mut stats,
                                complete: &mut complete,
                                log,
                                id,
                                stop,
                                unreadable: &mut *unreadable,
                                failed: &mut failed,
                                unreadable_in: &mut unreadable_in,
                                reader: &mut reader,
                            }
                            .process(std::mem::take(&mut batch_items))?;
                        }
                        continue;
                    }
                }
            };
            let Some(logical) = logical_dir else {
                continue;
            };
            if !identity_is_current(source) {
                complete = false;
                stats.failures += 1;
                break;
            }
            // Never read, so nothing of it can be missing from the library.
            if depth >= 32 {
                stats.too_deep += 1;
                continue;
            }
            let parent = walk.walked[folder].path.clone();
            match walk.enter(
                &path,
                &logical,
                &parent,
                depth + 1,
                &mut stats,
                &mut playlists,
            ) {
                Some(frame) => directories.push(frame),
                None => {
                    complete = false;
                    stats.failures += 1;
                }
            }
        }
        if !batch_items.is_empty() {
            if identity_is_current(source) {
                ScanBatch {
                    db,
                    source,
                    token: seen,
                    pinned_root: &pinned_root,
                    reuse,
                    stats: &mut stats,
                    complete: &mut complete,
                    log,
                    id,
                    stop,
                    unreadable: &mut *unreadable,
                    failed: &mut failed,
                    unreadable_in: &mut unreadable_in,
                    reader: &mut reader,
                }
                .process(batch_items)?;
            } else {
                complete = false;
                stats.failures += 1;
            }
        }
        if !walk.skipped.is_empty() {
            db.seen_folders(source.id.clone(), seen, std::mem::take(&mut walk.skipped))?;
        }
        if identity_is_current(source) {
            name_failed(log, id, source, &failed);
            let now = Instant::now();
            unreadable.extend(failed.into_iter().map(|key| (key, now)));
        } else {
            complete = false;
            stats.failures += 1;
        }
        let (reply, result) = sync_channel(1);
        db.tx
            .send(DbCommand::Finish(source.clone(), seen, complete, reply))
            .map_err(|e| e.to_string())?;
        let finished = result
            .recv_timeout(Duration::from_secs(15))
            .map_err(|e| e.to_string())??;
        stats.removed += finished.removed;
        if complete && !finished.verified {
            complete = false;
            stats.failures += 1;
        }
        // Only a complete walk is a base for the next quick scan.
        let walked = free.filter(|_| complete).map(|free| {
            for record in &mut walk.walked {
                if let Some(names) = unreadable_in.remove(Path::new(&record.path)) {
                    record.unreadable += names.len() as u64;
                    record.unread = Some(names);
                }
            }
            (free, std::mem::take(&mut walk.walked))
        });
        db.save_folders(source.id.clone(), walked)?;
        if complete {
            stats.playlists.push((source.root.clone(), playlists));
        }
        stats.complete &= complete;
    }
    // Each batch and Finish is acknowledged by the single SQLite worker.
    // Integrity diagnostics are explicit; unchanged scans do not repeat quick_check.
    stats.elapsed_ms = start.elapsed().as_millis() as u64;
    stats.tracks_per_sec = stats.discovered as f64 / start.elapsed().as_secs_f64().max(0.001);
    log.gauge("library_scan_files_per_sec", stats.tracks_per_sec);
    log.health_set(
        "scanner",
        if stats.complete {
            HealthState::Ok
        } else {
            HealthState::Degraded
        },
        true,
        if stats.complete {
            "scan complete"
        } else {
            "incomplete source traversal; entries retained"
        },
    );
    log.emit(
        Level::Info,
        "scanner",
        "scan_completed",
        "Incremental scan complete",
        Some(id),
        json!(stats),
    );
    Ok(stats)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn large_mp4_audiobooks_are_read_one_at_a_time() {
        let big = HEAVY_MP4_BYTES;
        assert!(heavy_mp4(Path::new("/m/Audiobooks/Dune.M4B"), big));
        assert!(heavy_mp4(Path::new("/m/Long.m4a"), big + 1));
        assert!(!heavy_mp4(Path::new("/m/Short.m4b"), big - 1));
        assert!(
            !heavy_mp4(Path::new("/m/Concert.flac"), big * 4),
            "only MP4 builds the index"
        );
    }
    #[test]
    fn schema_and_rollback() {
        let p = std::env::temp_dir().join(format!("reborn-db-{}.sqlite", std::process::id()));
        let _ = fs::remove_file(&p);
        let c = open(&p).unwrap();
        assert!(validate(&c).unwrap()["passed"].as_bool().unwrap());
        assert!(c.prepare("SELECT * FROM reborn_write_test").is_err());
        drop(c);
        let c = open(&p).unwrap();
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(c);
        fs::remove_file(p).unwrap();
    }
    #[test]
    fn diff_size_and_mtime() {
        let t = Track {
            size: 5,
            mtime: 9,
            ..Default::default()
        };
        assert!(unchanged(&t, 5, 9));
        assert!(!unchanged(&t, 6, 9));
        assert!(!unchanged(&t, 5, 10));
    }
    #[test]
    fn future_schema_rejected() {
        let root = std::env::temp_dir().join(format!("reborn-future-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let p = root.join("library.db");
        let c = Connection::open(&p).unwrap();
        c.pragma_update(None, "user_version", 999).unwrap();
        drop(c);
        assert!(matches!(open(&p), Err(OpenFailure::FutureSchema(999))));
        let log = Observer::new(&root.join("logs")).unwrap();
        assert!(Database::spawn(p.clone(), log)
            .err()
            .expect("future schema must refuse startup")
            .contains("newer than Reborn"));
        assert_eq!(
            Connection::open(&p)
                .unwrap()
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            999
        );
        assert!(!root
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains("corrupt-")));
    }
    #[test]
    fn formats() {
        assert!(supported(Path::new("a.FLAC")));
        assert!(supported(Path::new("a.AIFF")));
        assert!(supported(Path::new("a.ape")));
        assert!(supported(Path::new("a.wv")));
        // 31: containers the image's FFmpeg already demuxes.
        assert!(supported(Path::new("book.m4b")));
        assert!(supported(Path::new("a.oga")));
        assert!(supported(Path::new("a.AIFC")));
        // Video containers stay out: a music video would fail every scan.
        assert!(supported(Path::new("clip.mp4")));
        assert!(supported(Path::new("Film.MKV")));
        assert!(!supported(Path::new("notes.txt")));
        assert!(!supported(Path::new("a.txt")));
        assert!(!supported(Path::new("/media/sd/Album/._01 Song.mp3")));
        assert!(supported(Path::new("/media/sd/Album/_01 Song.mp3")));
        assert!(system_folder(std::ffi::OsStr::new(".Spotlight-V100")));
        assert!(system_folder(std::ffi::OsStr::new(".fseventsd")));
        assert!(system_folder(std::ffi::OsStr::new(".Trashes")));
        // #258: every hidden folder (a Linux file manager's trash on a card) and the system ones.
        assert!(system_folder(std::ffi::OsStr::new(".Trash-1000")));
        assert!(system_folder(std::ffi::OsStr::new(".stversions")));
        assert!(system_folder(std::ffi::OsStr::new(
            "System Volume Information"
        )));
        assert!(system_folder(std::ffi::OsStr::new("$RECYCLE.BIN")));
        assert!(!system_folder(std::ffi::OsStr::new("Music")));
        // Album folders that only start with dots stay music.
        assert!(!system_folder(std::ffi::OsStr::new(
            "...And Justice for All"
        )));
        assert!(!system_folder(std::ffi::OsStr::new(".5 The Gray Chapter")));
        assert!(!supported(Path::new("/media/sd/Album/.hidden.mp3")));
        assert!(supported(Path::new(
            "/media/sd/...And Justice for All/01 Blackened.mp3"
        )));
        assert!(supported(Path::new("/media/sd/Album/.5 Prelude.mp3")));
    }
    #[test]
    fn corrupt_database_is_quarantined_before_recreation() {
        let root = std::env::temp_dir().join(format!("reborn-recovery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.db");
        fs::write(&path, b"not a sqlite database").unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(path.clone(), log).unwrap();
        let reply = db
            .test()
            .unwrap()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert!(reply.is_ok());
        let quarantine = root
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("library.db.corrupt-")
            })
            .expect("quarantine directory");
        let quarantine = quarantine.path();
        assert_eq!(
            fs::read(quarantine.join("library.db")).unwrap(),
            b"not a sqlite database"
        );
        db.stop();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn quarantine_moves_database_and_sidecars_as_one_recoverable_set() {
        let root =
            std::env::temp_dir().join(format!("reborn-quarantine-set-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.db");
        fs::write(&path, b"db evidence").unwrap();
        fs::write(sidecar(&path, "-wal"), b"wal evidence").unwrap();
        fs::write(sidecar(&path, "-shm"), b"shm evidence").unwrap();

        let quarantine = quarantine_database(&path).unwrap();
        assert!(!path.exists());
        for (name, contents) in [
            ("library.db", b"db evidence".as_slice()),
            ("library.db-wal", b"wal evidence".as_slice()),
            ("library.db-shm", b"shm evidence".as_slice()),
        ] {
            assert_eq!(fs::read(quarantine.join(name)).unwrap(), contents);
        }
        assert!(!quarantine_marker(&quarantine).exists());
        let _ = fs::remove_dir_all(root);
    }

    fn sqlite_error(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
    }

    #[test]
    fn sqlite_failures_keep_corruption_separate_from_operations() {
        assert!(matches!(
            classify_open_error(
                sqlite_error(rusqlite::ffi::SQLITE_CORRUPT),
                OpenStage::Setup
            ),
            OpenFailure::Corrupt(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_NOTADB), OpenStage::Open),
            OpenFailure::Corrupt(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_BUSY), OpenStage::Setup),
            OpenFailure::Busy(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_LOCKED), OpenStage::Setup),
            OpenFailure::Busy(_)
        ));
        assert!(matches!(
            classify_open_error(
                sqlite_error(rusqlite::ffi::SQLITE_READONLY),
                OpenStage::Setup
            ),
            OpenFailure::ReadOnly(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_FULL), OpenStage::Setup),
            OpenFailure::DiskFull(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_PERM), OpenStage::Setup),
            OpenFailure::Permission(_)
        ));
        let cantopen_permission = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: ErrorCode::CannotOpen,
                extended_code: SQLITE_CANTOPEN_PERM_EXTENDED,
            },
            None,
        );
        assert!(matches!(
            classify_open_error(cantopen_permission, OpenStage::Open),
            OpenFailure::Permission(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_IOERR), OpenStage::Setup),
            OpenFailure::Io(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_IOERR), OpenStage::WalShm),
            OpenFailure::WalShm(_)
        ));
        assert!(matches!(
            classify_open_error(
                sqlite_error(rusqlite::ffi::SQLITE_CONSTRAINT),
                OpenStage::Migration
            ),
            OpenFailure::Migration(_)
        ));
    }

    #[test]
    fn locked_database_is_preserved_without_quarantine() {
        let root = std::env::temp_dir().join(format!("reborn-busy-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.db");
        let lock = Connection::open(&path).unwrap();
        lock.execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;")
            .unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();

        let error = Database::spawn(path.clone(), log)
            .err()
            .expect("locked database must refuse startup");

        assert!(error.to_ascii_lowercase().contains("locked"));
        assert!(path.exists());
        assert!(!root
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains("corrupt-")));
        lock.execute_batch("ROLLBACK;").unwrap();
    }

    #[test]
    fn shutdown_ack_follows_checkpoint_and_connection_close() {
        let root = std::env::temp_dir().join(format!("reborn-shutdown-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.db");
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(path.clone(), log).unwrap();
        db.execute_test_sql("INSERT OR REPLACE INTO sources VALUES('one','/scratch',1)".into())
            .unwrap();
        db.shutdown(Duration::from_secs(3)).unwrap();
        if let Ok(reply) = db.test() {
            assert!(reply.recv_timeout(Duration::from_secs(1)).is_err());
        }
        let connection = Connection::open(path).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT root FROM sources WHERE id='one'", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "/scratch"
        );
        assert_eq!(
            connection
                .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
    }

    #[test]
    fn read_only_disk_full_permission_and_io_codes_are_operational() {
        let root = std::env::temp_dir().join(format!("reborn-operational-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("readonly.db");
        drop(Connection::open(&path).unwrap());
        let readonly =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let read_only_error = readonly
            .execute("CREATE TABLE denied(value)", [])
            .unwrap_err();
        assert!(matches!(
            classify_open_error(read_only_error, OpenStage::Migration),
            OpenFailure::ReadOnly(_)
        ));

        let disk_full = root.join("full.db");
        let connection = Connection::open(&disk_full).unwrap();
        connection
            .execute_batch("PRAGMA page_size=512; CREATE TABLE payload(value BLOB);")
            .unwrap();
        let pages: u32 = connection
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();
        connection
            .pragma_update(None, "max_page_count", pages)
            .unwrap();
        let full_error = connection
            .execute("INSERT INTO payload VALUES(zeroblob(8192))", [])
            .unwrap_err();
        assert!(matches!(
            classify_open_error(full_error, OpenStage::Migration),
            OpenFailure::DiskFull(_)
        ));
        drop(connection);

        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_PERM), OpenStage::Open),
            OpenFailure::Permission(_)
        ));
        assert!(matches!(
            classify_open_error(sqlite_error(rusqlite::ffi::SQLITE_IOERR), OpenStage::Setup),
            OpenFailure::Io(_)
        ));
    }

    #[test]
    fn checksum_page_corruption_is_detected_and_quarantined() {
        let root = std::env::temp_dir().join(format!("reborn-checksum-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "PRAGMA page_size=512; PRAGMA journal_mode=DELETE; PRAGMA user_version=1; CREATE TABLE payload(value BLOB);",
            )
            .unwrap();
        connection
            .execute("INSERT INTO payload VALUES(zeroblob(12000))", [])
            .unwrap();
        let page_count: u64 = connection
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();
        let page_size: u64 = connection
            .pragma_query_value(None, "page_size", |row| row.get(0))
            .unwrap();
        drop(connection);
        assert!(page_count > 2);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len((page_count - 1) * page_size)
            .unwrap();
        assert!(matches!(open(&path), Err(OpenFailure::Corrupt(_))));

        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(path.clone(), log).unwrap();
        let test = db
            .test()
            .unwrap()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert!(test.is_ok());
        assert!(root
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("library.db.corrupt-")));
        db.stop();
    }

    #[test]
    fn wal_or_shm_rename_failure_restores_the_whole_artifact_set() {
        for fail_at in [2, 3] {
            let root = std::env::temp_dir().join(format!(
                "reborn-quarantine-fail-{fail_at}-{}",
                std::process::id()
            ));
            fs::create_dir_all(&root).unwrap();
            let path = root.join("library.db");
            fs::write(&path, b"db").unwrap();
            fs::write(sidecar(&path, "-wal"), b"wal").unwrap();
            fs::write(sidecar(&path, "-shm"), b"shm").unwrap();
            let call_count = Cell::new(0usize);
            let error = quarantine_database_with(&path, |from, to| {
                let call = call_count.get() + 1;
                call_count.set(call);
                if call == fail_at {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "injected rename failure",
                    ))
                } else {
                    fs::rename(from, to)
                }
            })
            .unwrap_err();

            assert!(error.contains("previously moved artifacts were restored"));
            assert_eq!(fs::read(&path).unwrap(), b"db");
            assert_eq!(fs::read(sidecar(&path, "-wal")).unwrap(), b"wal");
            assert_eq!(fs::read(sidecar(&path, "-shm")).unwrap(), b"shm");
            assert!(!root
                .read_dir()
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().contains("corrupt-")));
        }
    }

    #[test]
    fn interrupted_quarantine_restores_archived_artifacts_before_open() {
        let root =
            std::env::temp_dir().join(format!("reborn-quarantine-recovery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.db");
        let quarantine = root.join("library.db.corrupt-test");
        fs::create_dir(&quarantine).unwrap();
        fs::write(quarantine_marker(&quarantine), b"incomplete").unwrap();
        fs::write(quarantine.join("library.db"), b"db").unwrap();
        fs::write(quarantine.join("library.db-wal"), b"wal").unwrap();
        fs::write(sidecar(&path, "-shm"), b"shm").unwrap();

        recover_interrupted_quarantines(&path).unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"db");
        assert_eq!(fs::read(sidecar(&path, "-wal")).unwrap(), b"wal");
        assert_eq!(fs::read(sidecar(&path, "-shm")).unwrap(), b"shm");
        assert!(!quarantine.exists());
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod consistency_tests {
    use super::*;
    fn setup(name: &str) -> (PathBuf, Connection) {
        let p = std::env::temp_dir().join(format!("reborn-{name}-{}.db", std::process::id()));
        let _ = fs::remove_file(&p);
        let c = open(&p).unwrap();
        c.execute("INSERT INTO sources VALUES('sd','/media/sd',1)", [])
            .unwrap();
        (p, c)
    }
    #[test]
    fn a_card_scanned_under_its_cid_id_retires_its_pre_cid_copy() {
        let (path, mut c) = setup("pre-cid");
        let cid = format!("uuid:0CDF-1366:cid:{}", "b".repeat(64));
        let other = format!("uuid:0CDF-1366:cid:{}", "c".repeat(64));
        for (id, online) in [
            ("uuid:0CDF-1366", 0),
            (cid.as_str(), 1),
            (other.as_str(), 0),
        ] {
            c.execute(
                "INSERT INTO sources VALUES(?1,'/media/sd',?2)",
                params![id, online],
            )
            .unwrap();
        }
        let song = |source: &str, n: u32| Track {
            source_id: source.into(),
            path: PathBuf::from(format!("/media/sd/Album/{n}.flac")),
            title: format!("Song {n}"),
            ..Default::default()
        };
        let mut rows = vec![];
        for source in ["uuid:0CDF-1366", cid.as_str(), other.as_str()] {
            rows.extend((0..3).map(|n| song(source, n)));
        }
        batch(&mut c, rows, 1).unwrap();
        let card = Source {
            id: cid.clone(),
            kind: MediaSource::SdCard("0CDF-1366".into()),
            root: "/media/sd".into(),
            online: true,
            mount: "/dev/mmcblk1p1".into(),
            mount_id: None,
        };
        // The bare id, offline at the same root: retired, once.
        assert_eq!(retire_pre_cid_copy(&c, &card).unwrap(), 3);
        assert_eq!(retire_pre_cid_copy(&c, &card).unwrap(), 0);
        let live = |c: &Connection, source: &str| -> i64 {
            c.query_row(
                "SELECT count(*) FROM tracks WHERE source_id=?1 AND deleted=0",
                [source],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(live(&c, "uuid:0CDF-1366"), 0);
        // The card itself and another card with the same volume id stay.
        assert_eq!(live(&c, &cid), 3);
        assert_eq!(live(&c, &other), 3);
        // A card known only by its bare id, or internal storage, retires nothing.
        let bare = Source {
            id: "uuid:0CDF-1366".into(),
            ..card.clone()
        };
        assert_eq!(retire_pre_cid_copy(&c, &bare).unwrap(), 0);
        let internal = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            ..card
        };
        assert_eq!(retire_pre_cid_copy(&c, &internal).unwrap(), 0);
        drop(c);
        let _ = fs::remove_file(path);
    }
    #[test]
    fn v1_index_upgrade_preserves_all_filter_combinations_and_rows() {
        let (path, mut c) = setup("browse-upgrade");
        let artist = "Artist ' OR 1=1 --";
        let album = "Album %_";
        let folder = "/media/sd/音楽%_/";
        let tracks = (0..24)
            .map(|i| Track {
                source_id: "sd".into(),
                path: PathBuf::from(format!(
                    "{}{i}.flac",
                    if i / 4 % 2 == 0 {
                        folder
                    } else {
                        "/media/sd/other/"
                    }
                )),
                artist: if i % 2 == 0 {
                    artist.into()
                } else {
                    "Another".into()
                },
                album: if i / 2 % 2 == 0 {
                    album.into()
                } else {
                    "Other album".into()
                },
                title: format!("Track {i:02}"),
                track: i + 1,
                ..Default::default()
            })
            .collect();
        batch(&mut c, tracks, 1).unwrap();
        // Reproduce an existing schema-v1 database, including offline/deleted
        // state. Upgrade must not discard state or require a schema bump.
        c.execute_batch(
            "DROP INDEX tracks_browse; DROP INDEX tracks_browse_album;
                         UPDATE sources SET online=0; UPDATE tracks SET deleted=1 WHERE id=1;",
        )
        .unwrap();
        drop(c);
        let c = open(&path).unwrap();
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        for mask in 0..8 {
            let f = Filter {
                artist: (mask & 1 != 0).then(|| artist.into()),
                album: (mask & 2 != 0).then(|| album.into()),
                folder: (mask & 4 != 0).then(|| folder.into()),
                offset: 1,
                limit: 2,
            };
            let old = format!("{SELECT} WHERE t.deleted=0 AND (?1 IS NULL OR t.artist=?1) AND (?2 IS NULL OR t.album=?2) AND (?3 IS NULL OR substr(t.path,1,length(?3))=?3) ORDER BY t.artist,t.album,t.disc,t.track,t.title,t.path LIMIT ?4 OFFSET ?5");
            let mut statement = c.prepare(&old).unwrap();
            let expected = statement
                .query_map(
                    params![f.artist, f.album, f.folder, f.limit, f.offset],
                    from_row,
                )
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            let actual = list(&c, &f).unwrap();
            assert!(!actual.is_empty());
            assert!(actual.iter().all(|track| !track.online));
            assert_eq!(
                serde_json::to_value(actual).unwrap(),
                serde_json::to_value(expected).unwrap(),
                "filter mask {mask}"
            );
        }
        assert_eq!(
            c.query_row("SELECT count(*) FROM tracks", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            24
        );
        drop(c);
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn offline_retains_tracks() {
        let (p, mut c) = setup("offline");
        batch(
            &mut c,
            vec![Track {
                source_id: "sd".into(),
                path: "/media/sd/one.flac".into(),
                title: "One".into(),
                ..Default::default()
            }],
            1,
        )
        .unwrap();
        c.execute("UPDATE sources SET online=0", []).unwrap();
        let rows = list(
            &c,
            &Filter {
                limit: 64,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].online);
        drop(c);
        fs::remove_file(p).unwrap();
    }
    #[test]
    fn upsert_preserves_id_and_reuses_metadata() {
        let (p, mut c) = setup("upsert");
        let mut track = Track {
            source_id: "sd".into(),
            path: "/media/sd/one.flac".into(),
            title: "One".into(),
            ..Default::default()
        };
        batch(&mut c, vec![track.clone()], 1).unwrap();
        let first = list(
            &c,
            &Filter {
                limit: 64,
                ..Default::default()
            },
        )
        .unwrap()[0]
            .id;
        track.title = "Changed".into();
        track.size = 123;
        batch(&mut c, vec![track], 2).unwrap();
        let rows = list(
            &c,
            &Filter {
                limit: 64,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, first);
        assert_eq!(rows[0].title, "Changed");
        drop(c);
        fs::remove_file(p).unwrap();
    }
    #[test]
    fn queries_treat_metadata_as_data() {
        let (p, mut c) = setup("sql");
        let artist = "' OR 1=1 --";
        batch(
            &mut c,
            vec![Track {
                source_id: "sd".into(),
                path: "/media/sd/a.wav".into(),
                artist: artist.into(),
                ..Default::default()
            }],
            1,
        )
        .unwrap();
        assert_eq!(
            list(
                &c,
                &Filter {
                    artist: Some(artist.into()),
                    limit: 64,
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            1
        );
        assert!(list(
            &c,
            &Filter {
                artist: Some("different".into()),
                limit: 64,
                ..Default::default()
            }
        )
        .unwrap()
        .is_empty());
        drop(c);
        fs::remove_file(p).unwrap();
    }
}

#[cfg(test)]
mod scan_safety_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    fn root(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "reborn-scan-{label}-{}-{}",
            std::process::id(),
            reborn_observability::wall_ms()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn source(id: &str, path: &Path) -> Source {
        Source {
            id: id.into(),
            kind: MediaSource::Internal,
            root: path.into(),
            online: true,
            mount: "test".into(),
            mount_id: None,
        }
    }

    fn database(root: &Path) -> (Database, Observer) {
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
        (db, log)
    }

    fn seed(db: &Database, source: &Source, path: &Path) {
        db.sources(vec![source.clone()]).unwrap();
        let token = db.begin_scan(source.id.clone()).unwrap();
        let (reply, result) = sync_channel(1);
        db.tx
            .send(DbCommand::Batch(
                vec![Track {
                    source_id: source.id.clone(),
                    path: path.into(),
                    filename: "old.flac".into(),
                    size: 1,
                    mtime: 1,
                    title: "Prior Valid Row".into(),
                    ..Default::default()
                }],
                token,
                reply,
            ))
            .unwrap();
        result
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
    }

    fn tracks(db: &Database) -> Vec<Track> {
        db.list(Filter {
            limit: 100,
            ..Default::default()
        })
        .unwrap()
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
        .unwrap()
    }

    #[test]
    fn rebuild_never_reuses_unchanged_rows_while_scan_does() {
        let root = root("rebuild-reuse");
        let path = root.join("same.flac");
        fs::write(&path, b"not decodable").unwrap();
        let meta = fs::metadata(&path).unwrap();
        let mtime = meta
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i64;
        let source = source("internal", &root);
        let (db, log) = database(&root);
        db.sources(vec![source.clone()]).unwrap();
        let token = db.begin_scan(source.id.clone()).unwrap();
        let (reply, result) = sync_channel(1);
        db.tx
            .send(DbCommand::Batch(
                vec![Track {
                    source_id: source.id.clone(),
                    path: path.clone(),
                    filename: "same.flac".into(),
                    size: meta.len(),
                    mtime,
                    title: "Indexed".into(),
                    ..Default::default()
                }],
                token,
                reply,
            ))
            .unwrap();
        result
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        let stop = AtomicBool::new(false);
        let scan = scan_sources_with_identity_and_reuse(
            &db,
            std::slice::from_ref(&source),
            &log,
            &stop,
            |_| true,
            true,
            &mut Unreadable::default(),
        )
        .unwrap();
        assert_eq!(scan.reused, 1);
        let rebuild = scan_sources_with_identity_and_reuse(
            &db,
            &[source],
            &log,
            &stop,
            |_| true,
            false,
            &mut Unreadable::default(),
        )
        .unwrap();
        assert_eq!(rebuild.reused, 0);
        // A file that cannot be re-read keeps its prior row: rebuild is not a wipe.
        assert_eq!(tracks(&db)[0].title, "Indexed");
        db.stop();
    }

    #[test]
    fn changed_file_decoder_open_failure_retains_prior_row() {
        let root = root("changed-open-failure");
        let path = root.join("changed.flac");
        fs::write(&path, b"changed file with unreadable transient bytes").unwrap();
        let source = source("internal", &root);
        let (db, log) = database(&root);
        seed(&db, &source, &path);

        let stats =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap();

        // Unreadable is not incomplete (B3): the row stays, the scan completes.
        assert!(stats.complete);
        assert_eq!(stats.failures, 0);
        assert_eq!(stats.unreadable, 1);
        let rows = tracks(&db);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Prior Valid Row");
        assert_eq!(rows[0].size, 1);
        db.stop();
    }

    #[test]
    fn sd_identity_rejects_unmounted_and_reused_mount_paths() {
        let source = Source {
            id: "uuid:old-volume".into(),
            kind: MediaSource::SdCard("old-volume".into()),
            root: "/media/sd".into(),
            online: true,
            mount: "/dev/mmcblk0p1".into(),
            mount_id: Some(40),
        };
        let original = "40 1 179:1 / /media/sd rw - vfat /dev/mmcblk0p1 rw\n";
        let empty_mountpoint = "1 0 8:1 / / rw - ext4 /dev/root rw\n";
        let replacement = "58 1 179:2 / /media/sd rw - ext4 /dev/mmcblk1p1 rw\n";

        assert!(source_identity_matches_at(&source, original));
        assert!(!source_identity_matches_at(&source, empty_mountpoint));
        assert!(!source_identity_matches_at(&source, replacement));
        let replacement_source = Source {
            id: "uuid:new-volume".into(),
            kind: MediaSource::SdCard("new-volume".into()),
            mount_id: Some(58),
            ..source.clone()
        };
        assert!(source_identity_matches_at(&replacement_source, replacement));
    }

    #[test]
    fn identity_loss_mid_traversal_disables_pruning() {
        let root = root("identity-loss");
        let source = Source {
            id: "uuid:old-volume".into(),
            kind: MediaSource::SdCard("old-volume".into()),
            root: root.clone(),
            online: true,
            mount: "/dev/mmcblk0p1".into(),
            mount_id: Some(40),
        };
        let old_path = root.join("removed.flac");
        let (db, log) = database(&root);
        seed(&db, &source, &old_path);
        let checks = AtomicUsize::new(0);

        let stats =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| {
                checks.fetch_add(1, Ordering::Relaxed) < 3
            })
            .unwrap();

        assert!(!stats.complete);
        assert_eq!(tracks(&db).len(), 1);
        db.stop();
    }

    #[test]
    fn writer_rechecks_mount_identity_at_finish_before_pruning() {
        let root = root("identity-at-finish");
        let source = Source {
            id: "uuid:old-volume".into(),
            kind: MediaSource::SdCard("old-volume".into()),
            root: root.clone(),
            online: true,
            mount: "/dev/mmcblk0p1".into(),
            mount_id: Some(u64::MAX),
        };
        let old_path = root.join("removed.flac");
        let (db, log) = database(&root);
        seed(&db, &source, &old_path);

        let stats =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap();

        assert!(!stats.complete);
        assert_eq!(tracks(&db).len(), 1);
        db.stop();
    }

    #[test]
    fn complete_identity_consistent_scan_still_prunes_missing_rows() {
        let root = root("safe-prune");
        let source = source("internal", &root);
        let old_path = root.join("removed.flac");
        let (db, log) = database(&root);
        seed(&db, &source, &old_path);

        let stats =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap();

        assert!(stats.complete);
        assert_eq!(stats.removed, 1);
        assert!(tracks(&db).is_empty());
        let unchanged = scan_sources_with_identity(
            &db,
            &[Source {
                id: "internal".into(),
                kind: MediaSource::Internal,
                root: root.clone(),
                online: true,
                mount: "test".into(),
                mount_id: None,
            }],
            &log,
            &AtomicBool::new(false),
            |_| true,
        )
        .unwrap();
        assert_eq!(unchanged.removed, 0);
        assert_eq!(unchanged.rescanned, 0);
        db.stop();
    }

    #[test]
    fn songs_that_failed_as_the_card_left_are_read_when_it_is_back() {
        let root = root("card-back");
        let media = root.join("media");
        fs::create_dir_all(&media).unwrap();
        let tone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        let (tone, song) = (fs::read(tone).unwrap(), media.join("1.flac"));
        // What a card gives while it is pulled; its size and time are the song's.
        fs::write(&song, vec![0; tone.len()]).unwrap();
        let time = fs::metadata(&song).unwrap().modified().unwrap();
        let source = source("internal", &media);
        let (db, log) = database(&root);
        let scanner = Scanner::spawn(db.clone(), log).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        let scan = |sources: &[Source]| {
            scanner.scan(sources.to_vec()).unwrap();
            let wait = Duration::from_secs(30);
            let stats = scanner.results.recv_timeout(wait).unwrap().unwrap();
            (stats.rescanned, stats.unreadable)
        };
        let all = std::slice::from_ref(&source);
        assert_eq!(scan(all), (0, 1));
        fs::write(&song, &tone).unwrap();
        let file = fs::File::options().write(true).open(&song).unwrap();
        file.set_modified(time).unwrap();
        assert_eq!(scan(all), (0, 1), "not opened again while the card stays");
        assert_eq!(scan(&[]), (0, 0));
        fs::write(media.join("2.flac"), &tone).unwrap();
        assert_eq!(scan(all), (2, 0), "back, with another song on it");
        drop(scanner);
        db.stop();
    }

    #[test]
    fn voice_memos_are_not_music_but_a_folder_of_that_name_deeper_is() {
        let root = root("voice-memos");
        let media = root.join("media");
        let tone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        for folder in ["Voice Memos", "Album/Voice Memos"] {
            fs::create_dir_all(media.join(folder)).unwrap();
            fs::copy(&tone, media.join(folder).join("1.flac")).unwrap();
        }
        let (db, log) = database(&root);
        let scanner = Scanner::spawn(db.clone(), log).unwrap();
        let source = source("internal", &media);
        db.sources(vec![source.clone()]).unwrap();
        scanner.scan(vec![source]).unwrap();
        let wait = Duration::from_secs(30);
        let stats = scanner.results.recv_timeout(wait).unwrap().unwrap();
        assert_eq!(stats.rescanned, 1);
        drop(scanner);
        db.stop();
    }

    #[test]
    fn a_file_that_failed_long_before_the_card_left_stays_known_as_broken() {
        let root = root("card-broken");
        let (db, _log) = database(&root);
        let key = |id: &str, n: i64| (id.to_owned(), PathBuf::from("/m/1.mp3"), 1, n);
        let start = Instant::now();
        let left = start + Duration::from_secs(100);
        let mut known: Unreadable = [
            (key("card", 1), start),
            (key("card", 2), left - Duration::from_secs(5)),
            // It failed after the order of the scan without the card.
            (key("card", 3), left + Duration::from_secs(5)),
            (key("other", 4), left),
        ]
        .into();
        forget_doubtful(&db, "card".into(), left, &mut known);
        let mut kept: Vec<_> = known.keys().map(|k| k.3).collect();
        kept.sort();
        assert_eq!(kept, [1, 4]);
        db.stop();
    }

    #[test]
    fn a_source_is_gone_after_an_absence_or_on_a_new_mount() {
        let mut mounts = Mounts::default();
        let mut card = source("card", Path::new("/m"));
        card.mount_id = Some(7);
        let other = source("internal", Path::new("/i"));
        let mut gone = |s: &[&Source]| -> usize {
            let sources: Vec<_> = s.iter().map(|s| (*s).clone()).collect();
            mounts.gone(&sources).len()
        };
        assert_eq!(gone(&[&other]), 0);
        assert_eq!(gone(&[&other, &card]), 0, "the first time");
        assert_eq!(gone(&[&other, &card]), 0, "it stayed");
        assert_eq!(gone(&[&other]), 1);
        assert_eq!(gone(&[&other, &card]), 0, "told once");
        let mut offline = card.clone();
        offline.online = false;
        assert_eq!(gone(&[&other, &offline]), 1);
        assert_eq!(gone(&[&other, &card]), 0);
        card.mount_id = Some(8);
        assert_eq!(gone(&[&other, &card]), 1, "out and in between two scans");
    }

    #[test]
    fn unreadable_file_keeps_its_row_and_deleted_files_are_still_pruned() {
        let root = root("unreadable-prune");
        let source = source("internal", &root);
        let broken = root.join("broken.mp3");
        let removed = root.join("removed.flac");
        fs::write(&broken, b"this is not audio").unwrap();
        let (db, log) = database(&root);
        seed(&db, &source, &broken);
        seed(&db, &source, &removed);

        let stats = scan_sources_with_identity(
            &db,
            std::slice::from_ref(&source),
            &log,
            &AtomicBool::new(false),
            |_| true,
        )
        .unwrap();

        assert!(stats.complete);
        assert_eq!(stats.unreadable, 1);
        assert_eq!(stats.removed, 1);
        let rows = tracks(&db);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, broken);

        // Within one process the failure is remembered: not opened again.
        let mut unreadable = Unreadable::default();
        let stop = AtomicBool::new(false);
        let first = scan_sources_with_identity_and_reuse(
            &db,
            std::slice::from_ref(&source),
            &log,
            &stop,
            |_| true,
            true,
            &mut unreadable,
        )
        .unwrap();
        let again = scan_sources_with_identity_and_reuse(
            &db,
            std::slice::from_ref(&source),
            &log,
            &stop,
            |_| true,
            true,
            &mut unreadable,
        )
        .unwrap();
        assert_eq!((first.unreadable, again.unreadable), (1, 1));
        assert_eq!(unreadable.len(), 1);
        assert!(again.complete);
        assert_eq!(tracks(&db).len(), 1);
        db.stop();
    }

    #[test]
    fn macos_companions_and_system_folders_never_make_a_scan_incomplete() {
        use std::os::unix::fs::PermissionsExt;
        let root = root("macos-card");
        let source = source("internal", &root);
        let album = root.join("Album");
        fs::create_dir(&album).unwrap();
        let tone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        fs::copy(tone, album.join("01 Song.flac")).unwrap();
        // AppleDouble companion: Finder metadata under an audio name.
        fs::write(album.join("._01 Song.flac"), b"\0\x05\x16\x07Mac OS X").unwrap();
        let spotlight = root.join(".Spotlight-V100");
        fs::create_dir(&spotlight).unwrap();
        fs::write(spotlight.join("store.flac"), b"index").unwrap();
        fs::set_permissions(&spotlight, fs::Permissions::from_mode(0o000)).unwrap();
        let (db, log) = database(&root);
        db.sources(vec![source.clone()]).unwrap();
        let stats =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap();
        fs::set_permissions(&spotlight, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(stats.complete);
        assert_eq!(stats.failures, 0);
        assert_eq!(stats.discovered, 1);
        let rows = tracks(&db);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].path.ends_with("Album/01 Song.flac"));
        db.stop();
    }

    fn seed_changed_audio(root: &Path) -> (Database, Observer, Source, PathBuf) {
        let source = source("internal", root);
        let path = root.join("changed.flac");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        fs::copy(fixture, &path).unwrap();
        let (db, log) = database(root);
        seed(&db, &source, &path);
        (db, log, source, path)
    }

    #[test]
    fn a_scan_that_ends_early_lets_the_player_sleep() {
        let run = |name: &str, prepare: &dyn Fn(&Database, &Path), stop: bool| {
            let root = root(name);
            let (db, log, source, _) = seed_changed_audio(&root);
            prepare(&db, &root);
            let result =
                scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(stop), |_| true);
            let sleep = db.prepare_sleep(Duration::from_secs(2));
            db.stop();
            (result.map(|stats| stats.complete), sleep)
        };
        let failing = |db: &Database, _: &Path| {
            db.execute_test_sql(
                "CREATE TRIGGER full BEFORE INSERT ON tracks WHEN NEW.path LIKE '%changed.flac' \
                 BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END;"
                    .into(),
            )
            .unwrap()
        };
        let (scan, sleep) = run("sleep-after-full", &failing, false);
        assert!(scan.unwrap_err().contains("full"));
        assert_eq!(sleep, Ok(()));
        let (scan, sleep) = run("sleep-after-cancel", &|_, _| (), true);
        assert_eq!(scan, Err("scan cancelled".into()));
        assert_eq!(sleep, Ok(()));
    }

    #[test]
    fn an_abandoned_scan_start_lets_the_player_sleep() {
        let root = root("sleep-after-abandoned-start");
        let (db, _log) = database(&root);
        let (tx, rx) = sync_channel(1);
        drop(rx);
        db.tx.send(DbCommand::Begin("internal".into(), tx)).unwrap();
        assert_eq!(db.prepare_sleep(Duration::from_secs(2)), Ok(()));
        db.stop();
    }

    #[test]
    fn batch_failure_keeps_prior_rows_and_never_finishes_scan() {
        let root = root("batch-failure");
        let (db, log, source, _) = seed_changed_audio(&root);
        db.execute_test_sql(
            "CREATE TRIGGER fail_batch BEFORE INSERT ON tracks WHEN NEW.path LIKE '%changed.flac' BEGIN SELECT RAISE(FAIL, 'injected batch failure'); END;".into(),
        )
        .unwrap();

        let error =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap_err();

        assert!(error.contains("injected batch failure"));
        let rows = tracks(&db);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Prior Valid Row");
        db.stop();
    }

    #[test]
    fn simulated_enospc_batch_failure_keeps_prior_rows() {
        let root = root("enospc-batch");
        let (db, log, source, _) = seed_changed_audio(&root);
        db.execute_test_sql(
            "CREATE TRIGGER fail_full BEFORE INSERT ON tracks WHEN NEW.path LIKE '%changed.flac' \
                 BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END;"
                .into(),
        )
        .unwrap();

        let error =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap_err();

        assert!(error.to_ascii_lowercase().contains("full"));
        assert_eq!(tracks(&db).len(), 1);
        db.stop();
    }

    #[test]
    fn finish_failure_does_not_prune_prior_rows() {
        let root = root("finish-failure");
        let source = source("internal", &root);
        let old_path = root.join("removed.flac");
        let (db, log) = database(&root);
        seed(&db, &source, &old_path);
        db.execute_test_sql(
            "CREATE TRIGGER fail_finish BEFORE UPDATE OF deleted ON tracks WHEN NEW.deleted=1 BEGIN SELECT RAISE(FAIL, 'injected finish failure'); END;".into(),
        )
        .unwrap();

        let error =
            scan_sources_with_identity(&db, &[source], &log, &AtomicBool::new(false), |_| true)
                .unwrap_err();

        assert!(error.contains("injected finish failure"));
        assert_eq!(tracks(&db).len(), 1);
        db.stop();
    }
}

#[cfg(test)]
mod sd_qualified_source_id_tests {
    use super::*;
    #[test]
    fn qualified_and_uuidless_ids_preserve_mount_guard() {
        let hash = "a".repeat(64);
        for (id, uuid) in [
            (format!("uuid:volume:cid:{hash}"), "volume".to_owned()),
            (format!("uuid:cid:{hash}"), format!("cid:{hash}")),
            ("uuid:volume".to_owned(), "volume".to_owned()),
        ] {
            let source = Source {
                id,
                kind: MediaSource::SdCard(uuid),
                root: "/media/sd".into(),
                online: true,
                mount: "/dev/mmcblk0p1".into(),
                mount_id: Some(40),
            };
            assert!(source_identity_matches_at(
                &source,
                "40 1 179:1 / /media/sd rw - vfat /dev/mmcblk0p1 rw\n"
            ));
            assert!(!source_identity_matches_at(
                &source,
                "58 1 179:1 / /media/sd rw - vfat /dev/mmcblk0p1 rw\n"
            ));
        }
        assert!(!sd_id_matches_uuid("uuid:other:cid:bad", "volume"));
        assert!(!sd_id_matches_uuid("uuid:volume:cid:bad", "volume"));
    }
}

#[cfg(test)]
mod ingest_regression_tests {
    use super::*;
    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fixtures")
            .join(name)
    }
    #[test]
    fn incremental_scan_touches_only_identity_and_tracks_edits_moves_and_removals() {
        let root = std::env::temp_dir().join(format!("reborn-ingest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        db.sources(vec![source.clone()]).unwrap();
        let file = root.join("a.flac");
        fs::copy(fixture("tone.flac"), &file).unwrap();
        let scan = || {
            scan_sources_with_identity(
                &db,
                std::slice::from_ref(&source),
                &log,
                &AtomicBool::new(false),
                |_| true,
            )
            .unwrap()
        };
        assert_eq!(scan().rescanned, 1);
        let rows = || {
            db.list(Filter {
                limit: 100,
                ..Filter::default()
            })
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
        };
        let id = rows()[0].id;
        db.execute_test_sql("CREATE TRIGGER forbid_metadata_rewrite BEFORE UPDATE OF title ON tracks BEGIN SELECT RAISE(FAIL,'reused metadata rewritten'); END;".into()).unwrap();
        let metrics = scan();
        assert_eq!(metrics.reused, 1);
        assert_eq!(metrics.ffmpeg_info_runs, 0);
        assert_eq!(metrics.metadata_us, 0);
        assert_eq!(rows()[0].id, id);
        db.execute_test_sql("DROP TRIGGER forbid_metadata_rewrite".into())
            .unwrap();
        fs::copy(fixture("metadata/tags.flac"), &file).unwrap();
        assert_eq!(scan().rescanned, 1);
        assert_eq!(rows()[0].title, "日本語 – café");
        assert_eq!(rows()[0].id, id);
        fs::rename(&file, root.join("moved.flac")).unwrap();
        assert!(scan().complete);
        assert_eq!(rows().len(), 1);
        assert!(rows()[0].path.ends_with("moved.flac"));
        fs::remove_file(root.join("moved.flac")).unwrap();
        assert!(scan().complete);
        assert!(rows().is_empty());
        // A bad file never aborts ingestion of a separate good file.
        fs::write(&file, b"bad media").unwrap();
        fs::copy(fixture("tone.flac"), root.join("good.flac")).unwrap();
        let metrics = scan();
        assert_eq!((metrics.failures, metrics.unreadable), (0, 1));
        assert!(metrics.complete);
        assert_eq!(metrics.rescanned, 1);
        assert_eq!(rows().len(), 1);
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn genre_is_stored_and_a_pre_genre_library_reads_it_once() {
        let root = std::env::temp_dir().join(format!("reborn-genre-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        fs::copy(fixture("metadata/tags.flac"), root.join("song.flac")).unwrap();
        let genres = |db: &Database| -> Vec<String> {
            db.list(Filter {
                limit: 10,
                ..Filter::default()
            })
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|t| t.genre)
            .collect()
        };
        let scan = |db: &Database| {
            scan_sources_with_identity(
                db,
                std::slice::from_ref(&source),
                &log,
                &AtomicBool::new(false),
                |_| true,
            )
            .unwrap()
        };
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        assert_eq!(scan(&db).rescanned, 1);
        assert_eq!(genres(&db), ["Ambient"]);
        // A revision-2 library: no genre column yet.
        db.execute_test_sql(
            "UPDATE tracks SET metadata_revision=2; ALTER TABLE tracks DROP COLUMN genre;".into(),
        )
        .unwrap();
        db.shutdown(Duration::from_secs(5)).unwrap();
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        assert_eq!(genres(&db), [""]);
        assert_eq!(scan(&db).rescanned, 1);
        assert_eq!(scan(&db).reused, 1);
        assert_eq!(genres(&db), ["Ambient"]);
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn the_year_is_read_from_the_date_tag_and_a_pre_year_library_reads_it_once() {
        // Y2Reborn #66: albums by year need each song's year.
        assert_eq!(year_of("2024-02-29"), 2024);
        assert_eq!(year_of(" 1979"), 1979);
        assert_eq!(year_of("2024-02-29T10:00:00Z"), 2024);
        for none in ["", "79", "Mar 2024", "0000", "20x4"] {
            assert_eq!(year_of(none), 0, "{none}");
        }
        let root = std::env::temp_dir().join(format!("reborn-year-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        fs::copy(fixture("metadata/tags.flac"), root.join("song.flac")).unwrap();
        let years = |db: &Database| -> Vec<u16> {
            db.list(Filter {
                limit: 10,
                ..Filter::default()
            })
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|t| t.year)
            .collect()
        };
        let scan = |db: &Database| {
            scan_sources_with_identity(
                db,
                std::slice::from_ref(&source),
                &log,
                &AtomicBool::new(false),
                |_| true,
            )
            .unwrap()
        };
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        assert_eq!(scan(&db).rescanned, 1);
        assert_eq!(years(&db), [2024]);
        // A revision-4 library: no year column yet.
        db.execute_test_sql(
            "UPDATE tracks SET metadata_revision=4; ALTER TABLE tracks DROP COLUMN year;".into(),
        )
        .unwrap();
        db.shutdown(Duration::from_secs(5)).unwrap();
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        assert_eq!(years(&db), [0]);
        assert_eq!(scan(&db).rescanned, 1, "re-read once");
        assert_eq!(scan(&db).reused, 1);
        assert_eq!(years(&db), [2024]);
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn credits_come_to_an_older_library_and_an_older_reborn_still_finds_it_current() {
        let root = std::env::temp_dir().join(format!("reborn-credits-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        for name in ["credits.mp3", "credits.flac"] {
            fs::copy(fixture(name), root.join(name)).unwrap();
        }
        let songs = |db: &Database| -> Vec<(i64, String, bool, Option<u8>)> {
            let filter = Filter {
                limit: 10,
                ..Filter::default()
            };
            let found = db.list(filter).unwrap();
            let mut all = found.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
            all.sort_by_key(|t| t.id);
            all.into_iter()
                .map(|t| (t.id, t.composer, t.compilation, t.tag_rating))
                .collect()
        };
        let scan = |db: &Database| {
            let never = AtomicBool::new(false);
            let sources = std::slice::from_ref(&source);
            let done = scan_sources_with_identity(db, sources, &log, &never, |_| true).unwrap();
            (done.rescanned, done.reused)
        };
        let open = || {
            let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
            db.sources(vec![source.clone()]).unwrap();
            db
        };
        let db = open();
        assert_eq!(scan(&db), (2, 0));
        let read = songs(&db);
        let composer = "Bach, Johann Sebastian;Busoni";
        assert!(read.iter().all(|(_, c, part, _)| c == composer && *part));
        let ratings: std::collections::BTreeSet<_> = read.iter().map(|s| s.3).collect();
        assert_eq!(ratings, [Some(60), Some(80)].into());
        // The library of the version before.
        db.execute_test_sql(
            "ALTER TABLE tracks DROP COLUMN composer; ALTER TABLE tracks DROP COLUMN compilation;
             ALTER TABLE tracks DROP COLUMN tag_rating; ALTER TABLE tracks DROP COLUMN tags_mtime;
             ALTER TABLE tracks DROP COLUMN tags_revision;"
                .into(),
        )
        .unwrap();
        db.shutdown(Duration::from_secs(5)).unwrap();
        let db = open();
        let before: Vec<_> = songs(&db);
        let ids = |songs: &[(i64, String, bool, Option<u8>)]| -> Vec<i64> {
            songs.iter().map(|s| s.0).collect()
        };
        assert_eq!(
            ids(&before),
            ids(&read),
            "every song is there before the scan"
        );
        assert!(before
            .iter()
            .all(|s| s.1.is_empty() && !s.2 && s.3.is_none()));
        assert_eq!(scan(&db), (2, 0), "read once more");
        assert_eq!(
            songs(&db),
            read,
            "the same rows, so playlists and counts keep them"
        );
        assert_eq!(scan(&db), (0, 2));
        // An older Reborn trusts the rows of its own revision, and here it finds no other.
        db.execute_test_sql(
            "CREATE TEMP TABLE one(n CHECK(n=0));
             INSERT INTO one SELECT count(*) FROM tracks WHERE metadata_revision<>7;"
                .into(),
        )
        .unwrap();
        // It read one song anew, whose file had changed: these columns are older than the file.
        db.execute_test_sql(
            "UPDATE tracks SET composer='Before',tags_mtime=tags_mtime-1
             WHERE filename LIKE '%.mp3';"
                .into(),
        )
        .unwrap();
        assert_eq!(scan(&db), (1, 1));
        assert_eq!(songs(&db), read);
        // Tags of an older revision are read again as well.
        db.execute_test_sql("UPDATE tracks SET tags_revision=0;".into())
            .unwrap();
        assert_eq!(scan(&db), (2, 0));
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    /// What the tags read once more cost a large library (`--ignored --nocapture`, SONGS=20000).
    #[test]
    #[ignore = "a measurement"]
    fn credits_upgrade_cost() {
        let songs: usize = std::env::var("SONGS").map_or(2_000, |n| n.parse().unwrap());
        let root = std::env::temp_dir().join(format!("reborn-credits-cost-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.join("music"),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        for i in 0..songs {
            let folder = source.root.join(format!("{}", i / 12));
            fs::create_dir_all(&folder).unwrap();
            let name = ["credits.mp3", "credits.flac"][i % 2];
            fs::copy(fixture(name), folder.join(format!("{i}-{name}"))).unwrap();
        }
        let written = || -> u64 {
            let io = fs::read_to_string("/proc/self/io").unwrap();
            let line = io.lines().find_map(|l| l.strip_prefix("wchar: "));
            line.unwrap().parse().unwrap()
        };
        let path = root.join("library.sqlite");
        let size = || fs::metadata(&path).unwrap().len();
        let step = |name: &str, db: &Database| {
            let (at, before) = (Instant::now(), written());
            let never = AtomicBool::new(false);
            let sources = std::slice::from_ref(&source);
            let done = scan_sources_with_identity(db, sources, &log, &never, |_| true).unwrap();
            println!(
                "COST {name}: {} read, {} kept, {:.1} s, {} KB written, library {} KB",
                done.rescanned,
                done.reused,
                at.elapsed().as_secs_f32(),
                (written() - before) / 1024,
                size() / 1024
            );
        };
        let db = Database::spawn(path.clone(), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        step("new library", &db);
        step("nothing changed", &db);
        db.execute_test_sql(
            "UPDATE tracks SET composer='',compilation=0,tag_rating=NULL,tags_mtime=0,
             tags_revision=0;"
                .into(),
        )
        .unwrap();
        step("upgrade", &db);
        step("nothing changed", &db);
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn series_revision_rereads_only_the_audiobooks() {
        let root =
            std::env::temp_dir().join(format!("reborn-series-upgrade-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Audiobooks/Fixture")).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        fs::copy(fixture("metadata/tags.flac"), root.join("song.flac")).unwrap();
        fs::copy(
            fixture("book-series.mp3"),
            root.join("Audiobooks/Fixture/01.mp3"),
        )
        .unwrap();
        let series = |db: &Database| -> Vec<(String, String)> {
            let mut all: Vec<_> = db
                .list(Filter {
                    limit: 10,
                    ..Filter::default()
                })
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .into_iter()
                .map(|t| (t.series, t.series_part))
                .collect();
            all.sort();
            all
        };
        let scan = |db: &Database| {
            scan_sources_with_identity(
                db,
                std::slice::from_ref(&source),
                &log,
                &AtomicBool::new(false),
                |_| true,
            )
            .unwrap()
        };
        let tagged = vec![
            (String::new(), String::new()),
            ("Fixture Series".to_owned(), "2.5".to_owned()),
        ];
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        assert_eq!(scan(&db).rescanned, 2);
        assert_eq!(series(&db), tagged);
        // A revision-6 library: no series columns yet.
        db.execute_test_sql(
            "UPDATE tracks SET metadata_revision=6; ALTER TABLE tracks DROP COLUMN series;
             ALTER TABLE tracks DROP COLUMN series_part;"
                .into(),
        )
        .unwrap();
        db.shutdown(Duration::from_secs(5)).unwrap();
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        let first = scan(&db);
        assert_eq!((first.rescanned, first.reused), (1, 1), "the book only");
        assert_eq!(series(&db), tagged);
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn extractor_revision_refreshes_old_rows_once_without_a_library_rebuild() {
        let root =
            std::env::temp_dir().join(format!("reborn-ingest-upgrade-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let log = Observer::new(&root.join("logs")).unwrap();
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        let source = Source {
            id: "internal".into(),
            kind: MediaSource::Internal,
            root: root.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        };
        db.sources(vec![source.clone()]).unwrap();
        fs::copy(fixture("metadata/tags.aiff"), root.join("song.aiff")).unwrap();
        let scan = || {
            scan_sources_with_identity(
                &db,
                std::slice::from_ref(&source),
                &log,
                &AtomicBool::new(false),
                |_| true,
            )
            .unwrap()
        };
        assert_eq!(scan().rescanned, 1);
        db.execute_test_sql("UPDATE tracks SET metadata_revision=0,artist='old extractor'; ALTER TABLE tracks DROP COLUMN metadata_revision;".into()).unwrap();
        db.shutdown(Duration::from_secs(5)).unwrap();
        // Reopening performs the additive migration on an actual schema-1 DB.
        let db = Database::spawn(root.join("library.sqlite"), log.clone()).unwrap();
        db.sources(vec![source.clone()]).unwrap();
        let scan = || {
            scan_sources_with_identity(
                &db,
                std::slice::from_ref(&source),
                &log,
                &AtomicBool::new(false),
                |_| true,
            )
            .unwrap()
        };
        assert_eq!(scan().rescanned, 1);
        assert_eq!(scan().reused, 1);
        let rows = db
            .list(Filter {
                limit: 10,
                ..Filter::default()
            })
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(rows[0].artist, "Björk");
        fs::write(root.join("bad.flac"), b"bad media").unwrap();
        let result = scan();
        assert_eq!(result.reused, 1);
        assert_eq!(result.rescanned, 0);
        assert_eq!((result.failures, result.unreadable), (0, 1));
        db.shutdown(Duration::from_secs(5)).unwrap();
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn same_size_and_mtime_replacement_is_rejected_during_parse() {
        let root =
            std::env::temp_dir().join(format!("reborn-ingest-revision-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("track");
        fs::write(&path, b"old").unwrap();
        let before = fs::metadata(&path).unwrap();
        assert!(same_file(&before, &fs::metadata(&path).unwrap()));
        let replacement = root.join("replacement");
        fs::write(&replacement, b"new").unwrap();
        fs::File::open(&replacement)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(before.modified().unwrap()))
            .unwrap();
        fs::rename(replacement, &path).unwrap();
        let after = fs::metadata(&path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(file_mtime(&before), file_mtime(&after));
        assert!(!same_file(&before, &after));
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod parallel_read_tests {
    use super::{read_parallel, read_tags, FileStamp, TagRead};
    use std::{fs, path::PathBuf, sync::atomic::AtomicBool};

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fixtures")
            .join(name)
    }

    fn summary(read: &TagRead) -> String {
        match read {
            TagRead::Parsed {
                metadata, changed, ..
            } => format!("{}:{}:{changed}", metadata.codec, metadata.sample_rate),
            TagRead::Failed { .. } => "failed".into(),
            TagRead::Fatal(e) => format!("fatal {e}"),
            TagRead::Panicked => "panicked".into(),
            TagRead::Unread => "unread".into(),
        }
    }

    #[test]
    fn several_workers_read_every_file_and_keep_the_order() {
        let garbage =
            std::env::temp_dir().join(format!("reborn-garbage-{}.flac", std::process::id()));
        fs::write(&garbage, b"not audio").unwrap();
        let names = [
            "flac-16-44100.flac",
            "flac-24-96000.flac",
            "mp3.mp3",
            "opus.opus",
            "flac-16-48000.flac",
        ];
        let mut paths: Vec<PathBuf> = (0..6)
            .flat_map(|_| names.iter().map(|n| fixture(n)))
            .collect();
        paths.insert(7, garbage.clone());
        let pending: Vec<_> = paths
            .iter()
            .map(|path| {
                let metadata = fs::metadata(path).unwrap();
                let stamp = FileStamp {
                    path: path.clone(),
                    size: metadata.len(),
                    mtime: 0,
                    metadata: Some(metadata),
                };
                (stamp, (String::new(), path.clone(), 0, 0), path.clone())
            })
            .collect();
        let expected: Vec<String> = pending
            .iter()
            .map(|(file, _, path)| summary(&read_tags(path, file.metadata.as_ref())))
            .collect();
        assert_eq!(expected[7], "failed");
        assert!(
            expected
                .iter()
                .filter(|e| e.starts_with("flac:96000"))
                .count()
                == 6
        );
        let stop = AtomicBool::new(false);
        let parallel: Vec<String> = read_parallel(&pending, 3, &stop)
            .iter()
            .map(summary)
            .collect();
        fs::remove_file(garbage).unwrap();
        assert_eq!(parallel, expected);
    }
}
#[cfg(test)]
mod quick_scan_tests {
    use super::*;

    struct Library {
        media: PathBuf,
        source: Source,
        db: Database,
        log: Observer,
    }
    impl Library {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "reborn-quick-{label}-{}-{}",
                std::process::id(),
                reborn_observability::wall_ms()
            ));
            // The database lives beside the music: its writes must not touch the scanned folders.
            let media = root.join("media");
            let album = media.join("Artist/Album");
            fs::create_dir_all(&album).unwrap();
            fs::create_dir_all(media.join("Other")).unwrap();
            let tone =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
            fs::copy(&tone, album.join("1.flac")).unwrap();
            fs::copy(&tone, album.join("2.flac")).unwrap();
            fs::copy(&tone, media.join("top.flac")).unwrap();
            fs::write(media.join("Other/broken.mp3"), b"this is not audio").unwrap();
            fs::write(media.join("Other/mix.m3u"), b"../top.flac\n").unwrap();
            let log = Observer::new(&root.join("logs")).unwrap();
            let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
            let source = Source {
                id: "internal".into(),
                kind: MediaSource::Internal,
                root: media.clone(),
                online: true,
                mount: "test".into(),
                mount_id: None,
            };
            db.sources(vec![source.clone()]).unwrap();
            Self {
                media,
                source,
                db,
                log,
            }
        }
        fn scan(&self, mode: ScanMode, free: Option<u64>) -> ScanMetrics {
            let stats = scan_sources(
                &self.db,
                std::slice::from_ref(&self.source),
                &self.log,
                &AtomicBool::new(false),
                |_| true,
                mode,
                |_| free,
                &mut Unreadable::default(),
            )
            .unwrap();
            assert!(stats.complete, "{stats:?}");
            stats
        }
        fn paths(&self) -> Vec<PathBuf> {
            let mut paths: Vec<_> = self
                .db
                .list(Filter {
                    limit: 100,
                    ..Default::default()
                })
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap()
                .into_iter()
                .map(|t| t.path.strip_prefix(&self.media).unwrap().to_path_buf())
                .collect();
            paths.sort();
            paths
        }
    }

    /// Two folders with more playlists together than are listed; how many each has.
    fn too_many_playlists(lib: &Library) -> usize {
        let each = reborn_platform::playlists::MAX_PLAYLISTS * 6 / 10;
        for folder in ["Mixes A", "Mixes B"] {
            fs::create_dir_all(lib.media.join(folder)).unwrap();
            for n in 0..each {
                let file = format!("mix {n}.m3u");
                fs::write(lib.media.join(folder).join(file), "#EXTM3U\n").unwrap();
            }
        }
        each
    }

    #[test]
    fn playlists_beyond_the_cap_come_back_when_there_is_room() {
        let lib = Library::new("playlist-room");
        let each = too_many_playlists(&lib);
        let first = lib.scan(ScanMode::Quick, Some(7));
        let named = &first.playlists[0].1;
        assert_eq!(named.len(), reborn_platform::playlists::MAX_PLAYLISTS);
        let count = |folder: &str, of: &[PathBuf]| {
            let root = lib.media.join(folder);
            of.iter().filter(|p| p.starts_with(&root)).count()
        };
        // The folder whose playlists are all listed is emptied; the other is not touched.
        let a_is_whole = count("Mixes A", named) == each;
        let (whole, other) = if a_is_whole {
            ("Mixes A", "Mixes B")
        } else {
            ("Mixes B", "Mixes A")
        };
        for entry in fs::read_dir(lib.media.join(whole)).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let again = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!(count(other, &again.playlists[0].1), each);
    }

    #[test]
    fn folder_records_cut_at_the_cap_are_read_again_once() {
        let lib = Library::new("playlist-records");
        lib.scan(ScanMode::Quick, Some(7));
        // As image 24909 leaves them.
        let old = METADATA_REVISION | 1 << 16 | TAGS_REVISION << 32;
        // Through the writer: the scan's own record may still wait there.
        lib.db
            .execute_test_sql(format!("UPDATE scan_volumes SET revision={old}"))
            .unwrap();
        let again = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!(again.folders_skipped, 0, "walked whole");
        let third = lib.scan(ScanMode::Quick, Some(7));
        assert!(third.folders_skipped > 0, "only once");
    }

    #[test]
    fn unchanged_folders_are_not_read_again_and_count_as_before() {
        let lib = Library::new("unchanged");
        let first = lib.scan(ScanMode::Quick, Some(7));
        // Nothing recorded yet: a whole walk.
        assert!(!first.quick);
        assert_eq!(
            (first.discovered, first.rescanned, first.unreadable),
            (4, 3, 1)
        );
        let again = lib.scan(ScanMode::Quick, Some(7));
        assert!(again.quick);
        assert_eq!(again.folders_skipped, 4);
        assert_eq!(
            (
                again.discovered,
                again.reused,
                again.unreadable,
                again.rescanned,
                again.removed
            ),
            (4, 3, 1, 0, 0)
        );
        assert_eq!(again.playlists, first.playlists);
        assert_eq!(again.playlists[0].1, vec![lib.media.join("Other/mix.m3u")]);
        assert_eq!(lib.paths().len(), 3, "rows of skipped folders are kept");
        // The unread file is named by each scan, not only by the one that met it (Y2Reborn #304).
        assert_eq!(first.unread_files.len(), 1);
        assert_eq!(again.unread_files, first.unread_files);
        // And the record carries over to the scan after.
        assert_eq!(lib.scan(ScanMode::Quick, Some(7)).folders_skipped, 4);
        // An update that reads more files looks into every folder once, also for the unread one.
        lib.db
            .execute_test_sql("UPDATE scan_volumes SET revision=revision-65536".into())
            .unwrap();
        let updated = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!((updated.quick, updated.folders_skipped), (false, 0));
        assert_eq!((updated.reused, updated.unreadable), (3, 1));
        assert_eq!(lib.scan(ScanMode::Quick, Some(7)).folders_skipped, 4);
        lib.db.stop();
    }

    #[test]
    fn hidden_folders_and_files_stay_out_and_dotted_album_folders_stay_in() {
        // Y2Reborn #258: a Linux file manager's trash on the card was scanned into the library.
        let lib = Library::new("hidden");
        let tone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        let trash = lib.media.join(".Trash-1000/files");
        fs::create_dir_all(&trash).unwrap();
        fs::copy(&tone, trash.join("deleted.flac")).unwrap();
        fs::copy(&tone, lib.media.join("Artist/Album/.hidden.flac")).unwrap();
        let dotted = lib.media.join("Artist/...And Justice for All");
        fs::create_dir_all(&dotted).unwrap();
        fs::copy(&tone, dotted.join("1.flac")).unwrap();
        let expected = vec![
            PathBuf::from("Artist/...And Justice for All/1.flac"),
            PathBuf::from("Artist/Album/1.flac"),
            PathBuf::from("Artist/Album/2.flac"),
            PathBuf::from("top.flac"),
        ];
        lib.scan(ScanMode::Quick, Some(7));
        assert_eq!(lib.paths(), expected);
        // A quick scan over the recorded folders keeps them out too.
        assert!(lib.scan(ScanMode::Quick, Some(7)).quick);
        assert_eq!(lib.paths(), expected);
        lib.db.stop();
    }

    #[test]
    fn a_folder_with_a_new_time_is_read_and_its_deletions_pruned() {
        let lib = Library::new("changed");
        lib.scan(ScanMode::Quick, Some(7));
        fs::remove_file(lib.media.join("Artist/Album/2.flac")).unwrap();
        // Same free space (a rename on the player, say): only the album is read.
        let stats = lib.scan(ScanMode::Quick, Some(7));
        assert!(stats.quick);
        assert_eq!(stats.folders_skipped, 3);
        assert_eq!((stats.removed, stats.discovered), (1, 3));
        assert_eq!(
            lib.paths(),
            vec![
                PathBuf::from("Artist/Album/1.flac"),
                PathBuf::from("top.flac")
            ]
        );
        lib.db.stop();
    }

    #[test]
    fn other_free_space_or_scan_for_music_reads_every_folder() {
        let lib = Library::new("free");
        lib.scan(ScanMode::Quick, Some(7));
        let tone = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/tone.flac");
        // A computer adds a song without changing the album's time: the free space tells.
        let album = lib.media.join("Artist/Album");
        let time = fs::metadata(&album).unwrap().modified().unwrap();
        fs::copy(&tone, album.join("3.flac")).unwrap();
        fs::File::open(&album).unwrap().set_modified(time).unwrap();
        let unchanged_free = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!(
            unchanged_free.rescanned, 0,
            "the trade-off: trusted folder time"
        );
        let stats = lib.scan(ScanMode::Quick, Some(8));
        assert!(!stats.quick);
        assert_eq!((stats.folders_skipped, stats.rescanned), (0, 1));
        // Scan for Music never trusts the record, but leaves one for the next scan.
        let all = lib.scan(ScanMode::Walk, Some(8));
        assert_eq!(
            (all.quick, all.folders_skipped, all.discovered),
            (false, 0, 5)
        );
        assert!(lib.scan(ScanMode::Quick, Some(8)).quick);
        // No fingerprint (a FAT32 card): every folder, and the record is dropped.
        assert!(!lib.scan(ScanMode::Quick, None).quick);
        assert!(!lib.scan(ScanMode::Quick, Some(8)).quick);
        lib.db.stop();
    }

    #[test]
    fn unplayable_audio_is_counted_by_type_and_kept_for_skipped_folders() {
        let lib = Library::new("unplayable");
        fs::write(lib.media.join("Other/a.wma"), b"x").unwrap();
        fs::write(lib.media.join("Other/b.WMA"), b"x").unwrap();
        fs::write(lib.media.join("Artist/Album/c.dsf"), b"x").unwrap();
        fs::write(lib.media.join("Artist/Album/cover.jpg"), b"x").unwrap();
        let expected = unplayable::Counts::from([("dsf".into(), 1), ("wma".into(), 2)]);
        let first = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!((first.unplayable, first.discovered), (expected.clone(), 4));
        // Unchanged folders are not read, their counts come from the record.
        let again = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!(
            (again.folders_skipped, again.unplayable),
            (4, expected.clone())
        );
        // Counts an older Reborn left stale (another folder time) or never wrote: the folder is
        // read again, the rest stays skipped.
        let other = lib.media.join("Other").to_string_lossy().into_owned();
        let stale = format!("UPDATE scan_folder_unplayable SET mtime=mtime+1 WHERE path='{other}'");
        lib.db.execute_test_sql(stale).unwrap();
        let read = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!(
            (read.folders_skipped, read.unplayable),
            (3, expected.clone())
        );
        lib.db
            .execute_test_sql("DELETE FROM scan_folder_unplayable".into())
            .unwrap();
        let none = lib.scan(ScanMode::Quick, Some(7));
        assert_eq!((none.folders_skipped, none.unplayable), (0, expected));
        lib.db.stop();
    }

    #[test]
    fn songs_missed_when_the_card_went_away_are_read_when_it_is_back() {
        let lib = Library::new("card-pulled");
        fs::remove_dir_all(lib.media.join("Other")).unwrap();
        fs::remove_file(lib.media.join("top.flac")).unwrap();
        let (artist, away) = (lib.media.join("Artist"), lib.media.with_file_name("away"));
        let mut unreadable = Unreadable::default();
        let scan = |unreadable: &mut Unreadable, mode, present: &dyn Fn() -> bool| {
            scan_sources(
                &lib.db,
                std::slice::from_ref(&lib.source),
                &lib.log,
                &AtomicBool::new(false),
                |_| present(),
                mode,
                |_| Some(7),
                unreadable,
            )
            .unwrap()
        };
        let checks = std::cell::Cell::new(0);
        // The fifth check (after the root's two, Artist, Album) is the last before tags are read.
        let pulled = scan(&mut unreadable, ScanMode::Quick, &|| {
            checks.set(checks.get() + 1);
            if checks.get() == 5 {
                fs::rename(&artist, &away).unwrap();
            }
            checks.get() <= 5
        });
        assert!(!pulled.complete);
        assert_eq!((pulled.discovered, pulled.unreadable), (2, 2));
        assert!(lib.paths().is_empty());
        // The card is back, its files untouched.
        fs::rename(&away, &artist).unwrap();
        let back = scan(&mut unreadable, ScanMode::Quick, &|| true);
        let asked = scan(&mut unreadable, ScanMode::Walk, &|| true);
        // A restart forgets the unreadable files, but not the folder records.
        let restarted = scan(&mut Unreadable::default(), ScanMode::Quick, &|| true);
        assert_eq!(
            (back.rescanned, asked.rescanned, restarted.rescanned),
            (2, 0, 0),
            "songs read by: card back, Scan for Music, restart; library {:?}",
            lib.paths()
        );
        lib.db.stop();
    }

    #[test]
    fn mount_type_comes_from_the_longest_matching_mount() {
        let info = "22 1 179:5 / / ro - ext4 /dev/mmcblk0p5 ro\n\
                    34 22 179:9 / /media/sd ro,noatime - exfat /dev/mmcblk1p1 ro\n";
        assert_eq!(
            mount_for_path(Path::new("/media/sd/Music"), info),
            Some((34, "exfat".into()))
        );
        assert_eq!(mount_id_for_path(Path::new("/data"), info), Some(22));
    }

    fn scan_whatever(lib: &Library) -> ScanMetrics {
        scan_sources(
            &lib.db,
            std::slice::from_ref(&lib.source),
            &lib.log,
            &AtomicBool::new(false),
            |_| true,
            ScanMode::Walk,
            |_| Some(7),
            &mut Unreadable::default(),
        )
        .unwrap()
    }

    #[test]
    fn a_song_dated_before_1970_does_not_keep_deleted_songs() {
        let lib = Library::new("old-date");
        let old = UNIX_EPOCH - Duration::from_secs(86_400);
        let album = lib.media.join("Artist/Album");
        let file = fs::File::options()
            .write(true)
            .open(album.join("1.flac"))
            .unwrap();
        file.set_modified(old).unwrap();
        fs::File::open(&album).unwrap().set_modified(old).unwrap();
        let first = scan_whatever(&lib);
        fs::remove_file(lib.media.join("top.flac")).unwrap();
        let second = scan_whatever(&lib);
        assert_eq!(
            (first.complete, second.complete, lib.paths()),
            (
                true,
                true,
                vec!["Artist/Album/1.flac".into(), "Artist/Album/2.flac".into()]
            )
        );
        lib.db.stop();
    }

    #[test]
    fn folders_too_deep_to_read_do_not_keep_deleted_songs() {
        let lib = Library::new("deep");
        fs::create_dir_all(lib.media.join(vec!["d"; 40].join("/"))).unwrap();
        let first = scan_whatever(&lib);
        fs::remove_file(lib.media.join("top.flac")).unwrap();
        let second = scan_whatever(&lib);
        assert_eq!((first.complete, second.complete), (true, true));
        assert_eq!((first.too_deep, second.too_deep), (1, 1), "but told");
        assert_eq!(lib.paths().len(), 2);
        lib.db.stop();
    }

    #[test]
    fn a_name_written_in_two_unicode_forms_is_one_artist() {
        let path = std::env::temp_dir().join(format!("reborn-nfc-{}.db", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut c = open(&path).unwrap();
        c.execute(
            "INSERT INTO sources(id,root,online) VALUES('internal','/m',1)",
            [],
        )
        .unwrap();
        let named = |n: i64, artist: &str| Track {
            source_id: "internal".into(),
            path: format!("/m/{n}.flac").into(),
            filename: format!("{n}.flac"),
            title: "T".into(),
            artist: artist.into(),
            online: true,
            ..Default::default()
        };
        batch(
            &mut c,
            vec![named(1, "Beyonc\u{e9}"), named(2, "Beyonce\u{301}")],
            1,
        )
        .unwrap();
        let artists: Vec<String> = catalog(&mut c)
            .unwrap()
            .into_iter()
            .map(|t| t.artist)
            .collect();
        assert_eq!(artists, ["Beyonc\u{e9}", "Beyonc\u{e9}"]);
        let _ = fs::remove_file(&path);
    }
}
