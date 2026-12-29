use super::*;

/// A song on `card`: its title is the file's name, its length follows from its size.
fn song(card: &str, path: &str, size: u64) -> Track {
    let filename = name(path).unwrap().to_owned();
    Track {
        source_id: card.into(),
        path: path.into(),
        title: stem(&filename).to_owned(),
        filename,
        size,
        duration_ms: size * 1_000,
        online: true,
        ..Default::default()
    }
}
fn at(track: &Track, path: &str) -> Track {
    let filename = name(path).unwrap().into();
    let path = path.into();
    Track {
        path,
        filename,
        ..track.clone()
    }
}
fn rated(tracks: &[&Track]) -> Marks {
    let mut marks = Marks::default();
    for (track, stars) in tracks.iter().zip(1..) {
        marks.rate(track, stars);
    }
    marks
}

#[test]
fn stars_are_given_taken_away_and_never_more_than_five() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    assert_eq!((marks.stars(&a), marks.unsaved()), (0, false));
    marks.rate(&a, 9);
    assert_eq!((marks.stars(&a), marks.unsaved()), (5, true));
    let generation = marks.generation();
    marks.rate(&a, 5);
    assert_eq!(marks.generation(), generation, "nothing changed");
    marks.rate(&a, 0);
    assert_eq!(marks.stars(&a), 0);
    assert_ne!(marks.generation(), generation);
    assert_eq!(stars_text(3), "★★★☆☆");
}

#[test]
fn a_moved_song_and_one_encoded_anew_keep_their_stars() {
    let (a, b) = (
        song("sd", "/m/a.flac", 200),
        song("sd", "/m/New/b.mp3", 300),
    );
    let mut marks = rated(&[&a, &b]);
    let moved = at(&b, "/m/Sorted/b.mp3");
    let mut encoded = at(&a, "/m/a.m4a");
    (encoded.size, encoded.duration_ms) = (50, 200_040);
    marks.follow(&[encoded.clone(), moved.clone()], &[a, b]);
    assert_eq!((marks.stars(&encoded), marks.stars(&moved)), (1, 2));
}

#[test]
fn a_move_seen_in_two_steps_with_a_restart_between_keeps_the_stars() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = rated(&[&a]);
    marks.follow(&[], std::slice::from_ref(&a));
    let mut marks = Marks::read(&serde_json::to_vec(&marks).unwrap()).unwrap();
    let moved = at(&a, "/m/Sorted/a.mp3");
    marks.follow(std::slice::from_ref(&moved), &[]);
    assert_eq!(marks.stars(&moved), 1);
    // Rated again and moved once more: the later stars count.
    marks.rate(&moved, 4);
    let third = at(&a, "/m/Third/a.mp3");
    marks.follow(std::slice::from_ref(&third), &[moved]);
    assert_eq!(marks.stars(&third), 4);
}

#[test]
fn a_card_that_is_out_loses_nothing_and_gives_nothing_away() {
    let a = song("card", "/sd/a.mp3", 200);
    let copy = at(&song("internal", "/i/a.mp3", 200), "/i/a.mp3");
    let mut marks = rated(&[&a]);
    let out = Track {
        online: false,
        size: 0,
        title: String::new(),
        duration_ms: 0,
        ..a.clone()
    };
    let all = [a.clone(), copy.clone()];
    marks.follow(&[out.clone(), copy.clone()], &all);
    assert_eq!((marks.stars(&a), marks.stars(&copy)), (1, 0));
    // A library made anew without the card: it never had the song.
    marks.follow(std::slice::from_ref(&copy), &[]);
    assert_eq!((marks.stars(&a), marks.stars(&copy)), (1, 0));
    marks.follow(&all, &[out, copy.clone()]);
    assert_eq!((marks.stars(&a), marks.stars(&copy)), (1, 0));
}

#[test]
fn two_cards_with_the_same_names_keep_their_own_stars() {
    let a = song("card a", "/sd/01.mp3", 200);
    let mut b = song("card b", "/sd/01.mp3", 300);
    b.title = "Another".into();
    let mut marks = rated(&[&a]);
    let (a, b) = ([a], [b]);
    marks.follow(&b, &a);
    assert_eq!(marks.stars(&b[0]), 0, "another song at the same path");
    marks.rate(&b[0], 5);
    for _ in 0..3 {
        marks.follow(&a, &b);
        assert_eq!(marks.stars(&a[0]), 1);
        marks.follow(&b, &a);
        assert_eq!(marks.stars(&b[0]), 5);
    }
    assert_eq!(marks.aside.len(), 1, "swapping cards adds nothing");
}

