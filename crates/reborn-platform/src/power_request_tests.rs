//! Turning the player off, with a made-up power daemon and a script in place of the programs:
//! the real ones would turn off the computer this runs on.
use super::*;
use std::{
    io::{BufRead, BufReader},
    os::unix::net::UnixListener,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

struct Fixture {
    dir: PathBuf,
    program: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn new() -> Fixture {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("reborn-off-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program").to_str().unwrap().to_owned();
        // By another process: one forked here meanwhile would hold the script open for writing.
        let script = "#!/bin/sh\necho started >> \"${0%/*}/started\"\n";
        let written = Command::new("/bin/sh")
            .args(["-c", "printf %s \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh"])
            .args([script, &program])
            .status()
            .unwrap();
        assert!(written.success());
        Fixture { dir, program }
    }

    fn request(&self, old_ways: OldWays, reboot: bool) -> Result<(), String> {
        TurnOff {
            contract: &self.dir.join("contract"),
            socket: &self.dir.join("power.sock"),
            poweroff: &self.program,
            reboot: &self.program,
            old_ways,
        }
        .request(reboot)
    }

    fn starts(&self) -> usize {
        let text = fs::read_to_string(self.dir.join("started")).unwrap_or_default();
        text.lines().count()
    }
}

#[test]
fn without_root_no_program_turns_the_player_off() {
    let fixture = Fixture::new();
    for reboot in [false, true] {
        let answer = fixture.request(OldWays::Closed, reboot);
        assert_eq!(fixture.starts(), 0, "the program was started");
        assert!(answer.is_err());
    }
}

#[test]
fn as_root_the_old_ways_still_work() {
    let fixture = Fixture::new();
    for (reboot, starts) in [(false, 1), (true, 2)] {
        assert_eq!(fixture.request(OldWays::Open, reboot), Ok(()));
        assert_eq!(fixture.starts(), starts);
    }
}

#[test]
fn the_power_daemon_is_asked_with_and_without_root() {
    let fixture = Fixture::new();
    fs::write(fixture.dir.join("contract"), "").unwrap();
    // Without a daemon it is an error, and no program is tried instead.
    for old_ways in [OldWays::Open, OldWays::Closed] {
        assert!(fixture.request(old_ways, false).is_err());
    }
    let listener = UnixListener::bind(fixture.dir.join("power.sock")).unwrap();
    let daemon = thread::spawn(move || {
        let mut asked = Vec::new();
        for _ in 0..2 {
            let (client, _) = listener.accept().unwrap();
            let mut client = BufReader::new(client);
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            asked.push(serde_json::from_str::<Value>(&line).unwrap());
            let _ = client.get_mut().write_all(b"{\"ok\":true,\"result\":{}}\n");
        }
        asked
    });
    assert_eq!(fixture.request(OldWays::Open, false), Ok(()));
    assert_eq!(fixture.request(OldWays::Closed, true), Ok(()));
    let asked = daemon.join().unwrap();
    let expected = |action| json!({"action": action, "reason": "user"});
    assert_eq!(asked, [expected("poweroff"), expected("reboot")]);
    assert_eq!(fixture.starts(), 0);
}
