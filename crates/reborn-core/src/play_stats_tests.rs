use super::*;
use crate::RADIO_SOURCE;

fn song(name: &str, mtime: i64) -> Track {
    Track {
        source_id: "internal".into(),
        path: format!("/music/{name}.flac").into(),
        filename: format!("{name}.flac"),
        title: name.into(),
        duration_ms: 200_000,
        mtime,
        online: true,
        ..Default::default()
    }
}

#[test]
fn most_played_by_count_and_recently_played_by_last_play() {
    let tracks = vec![song("a", 1), song("b", 2), song("c", 3)];
    let mut stats = PlayStats::default();
    stats.record(&tracks[0]);
    stats.record(&tracks[0]);
    stats.record(&tracks[2]);
    stats.record(&tracks[1]);
    assert_eq!(
        stats.most_played(&tracks),
        vec![0, 1, 2],
        "a twice, then the later one"
    );
    assert_eq!(stats.recently_played(&tracks), vec![1, 2, 0]);
    assert_eq!(stats.plays(&tracks[0]), 2);
}

#[test]
fn only_songs_count() {
    let mut station = song("radio", 1);
    station.source_id = RADIO_SOURCE.into();
    let mut book = song("book", 1);
    book.book = true;
    let mut short = song("jingle", 1);
    short.duration_ms = 10_000;
    let mut stats = PlayStats::default();
    for t in [&station, &book, &short] {
        stats.record(t);
    }
    assert_eq!(stats.generation(), 0);
    assert!(stats.recently_played(&[station, book, short]).is_empty());
}

#[test]
fn a_rescan_keeps_the_record_and_a_missing_song_is_left_out() {
    let mut stats = PlayStats::default();
    stats.record(&song("a", 1));
    stats.record(&song("b", 1));
    // A rebuilt library: new ids and order, b gone.
    let mut a = song("a", 1);
    a.id = 99;
    let rebuilt = vec![song("c", 1), a];
    assert_eq!(stats.recently_played(&rebuilt), vec![1]);
}

#[test]
fn the_record_is_bounded_and_survives_a_save() {
    let mut stats = PlayStats::default();
    for i in 0..KEEP + 10 {
        stats.record(&song(&i.to_string(), 1));
    }
    assert_eq!(stats.songs.len(), KEEP);
    assert_eq!(stats.plays(&song("0", 1)), 0, "the longest unplayed went");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("play-stats-{nanos}"));
    let path = dir.join("play-stats.json");
    stats.save(&path).unwrap();
    let loaded = PlayStats::load(&path);
    assert_eq!(loaded.plays(&song("20", 1)), 1);
    crate::copies::forget(&path);
    std::fs::write(&path, "{").unwrap();
    assert_eq!(PlayStats::load(&path).plays(&song("20", 1)), 0);
    assert!(
        !path.exists(),
        "the damaged file is kept under another name"
    );
    // A player whose clock is not set yet gives every one the same second.
    for damaged in ["[", "("] {
        std::fs::write(&path, damaged).unwrap();
        PlayStats::load(&path);
    }
    let files = std::fs::read_dir(&dir).unwrap().flatten();
    let kept = files.filter(|e| e.path().is_file()).count();
    assert_eq!(kept, 3, "all are kept");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn recently_added_is_newest_file_first() {
    let tracks = vec![song("old", 10), song("new", 30), song("mid", 20)];
    assert_eq!(recently_added(&tracks), vec![1, 2, 0]);
}

fn sized(path: &str, size: u64) -> Track {
    Track {
        path: path.into(),
        filename: path.rsplit('/').next().unwrap().into(),
        size,
        ..song("x", 1)
    }
}

#[test]
fn songs_copied_today_are_recently_added_whatever_their_file_date() {
    let mut library: Vec<Track> = (0..200).map(|i| song(&format!("{i}"), 1_000 + i)).collect();
    // Copied to a library that exists: a computer keeps the file's own old date.
    let mut new = song("new", 5);
    new.added = 1;
    library.push(new);
    library[0].mtime = i64::MAX; // a file dated in the future
    let list = recently_added(&library);
    assert_eq!(
        list[..3],
        [200, 0, 199],
        "then the first scan's by file date"
    );
    assert_eq!(list.len(), LIST_LEN);
}

#[test]
fn a_favourite_keeps_its_plays_after_a_big_library_was_played_once() {
    let mut stats = PlayStats::default();
    let favourite = song("favourite", 1);
    for _ in 0..3 {
        stats.record(&favourite);
    }
    let others: Vec<Track> = (0..KEEP + 20).map(|i| song(&format!("{i}"), 1)).collect();
    others.iter().for_each(|t| stats.record(t));
    assert_eq!(stats.plays(&favourite), 3);
    assert_eq!(stats.songs.len(), KEEP);
    let newest = others.len() - 1;
    assert_eq!(stats.recently_played(&others)[0], newest);
    assert_eq!(
        stats.plays(&others[0]),
        0,
        "the longest unplayed of the least played went"
    );
}

#[test]
fn a_song_new_to_a_full_record_is_recently_played_and_can_gather_plays() {
    let mut stats = PlayStats::default();
    for i in 0..KEEP {
        let t = song(&format!("{i}"), 1);
        stats.record(&t);
        stats.record(&t);
    }
    let new = song("new", 1);
    stats.record(&new);
    stats.record(&song("another", 1));
    stats.record(&new);
    assert_eq!(stats.plays(&new), 2);
}

