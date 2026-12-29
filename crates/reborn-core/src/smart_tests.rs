//! Own smart playlists: the songs the rules name, unknown times, and the file.
use super::*;
use serde_json::{json, Value};
use std::path::PathBuf;

const NOW: i64 = 1_800_000_000;

fn song(n: usize) -> Track {
    let genres = ["Rock", "Jazz; Rock", "", "Électro"];
    Track {
        id: n as i64,
        path: PathBuf::from(format!("/music/{n}.flac")),
        filename: format!("{n}.flac"),
        title: format!("Song {n}"),
        artist: ["Ana", "Ben", "Ánna"][n % 3].into(),
        genre: genres[n % 4].into(),
        composer: ["Bach, J. S.; Busoni", "", "Lennon/McCartney"][n % 3].into(),
        year: 1980 + (n % 40) as u16,
        duration_ms: 60_000 + 1000 * (n as u64 * 37 % 400),
        size: 1_000_000 * (1 + n as u64 % 9),
        codec: "flac".into(),
        added: (n / 50) as i64,
        online: true,
        ..Default::default()
    }
}
struct Shelf {
    tracks: Vec<Track>,
    stats: PlayStats,
    marks: Marks,
}
impl Shelf {
    fn new(n: usize) -> Self {
        let tracks: Vec<Track> = (0..n).map(song).collect();
        let (mut stats, mut marks) = (PlayStats::default(), Marks::default());
        for t in &tracks {
            let n = t.id as usize;
            marks.rate(t, (n * 7 % 6) as u8);
            for _ in 0..n * 5 % 4 {
                stats.record(t);
                stats.stamp(&t.path, false, NOW - (n as i64 * 13 % 90) * DAY);
            }
            if n.is_multiple_of(5) {
                stats.skip(t);
            }
        }
        Self {
            tracks,
            stats,
            marks,
        }
    }
    fn find(&self, list: &SmartList, now: Option<i64>) -> Found {
        Facts {
            tracks: &self.tracks,
            stats: &self.stats,
            marks: &self.marks,
            now,
        }
        .find(list)
    }
    fn songs(&self, rule: Value) -> Vec<usize> {
        self.find(&list(rule), Some(NOW)).songs
    }
}
fn list(rule: Value) -> SmartList {
    let list = json!({"id": "a", "name": "A", "rule": rule});
    SmartList::deserialize(list).unwrap()
}
fn text_rule(field: &str, op: &str, value: &str) -> Value {
    json!({"text": {"field": field, "op": op, "value": value}})
}
fn last_days(count: u32, not: bool) -> Value {
    json!({"inTheLast": {"field": "lastPlayed", "count": count, "unit": "days", "not": not}})
}

#[test]
fn rules_name_the_songs_a_plain_reading_names() {
    let shelf = Shelf::new(600);
    let want = |f: &dyn Fn(usize, &Track) -> bool| -> Vec<usize> {
        let all = shelf.tracks.iter().enumerate();
        all.filter(|(n, t)| f(*n, t)).map(|(n, _)| n).collect()
    };
    let rule = json!({"all": [text_rule("genre", "is", "rock"),
        {"number": {"field": "rating", "op": "greater", "value": 60}}]});
    assert_eq!(shelf.songs(rule), want(&|n, _| n % 4 < 2 && n * 7 % 6 > 3));
    let rule = json!({"any": [text_rule("artist", "startsWith", "á"),
        {"number": {"field": "year", "op": "less", "value": 1985}}]});
    assert_eq!(shelf.songs(rule), want(&|n, t| n % 3 == 2 || t.year < 1985));
    let rule = json!({"all": [{"number": {"field": "plays", "op": "is", "value": 0}},
        {"number": {"field": "skips", "op": "isNot", "value": 0}}]});
    assert_eq!(
        shelf.songs(rule),
        want(&|n, _| n * 5 % 4 == 0 && n % 5 == 0)
    );
    let days = |n: usize| (!n.is_multiple_of(4)).then_some(n * 13 % 90);
    assert_eq!(
        shelf.songs(last_days(30, false)),
        want(&|n, _| days(n).is_some_and(|d| d <= 30))
    );
    assert_eq!(
        shelf.songs(last_days(30, true)),
        want(&|n, _| days(n).is_none_or(|d| d > 30))
    );
    // Not of a genre: none of its genres, and a song without one is of none.
    assert_eq!(
        shelf.songs(text_rule("genre", "isNot", "Rock")),
        want(&|n, _| n % 4 > 1)
    );
    assert_eq!(
        shelf.songs(text_rule("genre", "contains", "ÉLEC")),
        want(&|n, _| n % 4 == 3)
    );
    assert_eq!(
        shelf.songs(text_rule("composer", "is", "busoni")),
        want(&|n, _| n % 3 == 0)
    );
    assert_eq!(
        shelf.songs(text_rule("composer", "isNot", "McCartney")),
        want(&|n, _| n % 3 < 2)
    );
}