#[test]
fn another_song_at_the_path_is_unrated_new_tags_are_the_same_song() {
    let a = song("sd", "/m/01.mp3", 200);
    let was = [a.clone()];
    let mut tagged = a.clone();
    (tagged.title, tagged.size, tagged.duration_ms) = ("New title".into(), 201, 200_030);
    let mut marks = rated(&[&a]);
    marks.follow(std::slice::from_ref(&tagged), &was);
    assert_eq!(marks.stars(&tagged), 1);

    // Another album copied over the same names, the old one kept elsewhere.
    let mut other = song("sd", "/m/01.mp3", 340);
    other.title = "Other".into();
    let kept = at(&tagged, "/m/Old/01.mp3");
    marks.follow(&[other.clone(), kept.clone()], &[tagged]);
    assert_eq!((marks.stars(&other), marks.stars(&kept)), (0, 1));
}

#[test]
fn a_song_whose_tags_are_not_read_yet_keeps_its_stars() {
    let a = song("sd", "/m/01.mp3", 200);
    let mut marks = rated(&[&a]);
    let mut bare = a.clone();
    (bare.size, bare.title, bare.duration_ms) = (210, "01.mp3".into(), 0);
    marks.follow(std::slice::from_ref(&bare), std::slice::from_ref(&a));
    marks.follow(std::slice::from_ref(&a), &[bare]);
    assert_eq!(marks.stars(&a), 1);
}

/// A folder of the test's own; it goes with the test.
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("marks-{now}-{n}"));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn file(&self) -> PathBuf {
        self.0.join("song-marks.json")
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0).or_else(|_| fs::remove_file(&self.0));
    }
}

#[test]
fn stars_are_written_when_they_changed_and_come_back_from_a_copy() {
    let folder = Folder::new();
    let path = folder.file();
    let (a, b) = (song("sd", "/m/a.mp3", 200), song("sd", "/m/b.mp3", 300));
    let mut marks = rated(&[&a]);
    marks.save(&path).unwrap();
    assert!(!marks.unsaved());
    marks.rate(&b, 4);
    marks.save(&path).unwrap();
    fs::write(&path, b"{\"seq\":1,\"so").unwrap();
    let back = Marks::load(&path);
    assert_eq!(
        (back.stars(&a), back.stars(&b)),
        (1, 4),
        "the copy, and later"
    );
    fs::remove_file(&path).unwrap();
    marks.save(&path).unwrap();
    assert!(!path.exists(), "nothing changed, nothing is written");
    marks.rate(&a, 2);
    fs::remove_dir_all(&folder.0).unwrap();
    fs::write(&folder.0, b"").unwrap();
    assert!(marks.save(&path).is_err() && marks.unsaved(), "tried again");
}

#[test]
fn one_rating_among_many_writes_one_line() {
    let folder = Folder::new();
    let path = folder.file();
    let songs: Vec<Track> = (1..=20_000)
        .map(|n| song("sd", &format!("/music/An Artist/An Album/{n}.flac"), n))
        .collect();
    let mut marks = Marks::default();
    for (song, n) in songs.iter().zip(0..) {
        marks.rate_at(song, 1 + (n % 5) as u8, THEN.map(|t| t + n));
    }
    marks.save(&path).unwrap();
    let whole = fs::read(&path).unwrap();
    eprintln!("20000 marks: {} bytes", whole.len());
    assert!(whole.len() < SESSION_MAX_BYTES / 2, "{}", whole.len());
    for stars in [3, 2] {
        marks.rate(&songs[7], stars);
        marks.save(&path).unwrap();
    }
    assert_eq!(fs::read(&path).unwrap(), whole);
    let lines = fs::read_to_string(later(&path)).unwrap();
    assert!(lines.len() < 500, "{lines}");
    let back = Marks::load(&path);
    assert_eq!((back.stars(&songs[7]), back.stars(&songs[8])), (2, 4));
    assert!(!back.unsaved());
}

