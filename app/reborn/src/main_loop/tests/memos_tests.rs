//! Voice Memos in the whole player, with a made-up microphone.
use super::clocks_tests::{listen, passes, sounds};
use super::*;
use crate::memos::{moving, recording, MEMOS};
use reborn_core::platform::{ChargingState, LowBattery, SdCard};
use reborn_core::{MediaSource, MemoRequest as Ask, NormalizedInput as N, PhysicalControl as C};
use reborn_core::{Screen, Source};
use reborn_platform::memos::{list, Source as Mic, FOLDER};
use reborn_platform::party::For;
use reborn_platform::power::AwakeReason;
use reborn_ui::voice_memos::State as View;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static OPENED: AtomicUsize = AtomicUsize::new(0);
fn opens(open: bool) -> Result<(), String> {
    OPENED.fetch_add(usize::from(open), Ordering::SeqCst);
    Ok(())
}
fn refuses(_: bool) -> Result<(), String> {
    Err("damaged".into())
}
pub(super) fn player(name: &str, script: &str) -> (Player, PathBuf) {
    let mut p = Player::new(&format!("memos-{name}"), &[30], 0, RepeatMode::Off, false);
    let root = p.rt.root.join("memos");
    std::fs::create_dir_all(&root).unwrap();
    let program = root.join("arecord");
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let pcm = root.join("pcm");
    std::fs::write(&pcm, "00-03: Y2 Microphone x :  : capture 1\n").unwrap();
    MEMOS.with_borrow_mut(|s| {
        s.places.pcm = pcm;
        s.places.window = opens;
    });
    let inside = root.join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    p.rt.model.settings.music_directory = inside.clone();
    p.rt.model.platform.battery.charging = ChargingState::OnBattery;
    p.rt.headless = true;
    p.rt.model.screen = Screen::VoiceMemos;
    MEMOS.with_borrow_mut(|s| s.places.source = made_up_here(&program));
    p.pass();
    passes(&mut p, "the page", |p| p.rt.model.microphone);
    (p, inside.join(FOLDER))
}
thread_local! {
    static PROGRAM: std::cell::RefCell<PathBuf> = std::cell::RefCell::default();
}
fn made_up_here(program: &Path) -> fn(String) -> Mic {
    PROGRAM.with_borrow_mut(|p| *p = program.to_owned());
    |device| Mic {
        program: PROGRAM.with_borrow(PathBuf::clone),
        device,
        least_room: 0,
    }
}
pub(super) fn ask(p: &mut Player, request: Ask) {
    p.rt.effect(Effect::Memo(request)).unwrap();
}
pub(super) fn heard(ms: u64) -> impl Fn(&Player) -> bool {
    move |p| matches!(p.rt.ui.memos.state, View::Recording { ms: now, .. } if now >= ms)
}
pub(super) fn done(p: &Player) -> bool {
    !recording() && p.rt.ui.memos.state == View::List && !p.rt.ui.memos.list.is_empty()
}
pub(super) const NOISE: &str = "exec cat /dev/zero";

#[test]
fn a_recording_pauses_the_music_goes_on_in_the_dark_and_is_saved() {
    let (mut p, folder) = player("dark", NOISE);
    p.until(1, 200);
    assert_eq!(p.rt.model.playback, PlaybackState::Playing);
    ask(&mut p, Ask::Record);
    assert!(recording());
    assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    passes(&mut p, "recording", heard(500));
    p.rt.effect(Effect::ScreenSleep).unwrap();
    assert!(p.rt.model.screen_off);
    let why = p.rt.awake_need(Instant::now()).map(|need| need.why);
    assert_eq!(why, Some(AwakeReason::Busy));
    p.run(Duration::from_millis(100));
    assert!(recording());
    // Any button: the page with the recording, and nothing else.
    for key in [C::PlayPause, C::Select, C::Back, C::Next] {
        p.rt.effect(Effect::ScreenSleep).unwrap();
        assert!(p.rt.locked_out(N::Press(key)), "{key:?}");
        assert!(!p.rt.model.screen_off);
        assert!(p.rt.locked_out(N::LongPress(key)) && p.rt.locked_out(N::Release(key)));
        assert!(!p.rt.locked_out(N::Press(key)), "lit, it is the page's");
        assert!(recording() && p.rt.model.screen == Screen::VoiceMemos);
        assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    }
    // A headphone's Play starts no music over it.
    p.rt.effect(Effect::TogglePlayback).unwrap();
    assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
    let memos = list(&folder);
    assert!(memos.len() == 1 && memos[0].ms >= 500);
    assert_eq!(p.rt.model.playback, PlaybackState::Paused, "not by itself");
    assert_eq!(p.rt.ui.memos.focus, 1);
}

