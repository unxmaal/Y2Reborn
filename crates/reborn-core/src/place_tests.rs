use crate::{AppModel, QueueEntryId, Track, MAX_QUEUE};
use std::{cell::Cell, fs, os::unix::fs::MetadataExt, path::PathBuf};

thread_local! {
    /// Songs of the queue that were looked at to find one.
    pub(super) static LOOKED: Cell<usize> = const { Cell::new(0) };
}

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("reborn-place-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn session(&self) -> PathBuf {
        self.0.join("session.json")
    }
    /// The files with inode, time and size.
    fn files(&self) -> Vec<(PathBuf, u64, i64, u64)> {
        let mut all: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| {
                let m = e.metadata().unwrap();
                (
                    e.path(),
                    m.ino(),
                    m.mtime() * 1_000_000_000 + m.mtime_nsec(),
                    m.len(),
                )
            })
            .collect();
        all.sort();
        all
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn playing(songs: i64) -> AppModel {
    let queue: Vec<_> = (1..=songs)
        .map(|id| Track {
            id,
            size: 1,
            source_id: "sd".into(),
            title: format!("Song {id}"),
            path: format!("/media/sd/Ponticello/Music/An Artist/An Album/{id:05}.mp3").into(),
            ..Default::default()
        })
        .collect();
    let mut m = AppModel {
        queue_entry_ids: (1..=songs as u64).map(QueueEntryId).collect(),
        queue,
        ..Default::default()
    };
    m.settings.brightness = 50;
    m
}

/// The next song starts, as the runtime tells it.
fn next(m: &mut AppModel) {
    let before = m.queue[m.queue_position].clone();
    m.note_played(&before);
    m.queue_position += 1;
    m.position_ms = 0;
}

#[test]
fn a_playlist_of_10_538_songs_is_queued_whole_and_a_song_change_writes_a_kilobyte() {
    let folder = Folder::new("change");
    let mut m = playing(1);
    m.replace_queue(playing(10_538).queue, 5_100).unwrap();
    m.checkpoint(&folder.session()).unwrap();
    for _ in 0..70 {
        let before = folder.files();
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
        let written: u64 = folder
            .files()
            .iter()
            .filter(|f| !before.contains(f))
            .map(|f| f.3)
            .sum();
        assert!(
            (1..=1_024).contains(&written),
            "{written} bytes at {}",
            m.queue_position
        );
        m.position_ms = 15_000;
        m.checkpoint_position(&folder.session()).unwrap();
        let back = AppModel::restore(&folder.session()).unwrap();
        assert_eq!(
            (back.queue_position, back.position_ms),
            (m.queue_position, 15_000)
        );
        assert_eq!(back.current().unwrap().id, m.current().unwrap().id);
        assert_eq!(back.history, m.history);
        assert_eq!(back.queue.len(), 10_538);
    }
}

#[test]
fn whatever_else_changes_is_saved_with_the_whole_session() {
    let folder = Folder::new("whole");
    let mut m = playing(30);
    m.checkpoint(&folder.session()).unwrap();
    let changes: [fn(&mut AppModel); 5] = [
        |m| m.settings.brightness = 80,
        |m| m.queue_source = "Another list".into(),
        |m| {
            m.queue_last(playing(1).queue).unwrap();
        },
        |m| m.history.clear(),
        |m| assert!(m.shuffle_source(7)),
    ];
    for change in changes {
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
        change(&mut m);
        m.checkpoint(&folder.session()).unwrap();
        let back = AppModel::restore(&folder.session()).unwrap();
        assert_eq!(back.settings.brightness, m.settings.brightness);
        assert_eq!(back.queue_source, m.queue_source);
        assert_eq!(back.queue_entry_ids, m.queue_entry_ids);
        assert_eq!(back.queue_position, m.queue_position);
        assert_eq!(back.history, m.history);
    }
}

#[test]
fn an_older_reborn_loses_no_more_than_the_place() {
    let folder = Folder::new("older");
    let mut m = playing(4_000);
    m.queue_position = 7;
    m.checkpoint(&folder.session()).unwrap();
    for _ in 0..9 {
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
    }
    // It knows the session file alone.
    let old = AppModel::read(&fs::read(folder.session()).unwrap()).unwrap();
    assert_eq!(
        (old.queue.len(), old.queue_position, old.settings.brightness),
        (4_000, 7, 50)
    );
    // It saves its own; what was kept beside the older one is over.
    let mut old = old;
    old.queue_position = 3;
    old.checkpoint(&folder.session()).unwrap();
    assert_eq!(
        AppModel::restore(&folder.session()).unwrap().queue_position,
        3
    );
}

