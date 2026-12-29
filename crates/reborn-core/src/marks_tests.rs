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

#[test]
fn stars_are_written_when_they_changed_and_come_back_from_a_copy() {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("marks-{now}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("song-marks.json");
    let a = song("sd", "/m/a.mp3", 200);
    let mut marks = rated(&[&a]);
    marks.save(&path).unwrap();
    assert!(!marks.unsaved());
    std::fs::write(&path, b"{\"seq\":1,\"so").unwrap();
    assert_eq!(Marks::load(&path).stars(&a), 1);
    std::fs::remove_file(&path).unwrap();
    marks.save(&path).unwrap();
    assert!(!path.exists(), "nothing changed, nothing is written");
    marks.rate(&a, 2);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, b"").unwrap();
    assert!(marks.save(&path).is_err() && marks.unsaved(), "tried again");
    std::fs::remove_file(&dir).unwrap();
}