#[test]
fn the_limit_keeps_the_first_in_its_order_and_no_more_than_fit() {
    let shelf = Shelf::new(300);
    let mut l = list(json!({"number": {"field": "rating", "op": "greater", "value": 0}}));
    l.limit = Some(Limit {
        amount: 10,
        unit: LimitUnit::Songs,
        pick: Pick::HighestRating,
    });
    let best = shelf.find(&l, None).songs;
    assert_eq!(best.len(), 10);
    assert!(best.iter().all(|n| n * 7 % 6 == 5));
    assert!(best.is_sorted(), "equal ones as in Songs: {best:?}");
    l.limit.as_mut().unwrap().unit = LimitUnit::Minutes;
    let songs = shelf.find(&l, None).songs;
    let ms = |s: &[usize]| s.iter().map(|&i| shelf.tracks[i].duration_ms).sum::<u64>();
    assert!(!songs.is_empty() && ms(&songs) <= 600_000);
    l.limit = None;
    l.order = Some(Pick::LeastPlayed);
    let songs = shelf.find(&l, None).songs;
    let plays: Vec<u32> = songs
        .iter()
        .map(|&i| shelf.stats.plays(&shelf.tracks[i]))
        .collect();
    assert!(plays.is_sorted() && plays[0] < *plays.last().unwrap());
}

/// A song played while the clock was not set is counted, not guessed, unless the plays around it
/// say enough.
#[test]
fn an_unknown_time_is_left_out_and_counted_unless_the_order_settles_it() {
    let mut shelf = Shelf::new(0);
    shelf.tracks = (0..6).map(song).collect();
    let mut play = |n: usize, at: Option<i64>| {
        shelf.stats.record(&shelf.tracks[n]);
        if let Some(at) = at {
            shelf.stats.stamp(&shelf.tracks[n].path, false, at);
        }
    };
    play(0, None); // Before an old one: old.
    play(1, Some(NOW - 60 * DAY));
    play(2, None); // Between an old and a new one: nobody knows.
    play(3, Some(NOW - 5 * DAY));
    play(4, None); // After a new one: new.
    let (new, old) = (list(last_days(30, false)), list(last_days(30, true)));
    let found = shelf.find(&new, Some(NOW));
    assert_eq!((found.songs, found.undated), (vec![3, 4], 1));
    let found = shelf.find(&old, Some(NOW));
    assert_eq!((found.songs, found.undated), (vec![0, 1, 5], 1));
    // Without a set clock only a song never played is certain.
    let found = shelf.find(&old, None);
    assert_eq!((found.songs, found.undated), (vec![5], 5));
    assert_eq!(shelf.find(&new, None).undated, 5);
    // Another rule may settle what the time cannot.
    let rule = json!({"any": [last_days(30, false), text_rule("title", "is", "song 2")]});
    assert_eq!(shelf.find(&list(rule), None).songs, [2]);
}

#[test]
fn a_time_from_a_clock_that_was_wrong_counts_as_unknown() {
    let mut shelf = Shelf::new(0);
    shelf.tracks = (0..2).map(song).collect();
    shelf.stats.record(&shelf.tracks[0]);
    shelf
        .stats
        .stamp(&shelf.tracks[0].path, false, NOW + 400 * DAY);
    let found = shelf.find(&list(last_days(30, false)), Some(NOW));
    assert_eq!((found.songs, found.undated), (vec![], 1));
}

#[test]
fn the_file_reads_ponticellos_names_and_keeps_what_it_cannot_use() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let nanos = now.unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("smart-{nanos}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("smart-lists.json");
    let good = json!({"id": "x", "name": "Good", "rule": {"all": [text_rule("title", "contains", "a")]},
        "limit": {"amount": 25, "unit": "songs", "pick": "mostPlayed"}});
    let checked = json!({"id": "y", "name": "Checked", "rule": {"flag": {"field": "checked", "value": true}}});
    let later = json!({"id": "y2-1", "name": "Later", "rule": {"moon": 3}});
    std::fs::write(&file, json!([good, checked, later]).to_string()).unwrap();
    let mut lists = SmartLists::load(&file);
    assert_eq!(lists.get("x").unwrap().name, "Good");
    let unread: Vec<_> = lists.entries()[1..]
        .iter()
        .map(|e| match e {
            Entry::Unread(name, why, _) => (name.as_str(), !why.is_empty()),
            Entry::List(l) => panic!("{l:?}"),
        })
        .collect();
    assert_eq!(unread, [("Checked", true), ("Later", true)]);
    assert_eq!(lists.free_id(), "y2-2");
    let mut own = lists.get("x").unwrap().clone();
    own.id = lists.free_id();
    own.limit = None;
    own.order = Some(Pick::AddedNewest);
    lists.put(own.clone());
    lists.save(&file).unwrap();
    let saved: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved[..3], [good, checked, later], "as they were");
    let again = SmartLists::load(&file);
    assert_eq!(again.get("y2-2"), Some(&own));
    let mut again = again;
    again.remove("x");
    assert!(again.get("x").is_none() && again.entries().len() == 3);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rule nobody can judge names no song, rather than all.
#[test]
fn lists_with_nothing_to_judge_are_named_as_such() {
    let mut l = list(text_rule("title", "is", "a"));
    assert_eq!(wrong(&l), None);
    l.limit = Some(Limit {
        amount: 0,
        unit: LimitUnit::Songs,
        pick: Pick::MostPlayed,
    });
    assert!(wrong(&l).is_some());
    assert!(wrong(&list(json!({"all": []}))).is_some());
    assert!(wrong(&list(json!({"any": [{"all": [last_days(0, true)]}]}))).is_some());
    let added = json!({"inTheLast": {"field": "added", "count": 3, "unit": "weeks", "not": false}});
    assert!(wrong(&list(added)).is_some());
    assert!(wrong(&list(json!({"inPlaylist": {"id": "p", "not": false}}))).is_some());
}
