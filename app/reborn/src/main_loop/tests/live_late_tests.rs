//! The quiet wait ends when a slow look is due.
use super::*;
use std::sync::atomic::Ordering;

#[test]
fn the_quiet_wait_ends_when_a_look_is_due() {
    let mut p = quiet_player("late-quiet");
    p.rt.pause();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    p.rt.model.screen_off = true;
    p.rt.ui.playlists.loaded = true;
    while p.rt.ui.prewarm(&p.rt.model, &p.rt.model.library.tracks) {}
    p.rt.checkpoint();
    p.pass();
    p.rt.dirty.render = false;

    let folder = p.root.join("live");
    fs::create_dir_all(&folder).unwrap();
    p.main.live = live::Live::new(folder, p.root.join("udc"), Instant::now());
    p.main.live.assume_cable();
    let looked = Instant::now() - Duration::from_millis(4700);
    p.main.live.due(looked, true);
    // Safe without a screen or buttons: only `wait` runs while `headless` is off. It reads the
    // shutdown and USB files and writes nothing; what asks for sleep or power is in other phases.
    p.main.inputs = Some(input::InputManager::open());
    p.rt.headless = false;
    p.main.server.drain_wake();
    let started = Instant::now();
    p.main.wait(&mut p.rt);
    let took = started.elapsed();
    p.rt.headless = true;
    assert!(p.main.dark_quiet.load(Ordering::Relaxed), "the quiet wait");
    assert!(took < Duration::from_secs(1), "{took:?}");
}