#[test]
fn a_place_cut_anywhere_leaves_a_whole_session() {
    let folder = Folder::new("cut");
    let mut m = playing(20);
    m.checkpoint(&folder.session()).unwrap();
    let before = folder.files();
    next(&mut m);
    m.checkpoint(&folder.session()).unwrap();
    let place = folder
        .files()
        .into_iter()
        .find(|f| !before.contains(f))
        .unwrap()
        .0;
    let whole = fs::read(&place).unwrap();
    for cut in 0..whole.len() {
        let mut bytes = whole[..cut].to_vec();
        for _ in 0..2 {
            fs::write(&place, &bytes).unwrap();
            let back = AppModel::restore(&folder.session()).unwrap();
            assert!(
                [(0, 0), (1, 1)].contains(&(back.queue_position, back.history.len())),
                "{cut}"
            );
            bytes.resize(whole.len(), 0);
        }
    }
}

#[test]
fn a_restored_session_goes_on_and_a_place_of_another_song_is_not_used() {
    let folder = Folder::new("restored");
    let mut m = playing(40);
    m.checkpoint(&folder.session()).unwrap();
    for _ in 0..3 {
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
    }
    let mut back = AppModel::restore(&folder.session()).unwrap();
    back.position_ms = 9_000;
    back.checkpoint_position(&folder.session()).unwrap();
    let mut back = AppModel::restore(&folder.session()).unwrap();
    assert_eq!(
        (back.queue_position, back.position_ms, back.history.len()),
        (3, 9_000, 3)
    );
    next(&mut back);
    back.checkpoint(&folder.session()).unwrap();
    let back = AppModel::restore(&folder.session()).unwrap();
    assert_eq!((back.queue_position, back.history.len()), (4, 4));
}

#[test]
fn the_longest_playlist_fits_the_queue_and_its_session() {
    assert_eq!(MAX_QUEUE, 20_000);
    let folder = Folder::new("longest");
    let mut m = playing(1);
    let mut queue = playing(20_000).queue;
    for t in &mut queue {
        // Every path as long as a real card has them.
        t.path = format!("/media/sd/{:0>240}", t.id).into();
    }
    m.replace_queue(queue, 19_999).unwrap();
    m.checkpoint(&folder.session()).unwrap();
    assert!(fs::metadata(folder.session()).unwrap().len() < crate::SESSION_MAX_BYTES as u64);
    let back = AppModel::restore(&folder.session()).unwrap();
    assert_eq!((back.queue.len(), back.queue_position), (20_000, 19_999));
}

#[test]
fn a_queue_too_large_for_the_file_is_saved_around_the_song() {
    let folder = Folder::new("large");
    let mut m = playing(1);
    let mut queue = playing(20_000).queue;
    for t in &mut queue {
        t.path = format!("/media/sd/{:0>900}", t.id).into();
    }
    m.replace_queue(queue, 12_000).unwrap();
    m.settings.brightness = 70;
    m.checkpoint(&folder.session()).unwrap();
    let id = m.current().unwrap().id;
    let back = AppModel::restore(&folder.session()).unwrap();
    assert_eq!(
        (back.current().unwrap().id, back.settings.brightness),
        (id, 70)
    );
    assert!(back.queue.len() >= 5_000, "{}", back.queue.len());
    next(&mut m);
    m.checkpoint(&folder.session()).unwrap();
    let back = AppModel::restore(&folder.session()).unwrap();
    assert_eq!(back.current().unwrap().id, id + 1);
}

#[test]
fn a_place_save_looks_nothing_up_however_many_songs_played() {
    let folder = Folder::new("work");
    let mut m = playing(1);
    m.replace_queue(playing(10_538).queue, 5_100).unwrap();
    m.checkpoint(&folder.session()).unwrap();
    for song in 1..=60 {
        LOOKED.set(0);
        next(&mut m);
        assert!(LOOKED.get() <= 3, "song {song}: {}", LOOKED.get());
        LOOKED.set(0);
        m.checkpoint(&folder.session()).unwrap();
        m.checkpoint_position(&folder.session()).unwrap();
        assert_eq!(LOOKED.get(), 0, "song {song}");
    }
}

