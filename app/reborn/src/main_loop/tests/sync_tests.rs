//! Sync Music with a stand-in program.
use super::*;
use crate::sync::{Places, SYNC};
use reborn_core::platform::SdCard;
use reborn_core::{PlatformTask, SyncRequest};
use reborn_ui::{SyncStep, SyncView, WifiStatus};
use std::os::unix::fs::PermissionsExt;

#[path = "sync_photos_tests.rs"]
mod photos;
#[path = "sync_stars_tests.rs"]
mod stars;

struct Set {
    folder: PathBuf,
}
/// Everything a sync needs is there; `script` plays the program.
fn set(name: &str, p: &mut Player, script: &str) -> Set {
    let folder = std::env::temp_dir().join(format!("sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("data")).unwrap();
    std::fs::create_dir_all(folder.join("card/Ponticello")).unwrap();
    std::fs::write(folder.join("data/pairing.json"), "{}").unwrap();
    std::fs::write(folder.join("clock"), r#"{"tls_ready":true}"#).unwrap();
    let program = folder.join("program");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\n[ \"$*\" = --features ] || echo \"$*\" >'{}/args'\n{script}\n",
            folder.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    SYNC.with_borrow_mut(|s| {
        s.places = Places {
            program,
            data: folder.join("data"),
            folder: folder.join("card/Ponticello"),
            photos: folder.join("card/Photos/Mac"),
            clock: folder.join("clock"),
            window: |_| Ok(()),
        }
    });
    p.rt.ui.wifi.status = WifiStatus::Connected("Home".into());
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    Set { folder }
}
fn ask(p: &mut Player, request: SyncRequest) {
    p.rt.effect(Effect::Sync(request)).unwrap();
}
fn follow(p: &mut Player, until: impl Fn(&SyncView) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !until(&p.rt.ui.sync) {
        assert!(Instant::now() < end, "still {:?}", p.rt.ui.sync);
        p.rt.sync_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn holds_wifi(p: &Player) -> bool {
    p.rt.parties
        .needs(Instant::now())
        .any(|need| need.keep_wifi)
}
fn ended(view: &SyncView) -> bool {
    !matches!(view, SyncView::Working(_))
}
fn why(view: &SyncView) -> &str {
    match view {
        SyncView::Failed { why, .. } => why,
        _ => panic!("{view:?}"),
    }
}

#[test]
fn a_sync_keeps_the_player_awake_with_wifi_and_then_scans() {
    let mut p = quiet_player("sync-good");
    let set = set(
        "good",
        &mut p,
        r#"echo '{"event":"downloading","done":1,"of":2,"bytes":5}'; while [ ! -e "${0%program}go" ]; do sleep 0.02; done; echo '{"result":"done","added":2}'"#,
    );
    p.rt.model.screen_off = true;
    ask(&mut p, SyncRequest::Start);
    assert!(p.rt.awake_need(Instant::now()).is_some());
    assert!(holds_wifi(&p));
    follow(&mut p, |view| {
        matches!(view, SyncView::Working(SyncStep::Copying { done: 1, .. }))
    });
    std::fs::write(set.folder.join("go"), "").unwrap();
    follow(&mut p, ended);
    let SyncView::Done(done) = &p.rt.ui.sync else {
        panic!("{:?}", p.rt.ui.sync)
    };
    assert!(done.added == 2 && done.scanning && p.rt.model.library.scanning);
    assert!(set.folder.join("data/last-sync").exists());
    let args = std::fs::read_to_string(set.folder.join("args")).unwrap();
    assert!(
        args.starts_with("--lines ") && !args.contains("--confirm-removals"),
        "{args}"
    );
}

#[test]
fn nothing_starts_before_everything_is_there() {
    let mut p = quiet_player("sync-checks");
    let set = set("checks", &mut p, "exit 1");
    p.rt.model.platform.snapshot.storage.sd = SdCard::Absent;
    ask(&mut p, SyncRequest::StartOnNewCard);
    assert_eq!(why(&p.rt.ui.sync), "no_card");
    std::fs::write(set.folder.join("clock"), r#"{"tls_ready":false}"#).unwrap();
    ask(&mut p, SyncRequest::Start);
    assert_eq!(why(&p.rt.ui.sync), "no_clock");
    p.rt.ui.wifi.status = WifiStatus::Disconnected;
    ask(&mut p, SyncRequest::Start);
    assert_eq!(why(&p.rt.ui.sync), "no_wifi");
    std::fs::remove_file(set.folder.join("data/pairing.json")).unwrap();
    ask(&mut p, SyncRequest::Start);
    assert_eq!(why(&p.rt.ui.sync), "not_paired");
    assert!(!set.folder.join("args").exists());
}

#[test]
fn a_new_card_gets_its_folder_after_a_yes() {
    let mut p = quiet_player("sync-card");
    let set = set("card", &mut p, r#"echo '{"result":"done"}'"#);
    let folder = set.folder.join("card/Ponticello");
    std::fs::remove_dir(&folder).unwrap();
    ask(&mut p, SyncRequest::Start);
    assert_eq!(p.rt.ui.sync, SyncView::NewCard);
    assert!(!folder.exists());
    ask(&mut p, SyncRequest::StartOnNewCard);
    follow(&mut p, ended);
    assert!(folder.is_dir());
    assert!(matches!(p.rt.ui.sync, SyncView::Done(_)));
}

#[test]
fn many_removals_are_asked_about_and_then_confirmed() {
    let mut p = quiet_player("sync-many");
    let set = set(
        "many",
        &mut p,
        r#"case "$*" in *--confirm-removals*) echo '{"result":"done","removed":40}';; *) echo '{"result":"failed","why":"many_removals","count":40,"of":60}';; esac"#,
    );
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert_eq!(p.rt.ui.sync, SyncView::ManyRemovals { count: 40, of: 60 });
    assert!(!set.folder.join("data/last-sync").exists());
    ask(&mut p, SyncRequest::StartWithRemovals);
    follow(&mut p, ended);
    assert!(matches!(&p.rt.ui.sync, SyncView::Done(done) if done.removed == 40));
}

/// 14,000 songs without a record take a player many minutes: a count moves, the dark changes nothing.
#[test]
fn the_page_counts_a_long_comparison_and_it_can_be_cancelled() {
    let mut p = quiet_player("sync-comparing");
    let script = r#"echo '{"event":"checking"}'
echo '{"event":"comparing","done":50,"of":14000}'
while [ ! -e "$here/go" ]; do sleep 0.01; done
echo '{"event":"comparing","done":100,"of":14000}'
read line; echo '{"result":"failed","why":"cancelled"}'"#;
    let set = set(
        "comparing",
        &mut p,
        &format!("here=\"${{0%/*}}\"\n{script}"),
    );
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, |view| {
        format!("{view:?}").contains("done: 50, of: 14000")
    });
    p.rt.model.screen_off = true;
    std::fs::write(set.folder.join("go"), "").unwrap();
    follow(&mut p, |view| {
        format!("{view:?}").contains("done: 100, of: 14000")
    });
    assert!(holds_wifi(&p));
    ask(&mut p, SyncRequest::Cancel);
    follow(&mut p, ended);
    assert_eq!(why(&p.rt.ui.sync), "cancelled");
    assert!(!holds_wifi(&p));
}

#[test]
fn a_cancelled_sync_lets_the_player_sleep_again() {
    let mut p = quiet_player("sync-cancel");
    let _set = set(
        "cancel",
        &mut p,
        r#"while read line; do [ "$line" = cancel ] && echo '{"result":"failed","why":"cancelled"}' && exit; done"#,
    );
    p.rt.model.screen_off = true;
    ask(&mut p, SyncRequest::Start);
    assert!(holds_wifi(&p));
    ask(&mut p, SyncRequest::Cancel);
    assert_eq!(p.rt.ui.sync, SyncView::Working(SyncStep::Cancelling));
    follow(&mut p, ended);
    assert_eq!(why(&p.rt.ui.sync), "cancelled");
    assert!(!holds_wifi(&p));
}

/// The player goes off while `script` runs as the program; how long that took.
fn power_off(p: &mut Player, set: &Set) -> Duration {
    ask(p, SyncRequest::Start);
    let end = Instant::now() + Duration::from_secs(20);
    while !set.folder.join("runs").is_file() {
        assert!(Instant::now() < end, "never started: {:?}", p.rt.ui.sync);
        p.rt.sync_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    let intent = reborn_core::platform::ShutdownIntent {
        id: "off".into(),
        restart: false,
        low_battery: true,
    };
    let (log, started) = (p.main.log.clone(), Instant::now());
    shut_down(&mut p.rt, &log, Some(&intent));
    started.elapsed()
}
fn endings(p: &Player) -> Vec<String> {
    let events = p.rt.log.events(1000, Some("library"), None, None);
    let of = |e: &serde_json::Value| {
        let ended = e["event"] == "sync_failed" || e["event"] == "sync_done";
        ended.then(|| format!("{} {}", e["event"], e["fields"]["why"]).replace('"', ""))
    };
    let events = serde_json::to_value(events).unwrap();
    events.as_array().unwrap().iter().filter_map(of).collect()
}

/// y2r-1603: a program that is still there when init unmounts keeps the card and the data in use.
#[test]
fn a_power_off_waits_for_the_program_to_leave_the_card() {
    let mut p = quiet_player("sync-off");
    let set = set(
        "off",
        &mut p,
        r#"[ "$*" != --features ] || exit; here="${0%/*}"; touch "$here/runs"; cat >/dev/null; sleep 0.6; touch "$here/left"; echo '{"result":"failed","why":"cancelled"}'"#,
    );
    let took = power_off(&mut p, &set);
    assert!(set.folder.join("left").is_file(), "gone off after {took:?}");
    assert!(took < For::PowerOff.limit(), "{took:?}");
    assert_eq!(endings(&p), ["sync_failed cancelled"]);
}

#[test]
fn a_power_off_ends_a_program_that_does_not_leave_the_card() {
    let mut p = quiet_player("sync-off-stuck");
    let set = set(
        "off-stuck",
        &mut p,
        r#"[ "$*" != --features ] || exit; here="${0%/*}"; touch "$here/runs"; while :; do echo >>"$here/beat"; sleep 0.02; done"#,
    );
    let took = power_off(&mut p, &set);
    let beats = || std::fs::metadata(set.folder.join("beat")).map_or(0, |m| m.len());
    let then = beats();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(beats(), then, "still there after {took:?}");
    let limit = For::PowerOff.limit() + Duration::from_secs(1);
    assert!(took < limit, "{took:?}");
    assert_eq!(endings(&p), ["sync_failed cancelled"]);
}

#[test]
fn a_card_that_leaves_ends_the_sync() {
    let mut p = quiet_player("sync-eject");
    let _set = set(
        "eject",
        &mut p,
        r#"read line; echo "{\"result\":\"failed\",\"why\":\"$line\"}""#,
    );
    ask(&mut p, SyncRequest::Start);
    p.rt.model.platform.snapshot.storage.sd = SdCard::OnComputer;
    follow(&mut p, ended);
    assert_eq!(why(&p.rt.ui.sync), "no_card");
}

/// The platform calls a busy card unreadable now and then; the write window knows better.
#[test]
fn a_card_that_answers_late_does_not_end_the_sync() {
    let mut p = quiet_player("sync-busy");
    let set = set(
        "busy",
        &mut p,
        r#"while [ ! -e "${0%/*}/go" ]; do sleep 0.01; done; echo '{"result":"failed","why":"unreachable"}'"#,
    );
    p.rt.model.platform.snapshot.storage.sd = SdCard::Error;
    ask(&mut p, SyncRequest::StartOnNewCard);
    for _ in 0..20 {
        p.rt.sync_tick();
    }
    assert!(
        matches!(p.rt.ui.sync, SyncView::Working(_)),
        "{:?}",
        p.rt.ui.sync
    );
    std::fs::write(set.folder.join("go"), "").unwrap();
    follow(&mut p, ended);
    assert_eq!(why(&p.rt.ui.sync), "unreachable");
}

#[test]
fn an_ending_is_shown_until_the_page_was_left() {
    let mut p = quiet_player("sync-seen");
    let _set = set(
        "seen",
        &mut p,
        r#"echo '{"result":"failed","why":"unreachable"}'"#,
    );
    p.rt.model.screen = Screen::Home;
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    for (screen, shown) in [
        (Screen::Home, true),
        (Screen::SettingsLibrary, true),
        (Screen::Home, false),
    ] {
        p.rt.model.screen = screen;
        p.rt.sync_tick();
        let failed = matches!(p.rt.ui.sync, SyncView::Failed { .. });
        assert_eq!(failed, shown, "{screen:?}");
    }
}

#[test]
fn a_card_asked_for_is_let_go() {
    for task in [PlatformTask::SdRepair, PlatformTask::SdDisk(true)] {
        let mut p = quiet_player("sync-lend");
        let _set = set("lend", &mut p, r#"read line; exit 1"#);
        ask(&mut p, SyncRequest::Start);
        let _ = p.rt.on_platform(task);
        follow(&mut p, ended);
        assert_eq!(why(&p.rt.ui.sync), "no_card");
    }
}

#[test]
fn the_card_is_opened_before_and_closed_after() {
    static ASKED: Mutex<Vec<(bool, bool)>> = Mutex::new(Vec::new());
    static ARGS: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut p = quiet_player("sync-window");
    let set = set("window", &mut p, r#"echo '{"result":"done"}'"#);
    *ARGS.lock().unwrap() = Some(set.folder.join("args"));
    SYNC.with_borrow_mut(|s| {
        s.places.window = |open| {
            let started = ARGS.lock().unwrap().as_ref().unwrap().exists();
            ASKED.lock().unwrap().push((open, started));
            Ok(())
        }
    });
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    let end = Instant::now() + Duration::from_secs(20);
    while ASKED.lock().unwrap().len() < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(*ASKED.lock().unwrap(), [(true, false), (false, true)]);
}

#[test]
fn a_card_that_stays_shut_starts_nothing() {
    let mut p = quiet_player("sync-shut");
    let set = set("shut", &mut p, "exit 1");
    SYNC.with_borrow_mut(|s| s.places.window = |_| Err("sd_not_writable".into()));
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    assert_eq!(why(&p.rt.ui.sync), "storage");
    assert!(!set.folder.join("args").exists());
}

/// What was noted for the computer: (song, end, left within the last second of it).
fn heard(data: &std::path::Path) -> Vec<(String, String, bool)> {
    let text = std::fs::read_to_string(data.join("listens")).unwrap_or_default();
    text.lines()
        .map(|line| {
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            let (left, all) = (&line["left_at_ms"], &line["duration_ms"]);
            (
                line["path"].as_str().unwrap().to_owned(),
                line["end"].as_str().unwrap().to_owned(),
                left.as_u64().unwrap() + 1_000 >= all.as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn songs_that_end_and_songs_left_with_next_are_told_apart() {
    for gapless in [false, true] {
        let mut p = Player::new("sync-heard", &[3, 8, 8], 0, RepeatMode::Off, false);
        let set = set("heard", &mut p, "exit 1");
        p.rt.model.settings.gapless_enabled = gapless;
        let songs: Vec<_> = p.rt.model.queue.iter().map(|t| t.path.clone()).collect();
        let folder = songs[0].parent().unwrap().to_path_buf();
        let name = |n: usize| {
            songs[n]
                .strip_prefix(&folder)
                .unwrap()
                .display()
                .to_string()
        };
        SYNC.with_borrow_mut(|s| s.places.folder = folder.clone());
        let end = Instant::now() + Duration::from_secs(20);
        while p.rt.model.queue_position == 0 || p.rt.model.position_ms < 3_000 {
            assert!(Instant::now() < end, "at {}", p.rt.model.position_ms);
            p.pass();
            p.rt.listens_tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        p.rt.effect(Effect::NextTrack).unwrap();
        while heard(&set.folder.join("data")).len() < 2 {
            assert!(Instant::now() < end, "Next was not noted");
            p.pass();
            p.rt.listens_tick();
        }
        let data = set.folder.join("data");
        assert_eq!(
            heard(&data),
            [
                (name(0), "finished".into(), true),
                (name(1), "next".into(), false)
            ],
            "gapless {gapless}"
        );
    }
}

#[test]
fn the_program_gets_the_songs_heard_and_the_boot_they_count_from() {
    let mut p = quiet_player("sync-listens");
    let set = set("listens", &mut p, "exit 1");
    std::fs::write(set.folder.join("data/listens"), "x\n").unwrap();
    ask(&mut p, SyncRequest::Start);
    follow(&mut p, ended);
    let args = std::fs::read_to_string(set.folder.join("args")).unwrap();
    let data = set.folder.join("data").display().to_string();
    assert!(
        args.contains(&format!("--history {data}/history.db --boot ")),
        "{args}"
    );
    assert!(args.contains(" --boot-ms "), "{args}");
    assert!(
        args.contains(&format!("--listens {data}/listens.sync")),
        "{args}"
    );
    assert!(!set.folder.join("data/listens").exists());
}

#[test]
fn the_program_leaves_the_song_that_plays_and_the_next_one_alone() {
    let mut p = Player::new("sync-next", &[60, 60, 60], 0, RepeatMode::Off, false);
    let script = r#"[ "$*" = --features ] && exit 2; for n in 1 2 3; do read -r line; echo "$line" >>"${0%/*}/told"; done
        echo '{"result":"done"}'"#;
    let set = set("next", &mut p, script);
    let folder = p.rt.model.queue[0].path.parent().unwrap().to_path_buf();
    let names: Vec<_> = (p.rt.model.queue.iter())
        .map(|t| {
            t.path
                .strip_prefix(&folder)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    // A folder it can start in, then the one of the songs.
    ask(&mut p, SyncRequest::Start);
    SYNC.with_borrow_mut(|s| s.places.folder = folder);
    let told = || std::fs::read_to_string(set.folder.join("told")).unwrap_or_default();
    for lines in 1..=3 {
        follow(&mut p, |_| told().lines().count() >= lines);
        if lines < 3 {
            p.rt.effect(Effect::NextTrack).unwrap();
        }
    }
    let told: Vec<serde_json::Value> = (told().lines())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        told,
        [
            json!({"playing": names[0], "next": names[1]}),
            json!({"playing": names[1], "next": names[2]}),
            json!({"playing": names[2], "next": null}),
        ]
    );
    follow(&mut p, ended);
}

/// The computer pairs it over USB while the player runs: Home knows the next time it comes up.
#[test]
fn home_knows_a_pairing_made_while_the_player_runs() {
    let mut p = quiet_player("sync-pairing");
    let set = set("pairing", &mut p, "");
    let pairing = set.folder.join("data/pairing.json");
    std::fs::remove_file(&pairing).unwrap();
    let home = |p: &mut Player| {
        for screen in [Screen::Music, Screen::Home] {
            p.rt.model.screen = screen;
            p.rt.sync_tick();
        }
        p.rt.model.sync_paired
    };
    assert!(!home(&mut p));
    std::fs::write(&pairing, "{}").unwrap();
    p.rt.sync_tick();
    assert!(!p.rt.model.sync_paired, "no look at the disk in every pass");
    assert!(home(&mut p));
    assert_eq!(p.rt.ui.sync, SyncView::Ready { last: None });
    std::fs::remove_file(&pairing).unwrap();
    assert!(!home(&mut p));
}

#[test]
fn reading_old_plays_from_lastfm_keeps_the_player_awake_with_wifi_until_it_is_over() {
    use reborn_core::recommend::Importing;
    let mut p = quiet_player("import-awake");
    p.rt.model.screen_off = true;
    let mut wanted = |importing| {
        std::sync::Arc::make_mut(&mut p.rt.model.for_you).importing = importing;
        p.rt.wifi_wanted(Instant::now())
    };
    assert!(!wanted(Importing::Idle));
    assert!(wanted(Importing::Running(200)));
    assert!(!wanted(Importing::Done(400)));
    assert!(!wanted(Importing::Failed("No answer".into())));
}