#[test]
fn a_moved_song_keeps_its_plays_once_its_old_file_is_gone() {
    let old = sized("/sd/Album/one.mp3", 500);
    let new = sized("/sd/Sorted/Album/one.mp3", 500);
    let mut stats = PlayStats::default();
    stats.record(&old);
    // Both files exist: two songs.
    assert!(!stats.follow(&[old.clone(), new.clone()], std::slice::from_ref(&old)));
    assert_eq!((stats.plays(&old), stats.plays(&new)), (1, 0));
    // A library that never had the old file proves nothing gone.
    assert!(!stats.follow(std::slice::from_ref(&new), &[]));
    let generation = stats.generation();
    assert!(stats.follow(std::slice::from_ref(&new), std::slice::from_ref(&old)));
    assert_eq!((stats.plays(&old), stats.plays(&new)), (0, 1));
    assert!(
        stats.generation() > generation,
        "Most Played is built again"
    );
}

#[test]
fn plays_never_move_between_songs_that_only_look_alike() {
    let (a, b) = (sized("/sd/A/01.mp3", 500), sized("/sd/B/01.mp3", 500));
    let mut stats = PlayStats::default();
    stats.record(&a);
    stats.record(&b);
    // Both gone, one like them left: whose plays it has is unknown.
    let left = sized("/sd/C/01.mp3", 500);
    assert!(!stats.follow(std::slice::from_ref(&left), &[a.clone(), b.clone()]));
    // One gone, two like it: which one it became is unknown.
    let two = [b.clone(), left.clone(), sized("/sd/D/01.mp3", 500)];
    assert!(!stats.follow(&two, std::slice::from_ref(&left)));
    // The one left has plays of its own.
    assert!(!stats.follow(std::slice::from_ref(&b), &two));
    // Another size is another song.
    let mut stats = PlayStats::default();
    stats.record(&a);
    assert!(!stats.follow(&[sized("/sd/C/01.mp3", 501)], std::slice::from_ref(&a)));
    assert_eq!(stats.plays(&a), 1);
}

#[test]
fn a_play_record_saved_before_loads_and_learns_where_its_songs_are() {
    let saved = r#"{"seq":7,"songs":{"/sd/Album/one.mp3":{"plays":4,"last":7}}}"#;
    let mut stats: PlayStats = serde_json::from_str(saved).unwrap();
    let old = sized("/sd/Album/one.mp3", 500);
    assert_eq!(stats.plays(&old), 4);
    let new = sized("/sd/Sorted/one.mp3", 500);
    assert!(
        !stats.follow(std::slice::from_ref(&new), std::slice::from_ref(&old)),
        "no size known"
    );
    assert!(stats.follow(std::slice::from_ref(&old), std::slice::from_ref(&new)));
    assert!(stats.follow(std::slice::from_ref(&new), std::slice::from_ref(&old)));
    assert_eq!(stats.plays(&new), 4);
}

#[test]
fn a_skipped_song_is_not_a_played_one() {
    let tracks = vec![song("a", 1), song("b", 2)];
    let mut stats = PlayStats::default();
    stats.skip(&tracks[0]);
    assert!(stats.most_played(&tracks).is_empty() && stats.recently_played(&tracks).is_empty());
    assert_eq!(stats.never_played(&tracks), [1, 0]);
    stats.record(&tracks[0]);
    assert_eq!(stats.never_played(&tracks), [1]);
    assert_eq!(stats.recently_played(&tracks), [0]);
}

#[test]
fn the_time_of_a_play_is_unknown_until_it_is_told() {
    let a = song("a", 1);
    let mut stats = PlayStats::default();
    stats.record(&a);
    assert_eq!(stats.stat(&a).unwrap().at, 0);
    stats.stamp(&a.path, false, 1_800_000_000);
    stats.skip(&a);
    stats.stamp(&a.path, true, 1_800_000_100);
    let bytes = serde_json::to_vec(&stats).unwrap();
    let back = PlayStats::read(&bytes).unwrap().stat(&a).unwrap();
    assert_eq!((back.at, back.skipped_at), (1_800_000_000, 1_800_000_100));
    // The next play's time is not the last one's.
    stats.record(&a);
    assert_eq!(stats.stat(&a).unwrap().at, 0);
}

#[test]
fn a_record_from_before_the_skips_is_read() {
    let old = br#"{"seq":2,"songs":{"/music/a.flac":{"plays":2,"last":2}}}"#;
    assert_eq!(PlayStats::read(old).unwrap().plays(&song("a", 1)), 2);
}

#[test]
fn a_song_whose_record_made_room_is_still_a_played_one() {
    let tracks: Vec<Track> = (0..KEEP + 3).map(|n| song(&n.to_string(), 1)).collect();
    let mut stats = PlayStats::default();
    for track in &tracks {
        stats.record(track);
    }
    assert_eq!(stats.songs.len(), KEEP);
    let stats = PlayStats::read(&serde_json::to_vec(&stats).unwrap()).unwrap();
    assert!(stats.never_played(&tracks).is_empty());
}