#[test]
fn locked_the_buttons_stay_locked_and_the_recording_goes_on() {
    let (mut p, _) = player("locked", NOISE);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(200));
    p.rt.ui.locked = true;
    p.rt.effect(Effect::ScreenSleep).unwrap();
    assert!(p.rt.locked_out(N::Press(C::Select)));
    assert!(p.rt.model.screen_off && recording());
    assert!(p.rt.ui.memos.recording(), "the lock page says so");
    p.rt.ui.locked = false;
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
}

#[test]
fn from_a_dark_screen_nothing_starts_one() {
    let (mut p, folder) = player("pocket", NOISE);
    p.rt.model.screen_off = true;
    ask(&mut p, Ask::Record);
    assert!(!moving() && !folder.exists());
}

/// What ends a recording says so in the list, and saves it.
#[test]
fn it_is_saved_whatever_ends_it() {
    type Act = fn(&mut Player);
    let cases: [(&str, Act, Option<&str>); 7] = [
        (
            "forgotten",
            |p| {
                p.rt.model.screen_off = true;
                p.rt.dark_since = Instant::now().checked_sub(Duration::from_secs(4 * 3600));
            },
            Some("Ended after 4 hours in the dark"),
        ),
        (
            "battery",
            |p| p.rt.model.platform.battery.level = LowBattery::Low,
            Some("Ended: the battery is low"),
        ),
        (
            "timer",
            |p| {
                p.rt.ui.clocks.timer = Some(reborn_core::stopwatch::Timer::new(5, 0));
                p.rt.clocks_at(300_000);
            },
            Some("Ended for the alarm or timer"),
        ),
        (
            "storage",
            |p| p.rt.memos_leave_card(),
            Some("Ended: the storage was needed"),
        ),
        ("home", |p| p.rt.model.screen = Screen::Home, None),
        (
            "power-off",
            |p| {
                let deadline = p.rt.parties.begin(For::PowerOff);
                p.rt.parties.settle(For::PowerOff, deadline).unwrap();
            },
            None,
        ),
        (
            "sleep",
            |p| {
                let deadline = p.rt.parties.begin(For::Sleep);
                p.rt.parties.settle(For::Sleep, deadline).unwrap();
            },
            None,
        ),
    ];
    for (name, act, note) in cases {
        let (mut p, folder) = player(name, NOISE);
        ask(&mut p, Ask::Record);
        passes(&mut p, name, heard(300));
        act(&mut p);
        passes(&mut p, name, |_| !recording());
        let memos = list(&folder);
        assert!(memos.len() == 1 && memos[0].ms >= 300, "{name}");
        assert!(!reborn_platform::memos::torn(&memos), "{name}");
        p.rt.model.screen = Screen::VoiceMemos;
        passes(&mut p, name, done);
        let detail = &p.rt.ui.memos.list[0].detail;
        assert_eq!(detail, note.unwrap_or("Internal Storage"), "{name}");
        MEMOS.with_borrow_mut(|s| *s = Default::default());
    }
}

