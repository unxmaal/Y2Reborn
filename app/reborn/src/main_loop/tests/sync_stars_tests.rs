//! The star ratings that go with a sync, both ways.
use super::*;
use reborn_core::{marks::Marks, Settings};

/// Knows stars, brings `answer` and ends with `end`.
fn program(answer: &str, end: &str) -> String {
    format!(
        r#"here="${{0%/*}}"; echo "$*" >>"$here/calls"
if [ "$*" = --features ]; then echo '{{"features":["listens","stars"]}}'; exit; fi
while [ $# -gt 0 ]; do case $1 in --stars) cp "$2" "$here/told";; --stars-out) out=$2;; esac; shift; done
if [ -n "$out" ]; then cat >"$out" <<'END'
{answer}
END
fi
while [ -e "$here/hold" ]; do sleep 0.01; done
echo '{end}'"#
    )
}
fn came(path: &str, rating: u8, was: &str) -> String {
    format!(r#"{{"path":"{path}","rating":{rating},"mac":{rating},"was":{was}}}"#)
}
const DONE: &str = r#"{"result":"done","stars_failed":false}"#;

/// Songs of the synced folder and one beside it.
fn songs(p: &mut Player, set: &Set, names: &[&str]) {
    let first = p.rt.model.library.tracks[0].clone();
    let tracks = names.iter().map(|name| Track {
        path: set.folder.join("card").join(name),
        title: (*name).into(),
        online: true,
        ..first.clone()
    });
    p.rt.model.library.tracks = tracks.collect();
}
fn wanted(name: &str, script: &str) -> (Player, Set) {
    let mut p = quiet_player(&format!("sync-stars-{name}"));
    let set = set(&format!("stars-{name}"), &mut p, script);
    songs(
        &mut p,
        &set,
        &[
            "Ponticello/Music/a.mp3",
            "Ponticello/Music/b.mp3",
            "Other/a.mp3",
        ],
    );
    p.rt.effect(Effect::SetSyncStars(true)).unwrap();
    (p, set)
}
fn rate(p: &mut Player, song: usize, stars: u8) {
    let track = p.rt.model.library.tracks[song].clone();
    p.rt.model.marks.rate(&track, stars);
}
fn rating(p: &Player, song: usize) -> Option<(u8, Option<u8>)> {
    p.rt.model.marks.rating(&p.rt.model.library.tracks[song])
}
fn done(p: &mut Player) -> bool {
    ask(p, SyncRequest::Start);
    follow(p, ended);
    let SyncView::Done(done) = p.rt.ui.sync.clone() else {
        panic!("{:?}", p.rt.ui.sync)
    };
    a_moment(p);
    done.stars_failed
}
fn a_moment(p: &mut Player) {
    for _ in 0..50 {
        p.rt.sync_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn read(set: &Set, name: &str) -> String {
    fs::read_to_string(set.folder.join(name)).unwrap_or_default()
}

#[test]
fn off_nothing_is_asked_told_or_taken() {
    let (mut p, set) = wanted("off", &program(&came("Music/a.mp3", 100, "null"), DONE));
    assert!(!Settings::default().sync_stars);
    p.rt.effect(Effect::SetSyncStars(false)).unwrap();
    rate(&mut p, 1, 3);
    assert!(!done(&mut p));
    assert_eq!(read(&set, "calls").lines().count(), 2);
    assert!(!read(&set, "calls").contains(" --stars"));
    assert_eq!(rating(&p, 0), None);
}

#[test]
fn switched_off_again_the_next_sync_is_without_them() {
    let (mut p, set) = wanted("off-again", &program("", DONE));
    assert!(!done(&mut p));
    p.rt.effect(Effect::SetSyncStars(false)).unwrap();
    assert!(!done(&mut p));
    let calls = read(&set, "calls");
    let calls: Vec<_> = calls.lines().collect();
    assert!(calls.len() == 4 && calls[1].contains(" --stars "));
    assert!(!calls[3].contains(" --stars "));
}

#[test]
fn the_player_tells_what_the_listener_said_and_takes_what_comes() {
    let answer = [
        came("Music/a.mp3", 30, "80"),
        came("Music/b.mp3", 100, "null"),
        came("Music/none.mp3", 100, "null"),
        came("../Other/a.mp3", 100, "null"),
    ];
    let (mut p, set) = wanted("both", &program(&answer.join("\n"), DONE));
    rate(&mut p, 0, 4);
    rate(&mut p, 2, 5);
    assert!(!done(&mut p));
    let told = read(&set, "told");
    assert_eq!(
        told,
        "{\"path\":\"Music/a.mp3\",\"rating\":80,\"mac\":null}\n"
    );
    let calls = read(&set, "calls");
    let calls: Vec<_> = calls.lines().collect();
    assert!(calls[0] == "--features" && calls.len() == 2, "{calls:?}");
    assert!(calls[1].contains(" --stars ") && calls[1].contains(" --stars-out "));
    assert_eq!(rating(&p, 0), Some((30, Some(30))));
    assert_eq!(rating(&p, 1), Some((100, Some(100))));
    assert_eq!(rating(&p, 2), Some((100, None)), "not a synced song");
    p.rt.checkpoint();
    let saved = Marks::load(&p.root.join(crate::marks::FILE));
    let song = &p.rt.model.library.tracks[0];
    assert_eq!(saved.rating(song), Some((30, Some(30))));
    // The next one tells both.
    assert!(!done(&mut p));
    assert!(read(&set, "told").contains(r#""rating":30,"mac":30}"#));
}

#[test]
fn an_older_program_syncs_the_music_without_them() {
    let old = r#"echo "$*" >>"${0%/*}/calls"; case "$*" in *" --stars"*|--features) exit 2;; esac; echo '{"result":"done"}'"#;
    let (mut p, set) = wanted("old", old);
    rate(&mut p, 0, 4);
    assert!(done(&mut p), "told on the page");
    assert_eq!(read(&set, "calls").lines().count(), 2);
}

#[test]
fn trouble_with_them_does_not_fail_the_sync() {
    let failed = r#"{"result":"done","stars_failed":true}"#;
    let (mut p, set) = wanted("trouble", &program("nonsense", failed));
    assert!(done(&mut p));
    // The list cannot be written: neither of the two is passed.
    fs::remove_file(set.folder.join("data/stars")).unwrap();
    fs::create_dir(set.folder.join("data/stars")).unwrap();
    assert!(done(&mut p));
    assert!(!read(&set, "calls")
        .lines()
        .last()
        .unwrap()
        .contains(" --stars"));
}

#[test]
fn a_song_that_just_came_gets_its_stars_after_the_scan() {
    let (mut p, set) = wanted(
        "new",
        &program(
            &came("Music/new.mp3", 80, "null"),
            r#"{"result":"done","added":1,"stars_failed":false}"#,
        ),
    );
    assert!(!done(&mut p));
    assert!(p.rt.model.library.scanning);
    songs(&mut p, &set, &["Ponticello/Music/new.mp3"]);
    p.rt.sync_tick();
    assert_eq!(rating(&p, 0), None, "the scan still runs");
    // The scan is through, its songs are still being read.
    p.rt.model.library.scanning = false;
    let (_songs, reading) = std::sync::mpsc::channel();
    p.rt.query = Some(reading);
    p.rt.sync_tick();
    assert_eq!(rating(&p, 0), None, "not in the library yet");
    p.rt.query = None;
    p.rt.sync_tick();
    assert_eq!(rating(&p, 0), Some((80, Some(80))));
}

/// Its star part failed or it says nothing of one: what lies there may be from another time.
#[test]
fn only_an_ending_that_says_the_stars_went_well_counts() {
    for (name, end) in [
        ("failed-part", r#"{"result":"done","stars_failed":true}"#),
        ("silent", r#"{"result":"done"}"#),
        ("odd", r#"{"result":"done","stars_failed":null}"#),
    ] {
        let (mut p, _set) = wanted(name, &program(&came("Music/a.mp3", 100, "null"), end));
        assert!(done(&mut p), "{name}: told on the page");
        assert_eq!(rating(&p, 0), None, "{name}");
    }
}

/// The owner set a song back to what it was before the old answer.
#[test]
fn an_old_answer_is_never_taken_in() {
    let old = came("Music/a.mp3", 100, "80") + "\n";
    let knows = r#"[ "$*" = --features ] && echo '{"features":["stars"]}' || echo "#;
    for (name, end) in [
        ("old-failed", r#"{"result":"failed","why":"unreachable"}"#),
        ("old-done", DONE),
        ("old-off", DONE),
    ] {
        let (mut p, set) = wanted(name, &format!("{knows}'{end}'"));
        rate(&mut p, 0, 4);
        fs::write(set.folder.join("data/stars-out"), &old).unwrap();
        // A start alone, and scans, do nothing with it.
        a_moment(&mut p);
        assert_eq!(rating(&p, 0), Some((80, None)), "{name}");
        if name == "old-off" {
            p.rt.effect(Effect::SetSyncStars(false)).unwrap();
        }
        ask(&mut p, SyncRequest::Start);
        follow(&mut p, ended);
        a_moment(&mut p);
        assert_eq!(rating(&p, 0), Some((80, None)), "{name}");
    }
}

#[test]
fn an_answer_that_still_waits_ends_with_the_next_sync() {
    let two = r#"here="${0%/*}"; if [ -e "$here/second" ]; then echo '{"result":"failed","why":"unreachable"}'; exit; fi; "#;
    let end = r#"{"result":"done","added":1,"stars_failed":false}"#;
    let script = two.to_owned() + &program(&came("Music/a.mp3", 100, "null"), end);
    let (mut p, set) = wanted("waits", &script);
    assert!(!done(&mut p));
    fs::write(set.folder.join("second"), "").unwrap();
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    p.rt.model.library.scanning = false;
    a_moment(&mut p);
    assert_eq!(rating(&p, 0), None);
}

/// The first sync of a large library brings most of them at once.
#[test]
fn fifteen_hundred_come_in_one_write() {
    let names: Vec<_> = (0..1500)
        .map(|n| format!("Music/Some Artist/An Album/{n:04} song.mp3"))
        .collect();
    let answer: Vec<_> = names.iter().map(|name| came(name, 80, "null")).collect();
    let (mut p, set) = wanted("many", &program(&answer.join("\n"), DONE));
    let paths: Vec<_> = names
        .iter()
        .map(|name| format!("Ponticello/{name}"))
        .collect();
    songs(
        &mut p,
        &set,
        &paths.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    p.rt.model.library.scanning = true;
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    a_moment(&mut p);
    p.rt.model.library.scanning = false;
    let begun = Instant::now();
    p.rt.sync_tick();
    println!("taken in {:?}", begun.elapsed());
    assert!((0..1500).all(|n| rating(&p, n) == Some((80, Some(80)))));
    let (whole, lines) = (
        p.root.join(crate::marks::FILE),
        p.root.join("state/song-marks.later"),
    );
    assert!(whole.exists() != lines.exists(), "one file");
    let size = [whole, lines]
        .iter()
        .filter_map(|f| fs::metadata(f).ok())
        .map(|m| m.len())
        .sum::<u64>();
    println!("{size} bytes");
    assert!(size < 1 << 20);
}

#[test]
fn the_answer_goes_once_the_stars_are_on_the_disk() {
    let (mut p, set) = wanted("durable", &program(&came("Music/a.mp3", 100, "null"), DONE));
    let answer = set.folder.join("data/stars-out");
    let marks = p.root.join(crate::marks::FILE);
    // They cannot be saved: a folder is in the way.
    let _ = fs::remove_file(&marks);
    fs::create_dir_all(marks.join("full")).unwrap();
    assert!(!done(&mut p));
    assert_eq!(rating(&p, 0), Some((100, Some(100))));
    assert!(answer.exists(), "not saved yet");
    assert_eq!(p.rt.ui.notice, "Couldn't save your ratings.");
    fs::remove_dir_all(&marks).unwrap();
    p.rt.model.marks = Marks::default();
    assert!(!done(&mut p));
    // Without a checkpoint.
    let song = &p.rt.model.library.tracks[0];
    assert_eq!(Marks::load(&marks).rating(song), Some((100, Some(100))));
    assert!(!answer.exists());
}

/// The program of `program`, with `more` in place of the written answer.
fn brings(more: &str) -> String {
    program("", DONE).replace("while [ -e", &format!("{more}\nwhile [ -e"))
}

#[test]
fn an_answer_that_was_cut_is_kept_and_told() {
    let line = came("Music/a.mp3", 80, "null");
    let cut = &line[..line.len() - 5];
    for (name, more, taken) in [
        (
            "half",
            format!(r#"printf '%s\n%s' '{line}' '{cut}' >"$out""#),
            true,
        ),
        (
            "lines",
            format!(r#"yes '{line}' | head -n 100001 >"$out""#),
            true,
        ),
        (
            "bytes",
            r#"head -c 16777217 /dev/zero >"$out""#.into(),
            false,
        ),
    ] {
        let more = format!(r#"if [ -n "$out" ]; then {more}; fi"#);
        let (mut p, set) = wanted(&format!("cut-{name}"), &brings(&more));
        assert!(!done(&mut p), "{name}: the program saw no trouble");
        let end = Instant::now() + Duration::from_secs(20);
        while taken && rating(&p, 0).is_none() && Instant::now() < end {
            a_moment(&mut p);
        }
        assert_eq!(rating(&p, 0).is_some(), taken, "{name}");
        assert!(set.folder.join("data/stars-out").exists(), "{name}: kept");
        assert!(
            matches!(&p.rt.ui.sync, SyncView::Done(done) if done.stars_cut),
            "{name}: told"
        );
    }
}

#[test]
fn stars_given_while_it_runs_stay() {
    let (mut p, set) = wanted("meanwhile", &program(&came("Music/a.mp3", 100, "80"), DONE));
    rate(&mut p, 0, 4);
    fs::write(set.folder.join("hold"), "").unwrap();
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, |_| set.folder.join("told").exists());
    rate(&mut p, 0, 1);
    fs::remove_file(set.folder.join("hold")).unwrap();
    follow(&mut p, ended);
    a_moment(&mut p);
    assert_eq!(rating(&p, 0), Some((20, None)));
}

#[test]
fn a_failed_sync_brings_none() {
    let end = r#"{"result":"failed","why":"unreachable"}"#;
    let (mut p, _set) = wanted("failed", &program(&came("Music/a.mp3", 100, "null"), end));
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    a_moment(&mut p);
    assert_eq!((why(&p.rt.ui.sync), rating(&p, 0)), ("unreachable", None));
}

#[test]
fn a_card_that_writes_names_otherwise_is_still_understood() {
    let (mut p, _set) = wanted("case", &program(&came("MUSIC/A.mp3", 100, "null"), DONE));
    assert!(!done(&mut p));
    assert_eq!(rating(&p, 0), Some((100, Some(100))));
}

#[test]
fn a_card_that_is_out_or_another_one_says_nothing() {
    let (mut p, set) = wanted("offline", &program(&came("Music/a.mp3", 100, "20"), DONE));
    rate(&mut p, 0, 1);
    p.rt.model.library.tracks[0].online = false;
    assert!(!done(&mut p));
    assert_eq!(
        (read(&set, "told").as_str(), rating(&p, 0)),
        ("", Some((20, None)))
    );
}

#[test]
fn a_cancel_while_the_program_is_asked_ends_it() {
    let slow = r#"[ "$*" = --features ] && sleep 4; echo "$*" >>"${0%/*}/calls"; echo '{"result":"done"}'"#;
    let (mut p, set) = wanted("cancel", slow);
    ask(&mut p, SyncRequest::Start);
    p.rt.sync_tick();
    let cancelled = Instant::now();
    ask(&mut p, SyncRequest::Cancel);
    follow(&mut p, ended);
    assert_eq!(why(&p.rt.ui.sync), "cancelled");
    assert!(cancelled.elapsed() < Duration::from_secs(2));
    assert!(!read(&set, "calls").contains("--lines"));
}