#[test]
fn a_line_cut_short_costs_only_itself_and_old_lines_change_nothing() {
    let folder = Folder::new();
    let path = folder.file();
    let (a, b) = (song("sd", "/m/a.mp3", 200), song("sd", "/m/b.mp3", 300));
    let mut marks = rated(&[&a]);
    marks.save(&path).unwrap();
    marks.rate(&a, 5);
    marks.save(&path).unwrap();
    let mut text = fs::read_to_string(later(&path)).unwrap();
    text += "\n{\"path\":\"/m/b.mp3\",\"ma";
    fs::write(later(&path), &text).unwrap();
    let mut marks = Marks::load(&path);
    assert_eq!((marks.stars(&a), marks.stars(&b)), (5, 0));
    marks.rate(&b, 3);
    marks.save(&path).unwrap();
    let mut marks = Marks::load(&path);
    assert_eq!((marks.stars(&a), marks.stars(&b)), (5, 3));
    // Everything is written after a move, and the power goes before the lines are deleted.
    let there = at(&a, "/n/a.mp3");
    marks.follow(&[there.clone(), b.clone()], &[a.clone(), b.clone()]);
    let lines = fs::read(later(&path)).unwrap();
    marks.save(&path).unwrap();
    assert!(!later(&path).exists());
    fs::write(later(&path), lines).unwrap();
    let back = Marks::load(&path);
    assert_eq!((back.stars(&there), back.stars(&a)), (5, 0));
}

#[test]
fn many_lines_are_joined_at_a_start() {
    let folder = Folder::new();
    let path = folder.file();
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = rated(&[&a]);
    marks.save(&path).unwrap();
    for n in 0..JOIN_AT_START {
        marks.rate(&a, 2 + (n % 2) as u8);
        marks.save(&path).unwrap();
    }
    let mut marks = Marks::load(&path);
    assert!(marks.unsaved());
    marks.save(&path).unwrap();
    assert!(!later(&path).exists());
    assert_eq!(Marks::load(&path).stars(&a), marks.stars(&a));
}

#[test]
fn stars_given_while_the_file_cannot_be_read_count_once_it_can() {
    let folder = Folder::new();
    let path = folder.file();
    let (a, b) = (song("sd", "/m/a.mp3", 200), song("sd", "/m/b.mp3", 300));
    rated(&[&a, &b]).save(&path).unwrap();
    // A link to itself: it does not open, which says nothing of what the file holds.
    let away = folder.0.join("away");
    fs::rename(&path, &away).unwrap();
    std::os::unix::fs::symlink(&path, &path).unwrap();
    let mut marks = Marks::load(&path);
    marks.rate(&a, 5);
    marks.save(&path).unwrap();
    fs::rename(&away, &path).unwrap();
    let back = Marks::load(&path);
    assert_eq!((back.stars(&a), back.stars(&b)), (5, 2));
}

fn tagged(path: &str, rating: Option<u8>) -> Track {
    Track {
        tag_rating: rating,
        ..song("sd", path, 200)
    }
}

/// The stars in a file's tags count until the listener has said something.
#[test]
fn stars_from_the_tags_stand_until_the_listener_gives_or_takes_some() {
    let mut song = tagged("/m/a.mp3", Some(80));
    let mut marks = Marks::default();
    assert_eq!(marks.stars(&song), 4, "also when nothing was ever rated");
    assert!(!marks.unsaved(), "nothing of it is kept");
    marks.rate(&song, 2);
    assert_eq!(marks.stars(&song), 2);
    song.tag_rating = Some(100);
    assert_eq!(marks.stars(&song), 2, "new tags change nothing");
    marks.rate(&song, 0);
    assert_eq!(marks.stars(&song), 0, "taken away stays away");
    song.tag_rating = Some(60);
    assert_eq!(marks.stars(&song), 0);

    // The same number as the tag's is the listener's own all the same.
    let mut other = tagged("/m/b.mp3", Some(60));
    marks.rate(&other, 3);
    other.tag_rating = Some(20);
    assert_eq!(marks.stars(&other), 3);
    let third = tagged("/m/d.mp3", Some(100));
    marks.rate(&third, 0);
    assert_eq!(marks.stars(&third), 0, "the tag's stars go at once");
    // Without stars anywhere, none again is nothing new.
    let generation = marks.generation();
    marks.rate(&tagged("/m/c.mp3", None), 0);
    assert_eq!(marks.generation(), generation);
}