#[test]
fn on_a_battery_that_is_low_already_one_can_begin_and_critical_ends_it() {
    let (mut p, _) = player("low", NOISE);
    p.rt.model.platform.battery.level = LowBattery::Low;
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(200));
    p.rt.model.platform.battery.level = LowBattery::Critical;
    passes(&mut p, "saved", done);
    ask(&mut p, Ask::Record);
    assert!(!recording());
    assert_eq!(p.rt.ui.notice, "The battery is too low to record");
}

#[test]
fn a_card_is_opened_for_it_and_a_refused_one_keeps_nothing() {
    let (mut p, inside) = player("card", NOISE);
    let card = p.rt.root.join("memos/card");
    std::fs::create_dir_all(&card).unwrap();
    p.rt.model.sources = vec![Source {
        id: "card".into(),
        root: card.clone(),
        kind: MediaSource::SdCard("card".into()),
        online: true,
        mount: String::new(),
        mount_id: None,
    }];
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    let before = OPENED.load(Ordering::SeqCst);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(300));
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
    assert!(OPENED.load(Ordering::SeqCst) > before);
    assert_eq!(list(&card.join(FOLDER)).len(), 1);
    assert_eq!(p.rt.ui.memos.list[0].detail, "Card");
    // It goes and comes while the list is shown.
    p.rt.model.sources[0].online = false;
    passes(&mut p, "without the card", |p| {
        p.rt.ui.memos.list.is_empty()
    });
    p.rt.model.sources[0].online = true;
    passes(&mut p, "with it", |p| p.rt.ui.memos.list.len() == 1);
    ask(&mut p, Ask::Delete(0));
    passes(&mut p, "deleted", |_| list(&card.join(FOLDER)).is_empty());
    MEMOS.with_borrow_mut(|s| s.places.window = refuses);
    ask(&mut p, Ask::Record);
    passes(&mut p, "refused", |_| !recording());
    assert_eq!(p.rt.ui.notice, "The recording could not be saved");
    assert!(list(&card.join(FOLDER)).is_empty() && !inside.exists());
}

#[test]
fn a_microphone_in_use_leaves_no_empty_memo() {
    let (mut p, folder) = player("busy", "exit 1");
    ask(&mut p, Ask::Record);
    passes(&mut p, "ended", |_| !recording());
    assert_eq!(p.rt.ui.notice, "The microphone gives no sound");
    let files = || std::fs::read_dir(&folder).unwrap().count();
    passes(&mut p, "gone", |_| files() == 0);
}

#[test]
fn paused_and_on_again_by_the_page() {
    let (mut p, _) = player("pause", NOISE);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(200));
    ask(&mut p, Ask::Pause);
    let paused = |p: &Player| matches!(p.rt.ui.memos.state, View::Recording { paused: true, .. });
    passes(&mut p, "paused", paused);
    ask(&mut p, Ask::Pause);
    passes(&mut p, "on", |p| !paused(p));
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
}

#[test]
fn a_memo_plays_moves_and_gives_way() {
    let (mut p, folder) = player("play", NOISE);
    let out = listen(&mut p);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(20_000));
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
    ask(&mut p, Ask::Play(0));
    passes(&mut p, "sound", sounds(&out));
    let at = |p: &Player| match p.rt.ui.memos.state {
        View::Playing { ms, .. } => ms,
        _ => 0,
    };
    passes(&mut p, "playing", |p| at(p) > 0);
    ask(&mut p, Ask::Skip(1));
    passes(&mut p, "moved", |p| at(p) >= 10_000);
    // A headphone's Play holds it instead of starting music.
    p.rt.effect(Effect::TogglePlayback).unwrap();
    passes(&mut p, "held", |p| {
        matches!(p.rt.ui.memos.state, View::Playing { paused: true, .. })
    });
    assert_ne!(p.rt.model.playback, PlaybackState::Playing);
    p.rt.effect(Effect::TogglePlayback).unwrap();
    // Headphones pulled out: silent, and never on the speaker.
    p.rt.listening.headphones = Some(false);
    passes(&mut p, "silent", |_| !moving());
    assert_eq!(p.rt.ui.memos.state, View::List);
    assert_eq!(out.lock().unwrap().opened.len(), 1);
    assert_eq!(list(&folder).len(), 1);
}

