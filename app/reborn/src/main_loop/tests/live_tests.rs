//! The main loop's two waits, and when a pass looks at the shutdown and the cable.
use super::*;
use std::sync::atomic::Ordering;

/// Dark, paused and prewarmed, so that the next wait is a long one.
fn dark_player(name: &str) -> Player {
    let mut p = quiet_player(name);
    p.rt.pause();
    let generation = p.rt.model.generation;
    p.rt.listening.playback.stop_and_wait(generation).unwrap();
    p.rt.model.screen_off = true;
    p.rt.ui.playlists.loaded = true;
    while p.rt.ui.prewarm(&p.rt.model, &p.rt.model.library.tracks) {}
    p.rt.checkpoint();
    p.pass();
    p.rt.dirty.render = false;
    p
}

/// Gives the loop a folder of states that exists; without a cable unless one is assumed.
fn watch(p: &mut Player) -> PathBuf {
    let folder = p.root.join("live");
    fs::create_dir_all(&folder).unwrap();
    p.main.live = live::Live::new(folder.clone(), p.root.join("udc"), Instant::now());
    folder
}

fn publish(folder: &Path) {
    let temporary = folder.join(".new.tmp");
    fs::write(&temporary, b"{}").unwrap();
    fs::rename(temporary, folder.join("usb.json")).unwrap();
}

/// How long `wait` takes when a state is published 100 ms into it.
fn wait_with_a_state(p: &mut Player, folder: PathBuf) -> Duration {
    p.main.server.drain_wake();
    let started = Instant::now();
    let publishing = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        publish(&folder);
    });
    p.main.wait(&mut p.rt);
    let took = started.elapsed();
    publishing.join().unwrap();
    took
}

const SOON: Duration = Duration::from_millis(400);

#[test]
fn a_state_ends_the_dark_wait() {
    let mut p = dark_player("live-dark");
    let folder = watch(&mut p);
    let took = wait_with_a_state(&mut p, folder);
    assert!(took < SOON, "{took:?}");
}

#[test]
fn a_state_ends_the_quiet_wait() {
    let mut p = dark_player("live-quiet");
    let folder = watch(&mut p);
    p.main.live.assume_cable();
    // Safe without a screen or buttons: only `wait` runs while `headless` is off. It reads the
    // shutdown and USB files and writes nothing; what asks for sleep or power is in other phases.
    p.main.inputs = Some(input::InputManager::open());
    p.rt.headless = false;
    let took = wait_with_a_state(&mut p, folder);
    p.rt.headless = true;
    assert!(p.main.dark_quiet.load(Ordering::Relaxed), "the quiet wait");
    assert!(took < SOON, "{took:?}");
}

#[test]
fn the_quiet_wait_is_one_wait_while_watched() {
    let left = Duration::from_secs(4);
    assert_eq!(dark::slice(true, left), left);
    assert_eq!(dark::slice(false, left), dark::TICK);
    let short = Duration::from_millis(300);
    assert_eq!(dark::slice(false, short), short);
    assert_eq!(dark::slice(true, Duration::ZERO), Duration::ZERO);
}

#[test]
fn a_state_that_was_read_does_not_end_the_next_wait() {
    let mut p = dark_player("live-read");
    let folder = watch(&mut p);
    publish(&folder);
    p.pass();
    p.rt.dirty.render = false;
    p.main.server.drain_wake();
    let started = Instant::now();
    p.main.wait(&mut p.rt);
    let took = started.elapsed();
    assert!(took >= SOON, "{took:?}");
}

const SOURCE: &str = include_str!("../../main_loop.rs");

/// The text of the method `name` of the main loop.
fn body(name: &str) -> &'static str {
    let from = SOURCE.find(&format!("fn {name}(")).unwrap();
    let length = SOURCE[from..].find("\n    }\n").unwrap();
    &SOURCE[from..from + length]
}

#[test]
fn the_old_polls_are_gone() {
    for name in ["usb_poll", "power_poll"] {
        assert!(!SOURCE.contains(name), "{name}");
    }
}

#[test]
fn a_pass_looks_only_when_due() {
    assert!(body("usb_and_time_zone").contains("due.usb"));
    assert!(body("remote_and_shutdown").contains("due.shutdown"));
}

#[test]
fn the_routine_snapshot_leaves_out_the_list_of_decoders_and_a_full_one_has_it() {
    let mut p = quiet_player("routine-snapshot");
    reborn_media::runtime_components().unwrap();
    p.main.periodic = Instant::now() - Duration::from_secs(5);
    p.main.periodic(&mut p.rt);
    let runtime = |s: &Value| s.pointer("/status/decoder/runtime").cloned().unwrap();
    let kept = p.main.last_snapshot.lock().unwrap().clone();
    assert!(runtime(&kept).is_string(), "{}", runtime(&kept));
    assert!(kept.pointer("/status/decoder/ffmpeg").is_some());
    let playback = |s: &Value| s.pointer("/status/playback").cloned();
    assert_eq!(playback(&kept), playback(&p.rt.snapshot()));
    assert!(runtime(&p.rt.snapshot()).is_object());
    assert!(p
        .rt
        .status()
        .pointer("/decoder/runtime")
        .unwrap()
        .is_object());
}

#[test]
fn status_and_snapshot_count_strangers_and_name_the_listeners_devices() {
    let mut p = quiet_player("strangers-counted");
    let device = |name: &str, paired, connected| bluetooth::Device {
        name: format!("{name}_NAME"),
        address: format!("{name}_ADDRESS"),
        path: format!("/{name}_PATH"),
        paired,
        connected,
        audio: true,
        ..Default::default()
    };
    p.rt.bt_state.devices = vec![
        device("OWN", true, false),
        device("STRANGER", false, false),
        device("STRANGER", false, false),
        device("PAIRING", false, true),
    ];
    for answer in [p.rt.status(), p.rt.snapshot()["status"].clone()] {
        let bluetooth = &answer["bluetooth"];
        assert!(!bluetooth.to_string().contains("STRANGER"), "{bluetooth}");
        assert_eq!(bluetooth["strangers"], 2);
        assert_eq!(bluetooth["devices"].as_array().unwrap().len(), 2);
        assert_eq!(bluetooth["devices"][0]["address"], "OWN_ADDRESS");
    }
    assert_eq!(p.rt.bt_state.devices.len(), 4, "the page still lists them");
}
