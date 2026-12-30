use super::*;

fn start(script: &str) -> MusicSync {
    MusicSync::start("/bin/sh", &["-c", script]).unwrap()
}
fn next(sync: &mut MusicSync) -> Said {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        if let Some(said) = sync.poll() {
            return said;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("nothing was said");
}
fn outcome(sync: &mut MusicSync) -> Outcome {
    loop {
        if let Said::Ended(outcome) = next(sync) {
            return outcome;
        }
    }
}
fn failed(why: &str) -> Outcome {
    Outcome::Failed(Failure::new(why))
}

#[test]
fn progress_comes_first_and_one_ending_last() {
    let mut sync = start(
        r#"echo '{"event":"downloading","done":3,"of":25,"bytes":900}'; read go
        echo '{"result":"done","added":25,"kept":["Music/a.mp3"],"stale":true,"listens_sent":4}'"#,
    );
    let progress = Progress::Downloading {
        done: 3,
        of: 25,
        bytes: 900,
    };
    assert_eq!(next(&mut sync), Said::Progress(progress));
    sync.playing(None, None);
    let report = Report {
        added: 25,
        kept: vec!["Music/a.mp3".into()],
        stale: true,
        ..Report::default()
    };
    assert_eq!(outcome(&mut sync), Outcome::Done(report));
    assert_eq!(sync.poll(), None);
}

#[test]
fn songs_heard_that_did_not_arrive_are_told() {
    let mut sync = start(r#"echo '{"result":"done","listens_failed":true,"listens_refused":2}'"#);
    let report = Report {
        listens_failed: true,
        listens_refused: 2,
        ..Report::default()
    };
    assert_eq!(outcome(&mut sync), Outcome::Done(report));
}

#[test]
fn a_failure_keeps_its_numbers() {
    let mut sync =
        start(r#"echo '{"result":"failed","why":"no_space","needed":9,"free":4}'; exit 3"#);
    let failure = Failure {
        needed: 9,
        free: 4,
        ..Failure::new("no_space")
    };
    assert_eq!(outcome(&mut sync), Outcome::Failed(failure));
}

#[test]
fn a_program_that_dies_or_talks_nonsense_has_stopped() {
    for script in [
        "kill -9 $$",
        "echo hello; echo '{\"event\":\"new\"}'",
        "exit 0",
    ] {
        assert_eq!(outcome(&mut start(script)), failed("stopped"), "{script}");
    }
}

#[test]
fn a_missing_program_is_an_error() {
    assert!(MusicSync::start("/nowhere/sync", &[]).is_err());
}

#[test]
fn cancel_is_said_in_words() {
    let mut sync = start(r#"read word; echo "{\"result\":\"failed\",\"why\":\"$word\"}""#);
    sync.cancel();
    assert_eq!(outcome(&mut sync), failed("cancel"));
}

#[test]
fn a_program_deaf_to_cancel_is_killed() {
    let mut sync = start("exec sleep 60");
    sync.grace = Duration::from_millis(100);
    sync.cancel();
    let begun = Instant::now();
    assert_eq!(outcome(&mut sync), failed("cancelled"));
    assert!(begun.elapsed() < Duration::from_secs(10));
}

#[test]
fn the_song_that_plays_is_named_safely() {
    let mut sync = start(
        r#"read -r line; [ "$line" = '{"next":"Music/c.mp3","playing":"Music/a \"b\"\n.mp3"}' ] && echo '{"result":"done"}'"#,
    );
    sync.playing(Some("Music/a \"b\"\n.mp3"), Some("Music/c.mp3"));
    assert_eq!(outcome(&mut sync), Outcome::Done(Report::default()));
}

#[test]
fn a_program_that_does_not_read_holds_nobody_up() {
    let mut sync = start("exec sleep 60");
    sync.grace = Duration::ZERO;
    let begun = Instant::now();
    for _ in 0..3000 {
        sync.playing(Some(&"a".repeat(200)), None);
    }
    assert!(begun.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_player_that_goes_takes_the_program_with_it() {
    let folder = std::env::temp_dir().join(format!("music-sync-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mark = folder.join("ended");
    let sync = start(&format!("cat >/dev/null; echo x >'{}'", mark.display()));
    drop(sync);
    let until = Instant::now() + Duration::from_secs(20);
    while !mark.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(mark.exists());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_ratings_are_counted_in_the_ending() {
    let mut sync = start(
        r#"echo '{"result":"done","stars_given":3,"stars_written":0,"stars_waiting":2,"stars_failed":true}'"#,
    );
    let report = Report {
        stars_given: 3,
        stars_waiting: 2,
        stars_failed: Some(true),
        ..Report::default()
    };
    assert_eq!(outcome(&mut sync), Outcome::Done(report));
}

#[test]
fn photos_are_told_and_counted_and_words_not_known_are_passed_over() {
    let mut sync = start(
        r#"echo '{"event":"photos","done":3,"of":52}'; echo '{"event":"films","done":1}'
        echo '{"result":"done","photos_added":3,"photos_removed":1,"photos_left":2,"photos_failed":false,"films":9}'"#,
    );
    let mut said = vec![];
    let ended = loop {
        match sync.poll() {
            Some(Said::Ended(outcome)) => break outcome,
            Some(Said::Progress(progress)) => said.push(progress),
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let report = Report {
        photos_added: 3,
        photos_removed: 1,
        photos_left: 2,
        photos_failed: Some(false),
        ..Report::default()
    };
    assert_eq!(ended, Outcome::Done(report));
    // Only the newest is kept, and the program may end before the first look.
    assert!(said.is_empty() || said == [Progress::Photos { done: 3, of: 52 }]);
    let line = br#"{"event":"photos","done":3,"of":52}"#;
    let photos: Progress = serde_json::from_slice(line).unwrap();
    assert_eq!(photos, Progress::Photos { done: 3, of: 52 });
}

/// The answer of a program that is `script`, and whether it was given in time.
fn asked(name: &str, script: &str) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let file = std::env::temp_dir().join(format!("features-{name}-{}", std::process::id()));
    std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    features(&file.to_string_lossy(), Duration::from_secs(1))
}

#[test]
fn a_program_says_what_it_can_do() {
    let told = asked(
        "new",
        r#"[ "$*" = --features ] && echo '{"features":["listens","stars"]}'"#,
    );
    assert_eq!(told, ["listens", "stars"]);
}

#[test]
fn anything_else_is_no_answer() {
    for (name, script) in [
        ("old", r#"echo '{"features":["stars"]}'; exit 2"#),
        ("words", "echo stars"),
        ("silent", ""),
        ("form", r#"echo '{"features":"stars"}'"#),
        (
            "long",
            r#"printf '%9999s' ''; echo '{"features":["stars"]}'"#,
        ),
        (
            "endless",
            "while :; do echo '{\"features\":[\"stars\"]}'; done",
        ),
    ] {
        assert!(asked(name, script).is_empty(), "{name}");
    }
    assert!(features("/no/such/program", Duration::from_secs(1)).is_empty());
}

#[test]
fn a_program_that_does_not_answer_is_not_waited_for() {
    let begun = Instant::now();
    assert!(asked("stuck", "exec sleep 30").is_empty());
    // One of its own holds the pipe open.
    let told = asked("child", "sleep 9 & echo '{\"features\":[\"stars\"]}'");
    assert_eq!(told, ["stars"]);
    assert!(begun.elapsed() < Duration::from_secs(8));
}
