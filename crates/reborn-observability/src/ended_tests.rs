use super::*;

fn observer(name: &str) -> (Observer, PathBuf) {
    let p = std::env::temp_dir().join(format!(
        "reborn-{}-{}-{name}",
        std::process::id(),
        wall_ms()
    ));
    fs::create_dir_all(&p).unwrap();
    (Observer::new(&p).unwrap(), p)
}

#[test]
fn a_worker_that_ended_owes_no_heartbeat() {
    let (o, p) = observer("ended");
    o.heartbeat("playback", 0);
    o.heartbeat("database", 10);
    assert!(o.owes("playback") && o.failed());
    o.worker_ended("playback");
    assert!(!o.owes("playback"), "its last heartbeat stayed");
    assert!(!o.failed());
    assert_eq!(o.health()["overall"], "ok");
    assert!(o.owes("database"), "another worker's was taken too");
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn a_worker_that_is_started_again_is_watched_again() {
    let (o, p) = observer("again");
    o.heartbeat("playback", 0);
    o.worker_ended("playback");
    assert!(!o.failed(), "its last heartbeat stayed");
    o.heartbeat("playback", 0);
    assert!(o.owes("playback") && o.failed());
    assert_eq!(
        o.health()["subsystems"]["worker_playback"]["state"],
        "failed"
    );
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn the_last_lines_are_in_the_file_when_the_player_ends() {
    for round in 0..20 {
        let (o, p) = observer(&format!("last-{round}"));
        let end = LastLines(o.clone(), Duration::from_secs(60));
        for n in 0..200 {
            o.emit(
                Level::Warn,
                "core",
                &format!("line_{n}"),
                "",
                None,
                json!({}),
            );
        }
        drop(end);
        let text = fs::read_to_string(p.join("reborn-current.jsonl")).unwrap_or_default();
        assert_eq!(text.lines().count(), 200, "round {round}");
        fs::remove_dir_all(p).unwrap();
    }
}

#[test]
fn a_log_that_cannot_be_written_does_not_hold_up_the_end() {
    let (o, p) = observer("stuck");
    // Opening a pipe nobody reads waits for ever.
    let made = std::process::Command::new("mkfifo")
        .arg(p.join("reborn-current.jsonl"))
        .status();
    assert!(made.unwrap().success());
    let limit = Duration::from_millis(100);
    let end = LastLines(o.clone(), limit);
    for n in 0..400 {
        o.emit(
            Level::Warn,
            "core",
            &format!("line_{n}"),
            "",
            None,
            json!({}),
        );
    }
    let start = Instant::now();
    drop(end);
    // Without the limit it never comes.
    assert!(start.elapsed() >= limit);
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn the_player_waits_half_a_second_at_most() {
    let (o, p) = observer("limit");
    assert_eq!(o.last_lines().1, Duration::from_millis(500));
    fs::remove_dir_all(p).unwrap();
}