#[test]
fn a_hundred_songs_are_noted_then_the_session_is_saved_once() {
    let folder = Folder::new("bound");
    let mut m = playing(20_000);
    m.queue_position = 19_000;
    m.checkpoint(&folder.session()).unwrap();
    let mut whole = vec![];
    for song in 1..=250 {
        let before = fs::metadata(folder.session()).unwrap().ino();
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
        if fs::metadata(folder.session()).unwrap().ino() != before {
            whole.push(song);
        }
        let back = AppModel::restore(&folder.session()).unwrap();
        assert_eq!(
            (back.queue_position, &back.history),
            (m.queue_position, &m.history)
        );
    }
    assert_eq!(whole, [101, 202]);
}

/// The order changed and came back between two saves: the note made in between is not used.
#[test]
fn a_song_noted_in_another_order_is_saved_with_the_session() {
    let folder = Folder::new("order");
    let mut m = playing(30);
    m.checkpoint(&folder.session()).unwrap();
    let (ids, queue) = (m.queue_entry_ids.clone(), m.queue.clone());
    m.queue.reverse();
    m.queue_entry_ids.reverse();
    next(&mut m);
    (m.queue_entry_ids, m.queue) = (ids, queue);
    m.checkpoint(&folder.session()).unwrap();
    let back = AppModel::restore(&folder.session()).unwrap();
    assert_eq!(back.history, m.history);
}

/// Switched off while a song plays: it stands paused in the session, which an older Reborn reads.
#[test]
fn switched_off_while_playing_an_older_reborn_finds_the_current_song() {
    use crate::PlaybackState::{Paused, Playing};
    let folder = Folder::new("off");
    let older = || AppModel::read(&fs::read(folder.session()).unwrap()).unwrap();
    let mut m = playing(40);
    m.playback = Playing;
    m.checkpoint(&folder.session()).unwrap();
    for _ in 0..3 {
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
    }
    assert_eq!(
        older().queue_position,
        0,
        "a power cut: the last whole save"
    );
    m.playback = Paused;
    m.checkpoint(&folder.session()).unwrap();
    assert_eq!(older().queue_position, 3, "a clean stop");
}

/// y2r-zr01: a song that is still being loaded is no other session than one that plays.
#[test]
fn a_song_change_saved_while_it_loads_writes_only_the_place() {
    use crate::PlaybackState::{Buffering, Playing};
    let folder = Folder::new("loads");
    let inode = || fs::metadata(folder.session()).unwrap().ino();
    let mut m = playing(40);
    m.playback = Playing;
    m.checkpoint(&folder.session()).unwrap();
    let written = inode();
    for state in [Buffering, Playing, Buffering, Playing] {
        next(&mut m);
        m.playback = state;
        m.checkpoint(&folder.session()).unwrap();
        assert_eq!(inode(), written, "{state:?}");
        assert_eq!(m.playback, state);
    }
}

/// Wi-Fi's mark is saved once, and does not have each song write the whole session again.
#[test]
fn the_mark_of_wifi_outlives_a_restart_and_costs_one_whole_save() {
    let folder = Folder::new("wifi-mark");
    let mut m = playing(3_000);
    m.checkpoint(&folder.session()).unwrap();
    let plain = fs::read_to_string(folder.session()).unwrap();
    assert!(!plain.contains("wifi_off_by_itself"));
    m.wifi_off_by_itself = true;
    m.checkpoint(&folder.session()).unwrap();
    let whole = fs::metadata(folder.session()).unwrap().ino();
    for _ in 0..5 {
        next(&mut m);
        m.checkpoint(&folder.session()).unwrap();
        assert_eq!(fs::metadata(folder.session()).unwrap().ino(), whole);
        let back = AppModel::restore(&folder.session()).unwrap();
        assert!(back.wifi_off_by_itself);
        assert_eq!(back.queue_position, m.queue_position);
    }
    m.wifi_off_by_itself = false;
    m.checkpoint(&folder.session()).unwrap();
    assert!(
        !AppModel::restore(&folder.session())
            .unwrap()
            .wifi_off_by_itself
    );
}
