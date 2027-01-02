//! Plays with a clock that is not the network's, and with none.
use super::*;

fn clock(p: &mut Player, source: &str, tls_ready: bool) {
    let status = json!({"schema": 1, "clock_sane": true, "tls_ready": tls_ready, "source": source});
    fs::write(p.root.join("time-status.json"), status.to_string()).unwrap();
    p.rt.clock_trusted = None;
}
fn player(name: &str) -> Player {
    let mut p = Player::new(name, &[31], 0, RepeatMode::Off, false);
    p.rt.model.settings.scrobble_log = true;
    p.rt.model.queue[0].artist = "Nobody".into();
    p
}
/// The song is heard far enough to count; its position runs ahead of the clock as far as it may.
fn hear(p: &mut Player) {
    p.rt.model.playback = PlaybackState::Playing;
    for step in 0..16 {
        p.rt.model.position_ms = step * 1_400;
        p.rt.scrobble_tick();
    }
}
/// The times of the plays in the scrobbler log.
fn logged(p: &Player) -> Vec<i64> {
    let log = p.root.join("music/.scrobbler.log");
    let text = fs::read_to_string(log).unwrap_or_default();
    let plays = text.lines().filter(|l| l.starts_with("Nobody\t"));
    plays
        .map(|l| l.split('\t').nth(6).unwrap().parse().unwrap())
        .collect()
}
fn is_now(times: &[i64]) -> bool {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    times.len() == 1 && (now - times[0]).abs() < 60
}

#[test]
fn a_clock_set_by_hand_dates_plays_and_is_not_trusted_for_the_network() {
    let mut p = player("undated-manual");
    clock(&mut p, "manual", false);
    hear(&mut p);
    assert!(is_now(&logged(&p)), "{:?}", logged(&p));
    assert!(p.rt.model.smart.clock_set(), "rules on days count");
    assert_eq!(p.rt.trusted_unix(), None);
}

/// Y2Linux lets a network time count for TLS for 24 hours awake.
#[test]
fn a_network_clock_awake_for_a_day_still_dates_plays() {
    let mut p = player("undated-day");
    clock(&mut p, "ntp", false);
    hear(&mut p);
    assert!(is_now(&logged(&p)), "{:?}", logged(&p));
    assert_eq!(p.rt.trusted_unix(), None);
}

#[test]
fn a_clock_at_the_build_date_dates_nothing() {
    let mut p = player("undated-floor");
    clock(&mut p, "build_floor", false);
    hear(&mut p);
    assert!(logged(&p).is_empty());
}

#[test]
fn a_play_without_a_time_gets_it_after_a_restart() {
    let mut p = player("undated-before");
    hear(&mut p);
    assert!(logged(&p).is_empty());
    let root =
        std::env::temp_dir().join(format!("reborn-main-undated-after-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("state")).unwrap();
    for file in fs::read_dir(p.root.join("state")).unwrap().flatten() {
        if file.path().is_file() {
            fs::copy(file.path(), root.join("state").join(file.file_name())).unwrap();
        }
    }
    drop(p);
    let mut p = Player::start(root, &[31], 0, RepeatMode::Off, false);
    p.rt.model.settings.scrobble_log = true;
    p.rt.scrobble_tick();
    assert!(logged(&p).is_empty());
    clock(&mut p, "ntp", true);
    p.rt.scrobble_tick();
    assert!(is_now(&logged(&p)), "{:?}", logged(&p));
    p.rt.scrobble_tick();
    assert_eq!(logged(&p).len(), 1, "once");
}