/// The page opened again on the memos of the first and the second, with a third just come:
/// the list on the page is still the old one.
fn a_third_comes(name: &str) -> (Player, PathBuf, impl Fn(&str) -> PathBuf) {
    let (mut p, folder) = player(name, NOISE);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(20_000));
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
    let first = list(&folder)[0].path.clone();
    let at = {
        let folder = folder.clone();
        move |day: &str| folder.join(format!("2026-01-{day} 08.00.00.wav"))
    };
    std::fs::rename(first, at("01")).unwrap();
    std::fs::copy(at("01"), at("02")).unwrap();
    again(&mut p);
    passes(&mut p, "two", |p| p.rt.ui.memos.list.len() == 2);
    std::fs::copy(at("01"), at("03")).unwrap();
    again(&mut p);
    (p, folder, at)
}
fn again(p: &mut Player) {
    p.rt.model.screen = Screen::Home;
    p.pass();
    p.rt.model.screen = Screen::VoiceMemos;
    p.pass();
}

#[test]
fn the_question_keeps_its_memo_when_the_list_is_read_again() {
    let (mut p, folder, at) = a_third_comes("question");
    let oldest = p.rt.ui.memos.list.len() - 1;
    p.rt.ui.memos.state = View::Delete { memo: oldest };
    passes(&mut p, "three", |p| p.rt.ui.memos.list.len() == 3);
    let View::Delete { memo } = p.rt.ui.memos.state else {
        panic!("the question went")
    };
    p.rt.ui.memos.state = View::List;
    ask(&mut p, Ask::Delete(memo));
    passes(&mut p, "deleted", |_| list(&folder).len() == 2);
    assert!(!at("01").exists() && at("02").exists() && at("03").exists());
}

#[test]
fn a_memo_that_plays_stays_the_same_when_the_list_is_read_again() {
    let (mut p, folder, at) = a_third_comes("playing");
    let _out = listen(&mut p);
    let oldest = p.rt.ui.memos.list.len() - 1;
    ask(&mut p, Ask::Play(oldest));
    passes(&mut p, "three", |p| p.rt.ui.memos.list.len() == 3);
    passes(
        &mut p,
        "playing",
        |p| matches!(p.rt.ui.memos.state, View::Playing { ms, .. } if ms > 0),
    );
    let View::Playing { memo, .. } = p.rt.ui.memos.state else {
        panic!("it ended")
    };
    ask(&mut p, Ask::Delete(memo));
    passes(&mut p, "deleted", |_| list(&folder).len() == 2);
    assert!(!at("01").exists() && at("02").exists() && at("03").exists());
}

#[test]
fn after_a_power_cut_the_page_mends_the_memo() {
    let (mut p, folder) = player("cut", NOISE);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(1000));
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
    let path = list(&folder)[0].path.clone();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[40..44].fill(0);
    std::fs::write(&path, bytes).unwrap();
    assert!(reborn_platform::memos::torn(&list(&folder)));
    p.rt.model.screen = Screen::Home;
    p.pass();
    p.rt.model.screen = Screen::VoiceMemos;
    p.pass();
    let whole = |_: &Player| !reborn_platform::memos::torn(&list(&folder));
    passes(&mut p, "mended", whole);
}

#[test]
fn no_name_of_a_memo_is_logged_or_reported() {
    let (mut p, folder) = player("private", NOISE);
    ask(&mut p, Ask::Record);
    passes(&mut p, "recording", heard(300));
    ask(&mut p, Ask::Stop);
    passes(&mut p, "saved", done);
    let name = list(&folder)[0].name.clone();
    let shown = p.rt.ui.memos.list[0].name.clone();
    let said = p.rt.snapshot().to_string();
    assert!(!said.contains(&name) && !said.contains(&shown));
}
