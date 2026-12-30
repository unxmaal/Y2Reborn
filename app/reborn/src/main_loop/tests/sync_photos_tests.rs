//! The photo albums that come with a sync.
use super::*;
use reborn_core::{MediaSource, Source};

/// Knows photos, does `what` with its folder ($to) and ends with `end`.
fn program(what: &str, end: &str) -> String {
    format!(
        r#"here="${{0%/*}}"; echo "$*" >>"$here/calls"
if [ "$*" = --features ]; then echo '{{"features":["listens","stars","photos"]}}'; exit; fi
while [ $# -gt 0 ]; do [ "$1" = --photos ] && to=$2; shift; done
{what}
echo '{end}'"#
    )
}
fn player(name: &str, script: &str) -> (Player, Set) {
    let mut p = quiet_player(&format!("sync-photos-{name}"));
    let set = set(&format!("photos-{name}"), &mut p, script);
    p.rt.model.sources = vec![Source {
        id: "card".into(),
        root: set.folder.join("card"),
        kind: MediaSource::SdCard("card".into()),
        online: true,
        mount: String::new(),
        mount_id: None,
    }];
    (p, set)
}
/// The photo pages' own passes, until they looked once more.
fn looks(p: &mut Player) -> bool {
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end && !p.rt.ui.photos.any {
        p.rt.photos_tick();
        std::thread::sleep(Duration::from_millis(5));
    }
    p.rt.ui.photos.any
}
fn calls(set: &Set) -> Vec<String> {
    let calls = std::fs::read_to_string(set.folder.join("calls")).unwrap();
    calls.lines().map(str::to_owned).collect()
}
const ONE: &str = r#"mkdir -p "$to/Y2"; echo x >"$to/Y2/2008-06-14 153012 A ~1a2b3c4d.jpg""#;

#[test]
fn albums_come_with_the_music_and_are_seen_without_a_scan() {
    let end = r#"{"result":"done","photos_added":1,"photos_failed":false}"#;
    let (mut p, set) = player("come", &program(ONE, end));
    assert!(!looks(&mut p));
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    let SyncView::Done(done) = p.rt.ui.sync.clone() else {
        panic!("{:?}", p.rt.ui.sync);
    };
    assert_eq!((done.photos, done.photos_failed), ((1, 0), false));
    assert!(!done.scanning, "no song came");
    let folder = set.folder.join("card/Photos/Mac");
    let called = calls(&set);
    assert_eq!(called.len(), 2, "one run: {called:?}");
    assert!(called[1].ends_with(&format!(" --photos {}", folder.display())));
    assert!(looks(&mut p), "Photos shows them");
}

/// Cancelled between two photos: those that came are there.
#[test]
fn a_sync_that_ends_among_the_photos_shows_those_that_came() {
    let end = r#"{"result":"failed","why":"cancelled"}"#;
    let (mut p, _set) = player("half", &program(ONE, end));
    assert!(!looks(&mut p));
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert!(looks(&mut p));
}

#[test]
fn photos_that_fail_leave_the_sync_done() {
    let end = r#"{"result":"done","added":1,"photos_failed":true}"#;
    let (mut p, _set) = player("fail", &program("", end));
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    let SyncView::Done(done) = p.rt.ui.sync.clone() else {
        panic!("{:?}", p.rt.ui.sync);
    };
    assert!(done.photos_failed && done.added == 1);
}

/// The page while the computer makes the photos, and while they come.
#[test]
fn the_page_follows_the_photos() {
    let steps = r#"echo '{"event":"finishing"}'
while [ ! -e "$here/go" ]; do sleep 0.01; done
echo '{"event":"photos","done":3,"of":52}'
while [ ! -e "$here/end" ]; do sleep 0.01; done"#;
    let (mut p, set) = player("steps", &program(steps, r#"{"result":"done"}"#));
    ask(&mut p, SyncRequest::Start);
    let looking = SyncView::Working(SyncStep::Finishing { photos: true });
    follow(&mut p, |view| *view == looking);
    std::fs::write(set.folder.join("go"), "").unwrap();
    let copying = SyncView::Working(SyncStep::Photos { done: 3, of: 52 });
    follow(&mut p, |view| *view == copying);
    std::fs::write(set.folder.join("end"), "").unwrap();
    follow(&mut p, ended);
}

#[test]
fn a_program_that_knows_stars_only_is_not_asked_for_photos() {
    let script = program("", r#"{"result":"done"}"#).replace(r#","photos""#, "");
    let (mut p, set) = player("stars-only", &script);
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert!(!calls(&set)[1].contains("--photos"));
}

/// What lies there from before stays, name and content.
#[test]
fn pictures_already_there_are_left_to_the_program() {
    let end = r#"{"result":"done","photos_failed":false}"#;
    let (mut p, set) = player("there", &program("", end));
    let photos = set.folder.join("card/Photos");
    std::fs::create_dir_all(photos.join("Mac/Y2")).unwrap();
    let all = ["Mac/Y2/a ~1a2b3c4d.jpg", "Mac/Y2/mine.jpg", "own.jpg"];
    for name in all {
        std::fs::write(photos.join(name), name).unwrap();
    }
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert!(matches!(p.rt.ui.sync, SyncView::Done(_)));
    for name in all {
        assert_eq!(std::fs::read_to_string(photos.join(name)).unwrap(), name);
    }
}

#[test]
fn an_older_program_is_not_asked_for_photos_and_gets_no_folder() {
    let old = r#"echo "$*" >>"${0%/*}/calls"; case "$*" in *" --photos"*|--features) exit 2;; esac; echo '{"result":"done"}'"#;
    let (mut p, set) = player("old", old);
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert!(matches!(p.rt.ui.sync, SyncView::Done(_)));
    assert_eq!(calls(&set).len(), 2);
    assert!(!set.folder.join("card/Photos").exists());
}

/// A file where the folder should be: the music is synced without them.
#[test]
fn without_a_folder_the_music_still_comes() {
    let end = r#"{"result":"done","added":1}"#;
    let (mut p, set) = player("file", &program("", end));
    std::fs::write(set.folder.join("card/Photos"), "a file").unwrap();
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert!(matches!(p.rt.ui.sync, SyncView::Done(_)));
    assert!(!calls(&set)[1].contains("--photos"));
}
