use super::*;
use crate::{books::Shelf, play_stats::PlayStats, AppModel, QueueEntryId, Track};
use std::os::unix::fs::MetadataExt;

/// 2026-12-24.
const TODAY: u64 = 1_798_070_400;

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("copies-{name}-{nanos}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn file(&self) -> PathBuf {
        self.0.join("list.json")
    }
    fn copies(&self) -> Vec<PathBuf> {
        let found = fs::read_dir(self.0.join("copies")).into_iter().flatten();
        found.map(|e| e.unwrap().path()).collect()
    }
    fn rejected(&self) -> Vec<Vec<u8>> {
        let files = fs::read_dir(&self.0).unwrap().flatten().map(|e| e.path());
        files
            .filter(|p| p.to_string_lossy().contains(".rejected-"))
            .map(|p| fs::read(p).unwrap())
            .collect()
    }
    /// Every list the copies hold.
    fn held(&self) -> Vec<Vec<u32>> {
        let copies = self.copies().into_iter();
        copies
            .map(|p| read(&fs::read(p).unwrap()).expect("a copy that reads"))
            .collect()
    }
    fn load(&self) -> Option<Vec<u32>> {
        load(&self.file(), read)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn read(bytes: &[u8]) -> Option<Vec<u32>> {
    serde_json::from_slice(bytes).ok()
}
fn check(bytes: &[u8]) -> Option<bool> {
    read(bytes).map(|list| !list.is_empty())
}
fn at(boot: &str, up: u64, wall: u64) -> Now {
    Now {
        up,
        wall,
        boot: boot.into(),
    }
}
/// `list` saved on day `day` of one long run with a set clock.
fn on_day(keeper: &mut Keeper, folder: &Folder, day: u64, list: &[u32]) {
    let now = at("one", 100 + day * DAY, TODAY + day * DAY);
    let bytes = serde_json::to_vec(list).unwrap();
    keeper.save(&now, &folder.file(), &bytes, check).unwrap();
}
/// What a damaged `good` may look like; `wrong` is JSON of another shape.
fn damages(good: &[u8], wrong: &str) -> Vec<Vec<u8>> {
    let mut all: Vec<_> = [0, 1, good.len() / 3, good.len() / 2, good.len() - 1]
        .iter()
        .map(|&n| good[..n].to_vec())
        .collect();
    all.push(vec![0; good.len()]);
    all.push(wrong.into());
    all
}

#[test]
fn a_damaged_file_comes_back_from_its_copy_and_is_kept_aside() {
    let folder = Folder::new("back");
    on_day(&mut Keeper::default(), &folder, 0, &[1, 2, 3]);
    assert_eq!(
        fs::read(folder.file()).unwrap(),
        b"[1,2,3]",
        "the file as before"
    );
    for (n, bad) in damages(b"[1,2,3]", r#"{"a":1}"#).into_iter().enumerate() {
        fs::write(folder.file(), &bad).unwrap();
        assert_eq!(folder.load(), Some(vec![1, 2, 3]), "{bad:?}");
        assert_eq!(fs::read(folder.file()).unwrap(), b"[1,2,3]", "written back");
        let rejected = folder.rejected();
        assert!(rejected.len() == n + 1 && rejected.contains(&bad));
    }
    let told = take_restored(&folder.0);
    assert_eq!(told.len(), 7);
    assert!(told
        .iter()
        .all(|r| r.path == folder.file() && r.kept.is_some()));
    assert!(take_restored(&folder.0).is_empty(), "told once");
}

#[test]
fn a_damaged_session_comes_back_with_its_queue() {
    let folder = Folder::new("session");
    let path = folder.0.join("session.json");
    let track = |id| Track {
        id,
        path: format!("/m/{id}.flac").into(),
        ..Default::default()
    };
    let mut m = AppModel {
        queue: (1..=40).map(track).collect(),
        queue_entry_ids: (1..=40).map(QueueEntryId).collect(),
        queue_position: 7,
        position_ms: 9_000,
        ..Default::default()
    };
    m.settings.volume = 11;
    m.checkpoint(&path).unwrap();
    let good = fs::read(&path).unwrap();
    for bad in damages(&good, r#"{"schema":3,"model":{"settings":{}}}"#) {
        fs::write(&path, &bad).unwrap();
        assert!(AppModel::restore(&path).is_err());
        let (back, kept) = restore(&path, |b| AppModel::read(b).ok());
        let back = back.expect("a session");
        assert_eq!((back.queue.len(), back.queue_position), (40, 7));
        assert_eq!((back.position_ms, back.settings.volume), (9_000, 11));
        assert_eq!(fs::read(kept.unwrap()).unwrap(), bad);
        assert_eq!(AppModel::restore(&path).unwrap().queue.len(), 40);
    }
}

#[test]
fn damaged_play_counts_come_back() {
    let folder = Folder::new("plays");
    let path = folder.0.join("play-stats.json");
    let song = Track {
        path: "/m/a.flac".into(),
        duration_ms: 200_000,
        online: true,
        ..Default::default()
    };
    let mut stats = PlayStats::default();
    stats.record(&song);
    stats.save(&path).unwrap();
    for bad in damages(&fs::read(&path).unwrap(), "[]") {
        fs::write(&path, &bad).unwrap();
        assert_eq!(PlayStats::load(&path).plays(&song), 1, "{bad:?}");
    }
}

#[test]
fn a_damaged_file_never_becomes_a_copy() {
    let folder = Folder::new("damaged");
    let keeper = &mut Keeper::default();
    on_day(keeper, &folder, 0, &[1]);
    for day in 1..40 {
        // Damaged on the disk, then saved over; and bytes that would not read again.
        fs::write(folder.file(), [0; 9]).unwrap();
        let now = at("one", 100 + day * DAY, TODAY + day * DAY);
        keeper.save(&now, &folder.file(), b"[nul", check).unwrap();
        assert_eq!(folder.held(), [[1]], "day {day}");
    }
    on_day(keeper, &folder, 40, &[2]);
    assert_eq!(folder.held().len(), 2, "copies go on");
}

#[test]
fn an_emptied_file_never_replaces_the_copies() {
    let folder = Folder::new("emptied");
    let keeper = &mut Keeper::default();
    for day in 0..6 {
        on_day(keeper, &folder, day, &[1, 2, day as u32]);
    }
    let before = folder.held();
    assert_eq!(before.len(), 3);
    for day in 6..60 {
        on_day(keeper, &folder, day, &[]);
    }
    assert_eq!(folder.held(), before);
    fs::write(folder.file(), "[").unwrap();
    assert_eq!(folder.load(), Some(vec![1, 2, 5]));
}

#[test]
fn some_bad_days_leave_an_older_copy() {
    for good in 1..60 {
        let folder = Folder::new("bad-days");
        let keeper = &mut Keeper::default();
        for day in 0..good {
            on_day(keeper, &folder, day, &[1]);
        }
        for bad in 0..5 {
            on_day(keeper, &folder, good + bad, &[9]);
        }
        assert!(
            folder.held().contains(&vec![1]),
            "{good} good days, five bad ones"
        );
    }
}

#[test]
fn a_missing_file_stays_empty_and_its_copies_go() {
    let folder = Folder::new("missing");
    on_day(&mut Keeper::default(), &folder, 0, &[1]);
    assert_eq!(folder.held(), [[1]]);
    fs::remove_file(folder.file()).unwrap();
    assert_eq!(folder.load(), None);
    assert!(folder.copies().is_empty() && !folder.file().exists());
    assert!(take_restored(&folder.0).is_empty());
}

#[test]
fn what_was_forgotten_stays_forgotten() {
    let folder = Folder::new("forgotten");
    let keeper = &mut Keeper::default();
    for day in 0..9 {
        on_day(keeper, &folder, day, &[1, 2]);
    }
    let other = folder.0.join("other.json");
    keeper
        .save(&at("one", 9 * DAY, TODAY), &other, b"[7]", check)
        .unwrap();
    assert_eq!(folder.held().len(), 4);
    keeper.forget(&folder.file());
    assert_eq!(folder.held(), [[7]], "only its own copies go");
    // The next save is copied at once, empty or not.
    on_day(keeper, &folder, 8, &[]);
    fs::write(folder.file(), "[").unwrap();
    assert_eq!(folder.load(), Some(vec![]));
}

#[test]
fn copies_stay_few_and_spread_over_400_days() {
    let folder = Folder::new("days");
    let mut keeper = Keeper::default();
    let mut made = 0;
    let mut newest = vec![];
    for day in 0..400u64 {
        // A restart now and then; twenty saves a day.
        if day % 7 == 0 {
            keeper = Keeper::default();
        }
        for save in 0..20 {
            let now = at(
                &format!("boot{}", day / 7),
                (day % 7) * DAY + save * HOUR,
                TODAY + day * DAY + save * HOUR,
            );
            let bytes = format!("[{day},{save}]");
            keeper
                .save(&now, &folder.file(), bytes.as_bytes(), check)
                .unwrap();
        }
        let mut names = folder.copies();
        names.sort();
        assert!((1..=3).contains(&names.len()), "day {day}: {names:?}");
        made += usize::from(names != newest);
        newest = names;
    }
    assert_eq!(made, 400, "one a day");
    let mut days: Vec<_> = folder.held().iter().map(|c| 399 - c[0]).collect();
    days.sort_unstable();
    assert!(days[0] == 0 && days[2] >= 5, "ages in days: {days:?}");
}

#[test]
fn a_save_with_no_copy_due_touches_nothing_else() {
    let folder = Folder::new("quiet");
    let keeper = &mut Keeper::default();
    on_day(keeper, &folder, 0, &[1]);
    let look = || {
        let dir = folder.0.join("copies");
        let mut seen = folder.copies();
        assert_eq!(seen.len(), 1);
        seen.push(dir);
        let meta = seen.iter().map(|p| fs::metadata(p).unwrap());
        meta.map(|m| (m.ino(), m.ctime(), m.ctime_nsec()))
            .collect::<Vec<_>>()
    };
    let before = look();
    for n in 1..200 {
        let now = at("one", 100 + n * 400, TODAY + n * 400);
        let never = |_: &[u8]| panic!("read again");
        keeper.save(&now, &folder.file(), b"[2]", never).unwrap();
    }
    assert_eq!(look(), before);
}

#[test]
fn an_unset_clock_neither_stops_the_copies_nor_makes_one_at_each_save() {
    let folder = Folder::new("unset");
    // Every start is 1970 again: one copy a start, once it has run a while.
    for boot in 0..30u32 {
        let keeper = &mut Keeper::default();
        for minute in 0..120 {
            let up = 20 + minute * 60;
            let bytes = format!("[{boot},{minute}]");
            let now = at(&format!("b{boot}"), up, up);
            keeper
                .save(&now, &folder.file(), bytes.as_bytes(), check)
                .unwrap();
        }
        let of_boot = folder.held().iter().filter(|c| c[0] == boot).count();
        assert_eq!(of_boot, 1, "boot {boot}");
    }
    // One long run without a clock: one a day.
    let keeper = &mut Keeper::default();
    for hour in 0..24 * 30 {
        let now = at("long", hour * HOUR, hour * HOUR);
        let bytes = format!("[99,{}]", hour / 24);
        keeper
            .save(&now, &folder.file(), bytes.as_bytes(), check)
            .unwrap();
    }
    assert!(folder.held().contains(&vec![99, 29]));
}

#[test]
fn a_clock_that_jumps_makes_no_copy_and_stops_none() {
    let folder = Folder::new("jumps");
    // Set, unset, years ahead and back between saves of one day; the app starts again each time.
    for n in 0..80u64 {
        let wall = [TODAY, 30, TODAY + 9_000 * DAY, TODAY - 700 * DAY][n as usize % 4];
        let now = at("one", 1_000 + n * 60, wall);
        let keeper = &mut Keeper::default();
        let bytes = format!("[{n}]");
        keeper
            .save(&now, &folder.file(), bytes.as_bytes(), check)
            .unwrap();
    }
    assert_eq!(folder.held(), [[0]]);
    // Copied while the clock was years ahead, then right again after a restart.
    let ahead = at("one", 1_000 + 2 * DAY, TODAY + 9_000 * DAY);
    let keeper = &mut Keeper::default();
    keeper
        .save(&ahead, &folder.file(), b"[500]", check)
        .unwrap();
    for day in 0..3 {
        let now = at("two", 50 + day * DAY, TODAY + day * DAY);
        let bytes = format!("[{}]", 600 + day);
        let keeper = &mut Keeper::default();
        keeper
            .save(&now, &folder.file(), bytes.as_bytes(), check)
            .unwrap();
    }
    assert!(folder.held().contains(&vec![602]));
}

#[test]
fn a_copy_that_cannot_be_made_never_fails_a_save() {
    let folder = Folder::new("no-room");
    fs::write(folder.0.join("copies"), "a file in the way").unwrap();
    let keeper = &mut Keeper::default();
    let mut asked = 0;
    for n in 0..50 {
        let count = |b: &[u8]| {
            asked += 1;
            check(b)
        };
        let now = at("one", n * 60, TODAY + n * 60);
        keeper.save(&now, &folder.file(), b"[1]", count).unwrap();
    }
    assert_eq!(asked, 1, "not tried again at each save");
    assert_eq!(folder.load(), Some(vec![1]));
    fs::write(folder.file(), "[").unwrap();
    assert_eq!(folder.load(), None, "as without copies");
    assert_eq!(folder.rejected(), [b"["]);
}

#[test]
fn copies_are_private() {
    let folder = Folder::new("private");
    on_day(&mut Keeper::default(), &folder, 0, &[1]);
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
    assert_eq!(mode(&folder.0.join("copies")), 0o700);
    assert_eq!(mode(&folder.copies()[0]), 0o600);
}

#[test]
fn an_empty_shelf_is_still_a_shelf() {
    let bytes = serde_json::to_vec(&Shelf::default()).unwrap();
    assert_eq!(Shelf::read(&bytes), Some(Shelf::default()));
    assert_eq!(Shelf::read(b"{}"), None, "JSON of another shape");
}

/// Opening `path` fails as for a file without rights, also for root: the good file is behind it.
fn block(path: &Path) {
    fs::rename(path, path.with_extension("good")).unwrap();
    std::os::unix::fs::symlink(path, path).unwrap();
}
fn unblock(path: &Path) {
    fs::remove_file(path).unwrap();
    fs::rename(path.with_extension("good"), path).unwrap();
}

#[test]
fn a_file_that_cannot_be_opened_is_not_taken_for_damaged() {
    let folder = Folder::new("unread");
    on_day(&mut Keeper::default(), &folder, 0, &[1, 2, 3]);
    block(&folder.file());
    assert_eq!(folder.load(), Some(vec![1, 2, 3]), "its copy is read");
    assert!(folder.rejected().is_empty() && take_restored(&folder.0).is_empty());
    assert!(fs::symlink_metadata(folder.file()).unwrap().is_symlink());
    save(&folder.file(), b"[]", check).unwrap();
    unblock(&folder.file());
    assert_eq!(fs::read(folder.file()).unwrap(), b"[1,2,3]", "not replaced");
    assert_eq!(take_unread(&folder.0), [folder.file()]);
    assert!(take_unread(&folder.0).is_empty(), "told once");
}

#[test]
fn a_file_that_opens_again_is_saved_again() {
    let folder = Folder::new("again");
    fs::write(folder.file(), "[1]").unwrap();
    block(&folder.file());
    assert_eq!(folder.load(), None, "there is no copy");
    unblock(&folder.file());
    save(&folder.file(), b"[]", check).unwrap();
    assert_eq!(folder.load(), Some(vec![1]));
    save(&folder.file(), b"[2]", check).unwrap();
    assert_eq!(folder.load(), Some(vec![2]));
}

#[test]
fn a_cleared_file_is_saved_again() {
    let folder = Folder::new("cleared");
    fs::write(folder.file(), "[1]").unwrap();
    block(&folder.file());
    folder.load();
    fs::remove_file(folder.file()).unwrap();
    forget(&folder.file());
    save(&folder.file(), b"[3]", check).unwrap();
    assert_eq!(folder.load(), Some(vec![3]));
}

#[test]
fn only_a_failing_disk_or_wrong_content_is_damage() {
    // Input/output error, is a folder.
    for code in [5, 21] {
        assert!(!unreadable(&io::Error::from_raw_os_error(code)), "{code}");
    }
    assert!(!unreadable(&io::ErrorKind::InvalidData.into()));
    // Not permitted, no memory, no rights, too many open files (all, own).
    for code in [1, 12, 13, 23, 24] {
        assert!(unreadable(&io::Error::from_raw_os_error(code)), "{code}");
    }
    assert!(!unreadable(&io::ErrorKind::NotFound.into()));
}
