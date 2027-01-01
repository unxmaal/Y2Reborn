use super::*;
use crate::history::{Clock, Outside};
use reborn_core::{
    listening::{MarkKind, Play},
    recommend::{outside::Kind, Suggestion},
};

const NOW: i64 = 1_800_000_000;
const ABOUT: Shared = Shared {
    zone: 3600,
    recording: true,
};

fn folder(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("reborn-share-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn track(path: &str, title: &str) -> Track {
    Track {
        path: path.into(),
        title: title.into(),
        artist: "Ann;Ben".into(),
        album: "Album".into(),
        album_artist: "Ann".into(),
        genre: "Jazz".into(),
        year: 1999,
        duration_ms: 200_900,
        online: true,
        ..Track::default()
    }
}
fn hear(h: &mut History, track: &Track, at: i64, ended: Ended) {
    let play = Play {
        at,
        zone_min: 60,
        heard_ms: 61_900,
        ended,
        origin_name: "My secret list".into(),
        ..Play::default()
    };
    let clock = Clock {
        unix: (at > 0).then_some(at),
        mono_ms: 0,
    };
    h.add(&Song::of(track), &play, 0, clock).unwrap();
}
fn shared(h: &History, tracks: &[Track], dir: &Path) -> String {
    let to = dir.join("listening");
    h.share(tracks, ABOUT, &to).unwrap();
    assert!(!beside(&to).exists());
    fs::read_to_string(to).unwrap()
}

#[test]
fn every_song_and_play_is_there_and_gone_or_moved_files_keep_their_plays() {
    let dir = folder("whole");
    let mut h = History::open(&dir.join("listening.db")).unwrap();
    let one = track("/media/sd/Ann/One.flac", "One");
    let gone = track("/media/sd/Gone.mp3", "Gone");
    let old = track("/media/internal/music/Old name.mp3", "Moved");
    hear(&mut h, &one, NOW, Ended::Finished);
    hear(&mut h, &gone, NOW + 300, Ended::Next);
    hear(&mut h, &old, NOW - 300, Ended::Chosen);
    // No clock yet, and none later either.
    h.unstamped.clear();
    hear(&mut h, &one, 0, Ended::Previous);
    h.unstamped.clear();
    let library = [
        track("/media/sd/Ann/One.flac", "One (new tags)"),
        track("/media/internal/music/New name.mp3", "Moved"),
        track("/media/sd/Never\tplayed.mp3", "A\tB\nC"),
        Track {
            book: true,
            ..track("/media/sd/Audiobooks/Book.m4b", "Book")
        },
    ];
    let lines = "y2-listening\t1\t3600\t1\n\
        song\tAnn;Ben\tOne (new tags)\tAlbum\tAnn\tJazz\tsd/Ann/One.flac\t1999\t200\n\
        song\tAnn;Ben\tMoved\tAlbum\tAnn\tJazz\tinternal/New name.mp3\t1999\t200\n\
        song\tAnn;Ben\tA B C\tAlbum\tAnn\tJazz\t\t1999\t200\n\
        song\tAnn;Ben\tGone\tAlbum\tAnn\tJazz\t\t1999\t200\n\
        play\t0\t0\t3600\t61\t0\n\
        play\t1\t1799999700\t3600\t61\t2\n\
        play\t0\t1800000000\t3600\t61\t1\n\
        play\t3\t1800000300\t3600\t61\t2\n\
        end\n";
    assert_eq!(shared(&h, &library, &dir), lines);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn what_an_app_must_not_see_is_not_in_it() {
    let dir = folder("private");
    let mut h = History::open(&dir.join("listening.db")).unwrap();
    hear(&mut h, &track("/media/sd/a.mp3", "Heard"), NOW, Ended::Next);
    // Only marked, only counted before, and only known from Last.fm: gone songs without a play.
    let only = |title: &str| Song::of(&track("/media/sd/gone.mp3", title));
    h.mark(&only("Loved one"), MarkKind::Loved, "Secret playlist", NOW)
        .unwrap();
    let counted = Song {
        path: "/media/sd/counted.mp3".into(),
        before: 7,
        ..only("Counted one")
    };
    h.seed(&[counted]).unwrap();
    let elsewhere = Song {
        path: String::new(),
        ..only("Imported one")
    };
    h.import(vec![(elsewhere, NOW - 86_400)], 0).unwrap();
    let wish = Suggestion {
        kind: Kind::Artist,
        artist: "Wished one".into(),
        name: String::new(),
        why: String::new(),
        url: String::new(),
    };
    h.say(&wish, Some(Outside::Wished), NOW).unwrap();
    let said = shared(&h, &[], &dir);
    assert_eq!(said.lines().count(), 4, "{said}");
    assert!(said.contains("Heard"));
    for private in ["ecret", "one", "gone"] {
        assert!(!said.contains(private), "{private}: {said}");
    }
    // Cleared: nothing was played.
    h.clear().unwrap();
    assert_eq!(shared(&h, &[], &dir), "y2-listening\t1\t3600\t1\nend\n");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn the_copy_is_the_owners_alone_and_one_that_fails_leaves_no_old_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("whole-or-none");
    let h = History::open(&dir.join("listening.db")).unwrap();
    shared(&h, &[], &dir);
    let to = dir.join("listening");
    let mode = fs::metadata(&to).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // Something is in the way of the new one.
    fs::create_dir(beside(&to)).unwrap();
    assert!(h.share(&[], ABOUT, &to).is_err());
    assert!(!to.exists());
    let _ = fs::remove_dir_all(dir);
}

/// How long a large history takes; `cargo test --release -- --ignored --nocapture share_time`.
#[test]
#[ignore = "a measurement"]
fn share_time() {
    let dir = folder("time");
    let h = History::open(&dir.join("listening.db")).unwrap();
    let tracks: Vec<Track> = (0..20_000)
        .map(|n| track(&format!("/media/sd/{n}.mp3"), &format!("Song {n}")))
        .collect();
    h.c.execute_batch(
        "BEGIN; WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<19999)
         INSERT INTO songs(id,path,work,artist,title,album,album_artist,genre,year,duration_ms)
         SELECT i+1,'/media/sd/'||i||'.mp3',i,'Ann;Ben','Song '||i,'Album','Ann','Jazz',1999,200900 FROM n;
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<299999)
         INSERT INTO plays(song,at,zone_min,start_ms,end_ms,heard_ms,duration_ms,began,ended,origin,
          origin_name,session,flags,idle_s)
         SELECT (i*7919)%20000+1,1500000000+i*900,60,0,200900,200900,200900,1,1,1,'Album',i/12,0,40 FROM n;
         COMMIT;",
    )
    .unwrap();
    let begun = std::time::Instant::now();
    let said = shared(&h, &tracks, &dir);
    println!(
        "300,000 plays, 20,000 songs: {:?}, {} bytes",
        begun.elapsed(),
        said.len()
    );
    assert_eq!(said.lines().count(), 320_002);
    let _ = fs::remove_dir_all(dir);
}
