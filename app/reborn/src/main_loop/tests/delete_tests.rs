//! Deleting a song on a card that takes its time.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::MutexGuard;

/// The card answers once this is free.
static GATE: Mutex<()> = Mutex::new(());
static ALONE: Mutex<()> = Mutex::new(());
static ASKED: AtomicUsize = AtomicUsize::new(0);
static LOOP_WAITED: AtomicBool = AtomicBool::new(false);
fn slow(open: bool) -> Result<(), String> {
    if open && thread::current().name() != Some("delete") {
        LOOP_WAITED.store(true, Ordering::SeqCst);
    } else if open {
        ASKED.fetch_add(1, Ordering::SeqCst);
        drop(GATE.lock());
    }
    Ok(())
}
fn lock(of: &'static Mutex<()>) -> MutexGuard<'static, ()> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// Two songs on the card; the second is not playing.
fn player(name: &str) -> (Player, PathBuf) {
    let mut p = Player::new(name, &[2, 2], 0, RepeatMode::Off, false);
    let path = p.rt.model.library.tracks[1].path.clone();
    let root = path.parent().unwrap().to_path_buf();
    p.rt.model.sources = vec![reborn_core::Source {
        id: "sd".into(),
        kind: reborn_core::MediaSource::SdCard("sd".into()),
        root: root.clone(),
        online: true,
        mount: String::new(),
        mount_id: None,
    }];
    p.rt.card = crate::files::Card { root, window: slow };
    (p, path)
}
fn listed(p: &Player, path: &Path) -> (bool, bool) {
    let among = |tracks: &[Track]| tracks.iter().any(|t| t.path == path);
    (among(&p.rt.model.library.tracks), among(&p.rt.model.queue))
}
fn until(p: &mut Player, done: impl Fn(&Player) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(p) {
        assert!(Instant::now() < end, "{}", p.rt.ui.notice);
        p.rt.background_ticks();
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_song_is_deleted_beside_the_loop_and_leaves_the_list_when_it_is_gone() {
    let (_alone, gate) = (lock(&ALONE), lock(&GATE));
    let (mut p, path) = player("delete-slow");
    assert_eq!(listed(&p, &path), (true, true));
    for _asked_twice in 0..2 {
        p.rt.effect(Effect::DeleteFile(path.clone())).unwrap();
    }
    assert!(
        !LOOP_WAITED.load(Ordering::SeqCst),
        "the loop asked the card"
    );
    for _ in 0..5 {
        p.rt.background_ticks();
    }
    assert!(path.exists());
    assert_eq!(listed(&p, &path), (true, true), "not gone yet");
    assert!(p.rt.sleep_objection().is_some(), "no sleep in the middle");
    drop(gate);
    until(&mut p, |p| p.rt.ui.notice == "Deleted");
    assert!(!path.exists());
    assert_eq!(listed(&p, &path), (false, false));
}

#[test]
fn a_song_that_could_not_be_deleted_stays_and_it_is_said() {
    let (_alone, gate) = (lock(&ALONE), lock(&GATE));
    let (mut p, path) = player("delete-fails");
    let before = ASKED.load(Ordering::SeqCst);
    p.rt.effect(Effect::DeleteFile(path.clone())).unwrap();
    until(&mut p, |_| ASKED.load(Ordering::SeqCst) > before);
    // Something the card does not delete as a file.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    drop(gate);
    until(&mut p, |p| {
        p.rt.ui.notice == "The file could not be deleted"
    });
    assert_eq!(listed(&p, &path), (true, true));
}