#[test]
fn tag_ratings_are_rounded_to_whole_stars_and_never_to_none() {
    let marks = Marks::default();
    let stars = |rating| marks.stars(&tagged("/m/a.mp3", rating));
    let all = [1, 10, 20, 29, 30, 50, 69, 70, 89, 90, 100, 255].map(|r| stars(Some(r)));
    assert_eq!(all, [1, 1, 1, 1, 2, 3, 3, 4, 4, 5, 5, 5]);
    assert_eq!((stars(None), stars(Some(0))), (0, 0));
}

#[test]
fn my_top_rated_has_songs_rated_in_their_tags() {
    let tracks: Vec<Track> = [Some(80), None, Some(100), Some(60), Some(100)]
        .into_iter()
        .enumerate()
        .map(|(n, rating)| Track {
            online: true,
            ..tagged(&format!("/m/{n}.mp3"), rating)
        })
        .collect();
    let mut marks = Marks::default();
    assert_eq!(marks.top_rated(&tracks), [2, 4, 0]);
    marks.rate(&tracks[4], 1);
    marks.rate(&tracks[1], 5);
    assert_eq!(marks.top_rated(&tracks), [1, 2, 0]);
}

/// A scan read the tags anew: a song in the queue shows the stars its row in the library does.
#[test]
fn a_song_in_the_queue_follows_the_library_s_tags() {
    let mut m = crate::AppModel::default();
    let song = |id, rating| Track {
        id,
        ..tagged(&format!("/m/{id}.mp3"), rating)
    };
    m.queue = vec![song(1, None), song(2, Some(40)), song(3, Some(80))];
    m.library.tracks = vec![song(3, None), song(2, Some(40)), song(1, Some(100))];
    m.rehydrate_queue();
    let ratings: Vec<_> = m.queue.iter().map(|t| t.tag_rating).collect();
    assert_eq!(ratings, [Some(100), Some(40), None]);
}

const THEN: Option<i64> = Some(1_798_567_080);
fn time(marks: &Marks, track: &Track) -> Option<i64> {
    marks.songs[&*key(track)].at
}
/// What Reborn read and wrote before a mark had a time.
#[derive(Serialize, Deserialize)]
struct OldMark {
    stars: u8,
    seq: u64,
    source: u32,
    size: u64,
    title: u32,
    duration_ms: u64,
}
#[derive(Serialize, Deserialize)]
struct OldMarks {
    seq: u64,
    songs: HashMap<String, OldMark>,
}

#[test]
fn a_mark_has_the_time_of_its_last_change_if_the_clock_was_set() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    marks.rate_at(&a, 3, THEN);
    assert_eq!(time(&marks, &a), THEN);
    marks.rate_at(&a, 3, Some(5));
    assert_eq!(time(&marks, &a), THEN, "the same stars again");
    marks.rate_at(&a, 0, Some(1_798_567_081));
    assert_eq!(time(&marks, &a), Some(1_798_567_081), "taken away");
    // The time of an earlier change is not that of this one.
    marks.rate_at(&a, 4, None);
    assert_eq!(time(&marks, &a), None);
    let text = serde_json::to_string(&marks).unwrap();
    assert!(!text.contains("\"at\""), "{text}");
}

#[test]
fn a_mark_with_a_time_is_unchanged_by_a_scan_and_keeps_it_under_new_tags() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    marks.rate_at(&a, 3, THEN);
    let folder = Folder::new();
    marks.save(&folder.file()).unwrap();
    let before = marks.generation();
    marks.follow(std::slice::from_ref(&a), std::slice::from_ref(&a));
    assert!(!marks.unsaved() && marks.generation() == before);
    let mut tagged = a.clone();
    (tagged.title, tagged.size) = ("Another title".into(), 207);
    marks.follow(std::slice::from_ref(&tagged), std::slice::from_ref(&a));
    assert!(marks.unsaved());
    assert_eq!(time(&marks, &tagged), THEN);
}

#[test]
fn the_time_survives_files_moves_and_a_new_encoding() {
    let folder = Folder::new();
    let path = folder.file();
    let (a, b) = (song("sd", "/m/a.flac", 200), song("sd", "/m/b.mp3", 300));
    let mut marks = Marks::default();
    marks.rate_at(&a, 3, THEN);
    marks.save(&path).unwrap();
    marks.rate_at(&b, 4, Some(7));
    marks.save(&path).unwrap();
    assert!(later(&path).exists());
    let mut marks = Marks::load(&path);
    assert_eq!((time(&marks, &a), time(&marks, &b)), (THEN, Some(7)));
    // Gone in one scan and back in the next, with a restart between.
    marks.follow(&[], &[a.clone(), b.clone()]);
    assert!(marks.songs.is_empty());
    marks.save(&path).unwrap();
    let mut marks = Marks::load(&path);
    let moved = at(&b, "/n/b.mp3");
    let mut anew = at(&a, "/m/a.mp3");
    anew.size = 90;
    marks.follow(&[moved.clone(), anew.clone()], &[]);
    assert_eq!((marks.stars(&anew), marks.stars(&moved)), (3, 4));
    assert_eq!((time(&marks, &anew), time(&marks, &moved)), (THEN, Some(7)));
}

#[test]
fn an_older_reborn_reads_marks_with_times_and_its_own_load_here() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    marks.rate_at(&a, 3, THEN);
    let old: OldMarks = serde_json::from_slice(&serde_json::to_vec(&marks).unwrap()).unwrap();
    assert_eq!(old.songs["/m/a.mp3"].stars, 3);
    let back = Marks::read(&serde_json::to_vec(&old).unwrap()).unwrap();
    assert_eq!((back.stars(&a), time(&back, &a)), (3, None));
}

#[test]
fn only_what_the_listener_said_is_told_to_the_computer() {
    let (a, b) = (song("sd", "/m/a.mp3", 200), tagged("/m/b.mp3", Some(80)));
    let mut marks = Marks::default();
    assert_eq!((marks.rating(&a), marks.rating(&b)), (None, None));
    marks.rate(&a, 4);
    marks.rate(&b, 0);
    assert_eq!(marks.rating(&a), Some((80, None)));
    assert_eq!(marks.rating(&b), Some((0, None)), "taken away is said");
}

#[test]
fn a_rating_from_the_computer_is_kept_as_it_is_until_the_listener_changes_it() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    assert!(marks.take(&a, None, 30, 30));
    assert!(marks.unsaved());
    assert_eq!(
        (marks.stars(&a), marks.rating(&a)),
        (2, Some((30, Some(30))))
    );
    marks.rate(&a, 2);
    assert_eq!(marks.rating(&a), Some((30, Some(30))), "the same stars");
    marks.rate(&a, 3);
    assert_eq!(marks.rating(&a), Some((60, Some(30))));
    marks.rate(&a, 2);
    assert_eq!(marks.rating(&a), Some((40, Some(30))), "now their own");
}

#[test]
fn a_rating_given_since_is_not_overwritten() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = rated(&[&a]);
    for was in [None, Some(0), Some(19), Some(40)] {
        assert!(!marks.take(&a, was, 100, 100), "{was:?}");
    }
    assert_eq!(marks.rating(&a), Some((20, None)));
    assert!(marks.take(&a, Some(20), 100, 100));
    let generation = marks.generation();
    assert!(!marks.take(&a, Some(20), 100, 100), "the same file again");
    assert!(!marks.take(&a, Some(100), 100, 100), "nothing new");
    assert_eq!(marks.generation(), generation);
    assert!(marks.take(&a, Some(100), 0, 0));
    assert_eq!((marks.stars(&a), marks.rating(&a)), (0, Some((0, Some(0)))));
}

#[test]
fn a_rating_out_of_range_is_not_taken() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    assert!(!marks.take(&a, None, 101, 100) && !marks.take(&a, None, 100, 101));
    assert_eq!((marks.rating(&a), marks.unsaved()), (None, false));
}

#[test]
fn every_rating_shows_as_the_stars_its_tag_would() {
    for rating in 0..=100 {
        let a = tagged("/m/a.mp3", Some(rating));
        let mut marks = Marks::default();
        let tag = marks.stars(&a);
        assert!(marks.take(&a, None, rating, rating));
        assert_eq!(
            (marks.stars(&a), marks.rating(&a)),
            (tag, Some((rating, Some(rating))))
        );
    }
}

#[test]
fn the_time_goes_with_a_rating_that_came_and_stays_with_one_only_agreed_on() {
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    marks.rate_at(&a, 4, Some(1_700));
    assert!(marks.take(&a, Some(80), 80, 80));
    assert_eq!(
        (marks.rating(&a), time(&marks, &a)),
        (Some((80, Some(80))), Some(1_700))
    );
    assert!(marks.take(&a, Some(80), 60, 60));
    assert_eq!(time(&marks, &a), None);
}

#[test]
fn what_came_is_there_after_a_start_and_follows_its_song() {
    let folder = Folder::new();
    let file = folder.file();
    let (a, b) = (song("sd", "/m/a.mp3", 200), song("sd", "/m/b.mp3", 300));
    let mut marks = rated(&[&b]);
    marks.save(&file).unwrap();
    assert!(marks.take(&a, None, 30, 30));
    marks.save(&file).unwrap();
    let mut marks = Marks::load(&file);
    assert_eq!(
        marks.rating(&a),
        Some((30, Some(30))),
        "from the lines beside"
    );
    let moved = at(&a, "/m/new/a.mp3");
    marks.follow(&[moved.clone(), b.clone()], &[a.clone(), b.clone()]);
    marks.save(&file).unwrap();
    let mut marks = Marks::load(&file);
    assert_eq!(
        (marks.rating(&moved), marks.rating(&a)),
        (Some((30, Some(30))), None)
    );
    let mut other = at(&moved, "/m/new/a.opus");
    other.size = 77;
    marks.follow(&[other.clone(), b.clone()], &[moved, b]);
    assert_eq!(marks.rating(&other), Some((30, Some(30))), "encoded anew");
}

/// As #156 and before read it: unknown fields are passed over.
#[test]
fn an_older_reborn_reads_whole_stars() {
    #[derive(Deserialize)]
    struct Older {
        stars: u8,
    }
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    marks.take(&a, None, 90, 90);
    let text = serde_json::to_string(&marks.songs["/m/a.mp3"]).unwrap();
    assert_eq!(serde_json::from_str::<Older>(&text).unwrap().stars, 5);
    let mut marks = rated(&[&a]);
    marks.rate(&a, 2);
    let text = serde_json::to_string(&marks.songs["/m/a.mp3"]).unwrap();
    assert!(!text.contains("mac") && !text.contains("exact"), "{text}");
}

/// A rating of the listener that the computer has now: only `mac` is new.
#[test]
fn an_agreement_is_no_change_of_the_rating() {
    let folder = Folder::new();
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = Marks::default();
    assert!(marks.take(&a, None, 60, 60));
    marks.rate_at(&a, 5, Some(1_700));
    marks.save(&folder.file()).unwrap();
    let generation = marks.generation();
    assert!(marks.take(&a, Some(100), 100, 100));
    assert_eq!((marks.generation(), marks.unsaved()), (generation, true));
    marks.save(&folder.file()).unwrap();
    let marks = Marks::load(&folder.file());
    assert_eq!(
        (marks.rating(&a), time(&marks, &a)),
        (Some((100, Some(100))), Some(1_700))
    );
}

#[test]
fn a_power_cut_leaves_rating_and_agreement_together() {
    let folder = Folder::new();
    let (a, file) = (song("sd", "/m/a.mp3", 200), folder.file());
    let mut marks = Marks::default();
    assert!(marks.take(&a, None, 30, 30));
    marks.save(&file).unwrap();
    assert!(marks.take(&a, Some(30), 90, 90));
    marks.save(&file).unwrap();
    let whole = fs::read(later(&file)).unwrap();
    let mut seen = BTreeSet::new();
    for end in 0..=whole.len() {
        fs::write(later(&file), &whole[..end]).unwrap();
        seen.insert(Marks::load(&file).rating(&a));
    }
    let both = [30, 90].map(|r| Some((r, Some(r))));
    assert_eq!(seen, BTreeSet::from(both));
}
