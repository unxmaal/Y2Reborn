//! What the platform is told by request, against a socket served by the test.
use super::*;
use std::{
    io::Write,
    os::unix::net::UnixListener,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
    thread,
    time::Instant,
};

/// Longer than anything here takes, on a busy machine too.
const LONG: Duration = Duration::from_secs(30);
const DONE: &str = "{\"exit\":null,\"failure\":null}\n";

fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !holds() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// The platform's folder with its socket; what was asked, and when.
struct Fixture {
    run: PathBuf,
    asked: Arc<Mutex<Vec<(Value, Instant)>>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.run);
    }
}

impl Fixture {
    fn new() -> Fixture {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let run = std::env::temp_dir().join(format!("reborn-tell-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&run);
        fs::create_dir_all(&run).unwrap();
        Fixture {
            run,
            asked: Arc::default(),
        }
    }

    /// `answer` gets the request and how many came before it. None keeps the connection.
    fn serves(
        self,
        answer: impl Fn(&Value, usize) -> Option<String> + Send + Sync + 'static,
    ) -> Fixture {
        let listener = UnixListener::bind(self.run.join("request.sock")).unwrap();
        let (asked, answer) = (self.asked.clone(), Arc::new(answer));
        thread::spawn(move || {
            for client in listener.incoming() {
                let (mut client, asked, answer) = (client.unwrap(), asked.clone(), answer.clone());
                thread::spawn(move || {
                    let mut line = Vec::new();
                    let mut byte = [0];
                    while client.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'\n' {
                        line.push(byte[0]);
                    }
                    let request: Value = serde_json::from_slice(&line).unwrap();
                    let before = {
                        let mut asked = asked.lock().unwrap();
                        asked.push((request.clone(), Instant::now()));
                        asked.len() - 1
                    };
                    match answer(&request, before) {
                        Some(text) => drop(client.write_all(text.as_bytes())),
                        None => drop(client.read(&mut byte)),
                    }
                });
            }
        });
        self
    }

    fn socket(&self) -> String {
        self.run.join("request.sock").to_str().unwrap().to_owned()
    }

    fn teller(&self) -> Teller {
        Teller::start(self.socket(), self.run.clone()).unwrap()
    }

    fn asked(&self) -> Vec<Value> {
        let asked = self.asked.lock().unwrap();
        asked.iter().map(|(request, _)| request.clone()).collect()
    }

    fn file(&self, name: &str) -> Option<Value> {
        serde_json::from_slice(&fs::read(self.run.join(name)).ok()?).ok()
    }

    fn first_picture_is_in_its_file(&self) {
        until("the file", || self.file("application-ready.json").is_some());
        let ready = self.file("application-ready.json").unwrap();
        assert_eq!(ready["pid"], std::process::id());
        assert_eq!(
            (&ready["schema"], &ready["first_frame"]),
            (&json!(1), &json!(true))
        );
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        assert_eq!(ready["boot_id"], boot.trim());
        assert!(ready["start_ticks"].as_u64().is_some_and(|ticks| ticks > 0));
    }
}

fn awake(reason: &str, output: &str) -> Value {
    json!({"op": "awake", "reason": reason, "output": output})
}

#[test]
fn the_awake_reason_is_sent() {
    let fixture = Fixture::new().serves(|_, _| Some(DONE.into()));
    let teller = fixture.teller();
    teller
        .awake(AwakeReason::HeadsetPause, "bluetooth")
        .unwrap();
    until("the reason", || {
        fixture.asked() == [awake("headset_pause", "bluetooth")]
    });
    // The next one goes too, and each only once.
    teller.awake(AwakeReason::Playing, "wired").unwrap();
    until("the next reason", || fixture.asked().len() == 2);
    thread::sleep(Duration::from_millis(1500));
    let both = [
        awake("headset_pause", "bluetooth"),
        awake("playing", "wired"),
    ];
    assert_eq!(fixture.asked(), both);
    assert_eq!(fixture.file("awake.json"), None, "the file was written");
}

#[test]
fn the_player_does_not_write_the_awake_reason_itself() {
    if Path::new(RUN).exists() {
        return;
    }
    // Without the folder a write fails, and only the worker sees that.
    let told = crate::power::publish_awake(AwakeReason::Playing, "wired");
    assert!(told.is_ok(), "{told:?}");
}

#[test]
fn the_first_picture_is_reported_without_a_pid() {
    let fixture = Fixture::new().serves(|_, _| Some(DONE.into()));
    fixture.teller().ready().unwrap();
    until("the first picture", || !fixture.asked().is_empty());
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(fixture.asked(), [json!({"op": "ready"})]);
    let file = fixture.file("application-ready.json");
    assert_eq!(file, None, "the file was written");
}

#[test]
fn a_refused_first_picture_is_asked_again_until_it_is_taken() {
    let fixture = Fixture::new().serves(|_, before| {
        let refusals = ["not_yet", "busy", "not_written"];
        Some(match refusals.get(before) {
            Some(why) => format!("{{\"exit\":null,\"failure\":\"{why}\"}}\n"),
            None => DONE.into(),
        })
    });
    fixture.teller().ready().unwrap();
    until("the fourth try", || fixture.asked().len() == 4);
    thread::sleep(Duration::from_secs(2));
    assert_eq!(fixture.asked(), vec![json!({"op": "ready"}); 4]);
    let times: Vec<Instant> = fixture.asked.lock().unwrap().iter().map(|a| a.1).collect();
    for (pair, least) in times.windows(2).zip([1, 2, 4]) {
        let gap = pair[1] - pair[0];
        assert!(gap >= Duration::from_secs(least), "{gap:?}");
    }
    assert_eq!(fixture.file("application-ready.json"), None);
    let pauses = std::iter::successors(Some(PAUSE), |pause| Some(longer(*pause)));
    let seconds: Vec<u64> = pauses.take(6).map(|pause| pause.as_secs()).collect();
    assert_eq!(seconds, [1, 2, 4, 8, 10, 10]);
}

#[test]
fn a_reason_goes_between_two_tries_of_the_first_picture() {
    let fixture = Fixture::new().serves(|request, _| {
        let refused = request["op"] == "ready";
        Some(if refused {
            "{\"exit\":null,\"failure\":\"not_yet\"}\n".into()
        } else {
            DONE.into()
        })
    });
    let teller = fixture.teller();
    teller.ready().unwrap();
    until("three tries", || fixture.asked().len() == 3);
    teller.awake(AwakeReason::ScreenOn, "wired").unwrap();
    until("the reason", || fixture.asked().len() == 4);
    assert_eq!(fixture.asked()[3], awake("screen_on", "wired"));
}

#[test]
fn on_any_failed_connection_the_file_is_written_as_before() {
    // No socket, one nobody listens at, and a service that ends before its answer.
    let gone = Fixture::new();
    drop(UnixListener::bind(gone.socket()).unwrap());
    let ends = Fixture::new().serves(|_, _| Some(String::new()));
    for (what, fixture) in [("missing", Fixture::new()), ("gone", gone), ("ends", ends)] {
        let teller = fixture.teller();
        teller.ready().unwrap();
        teller.awake(AwakeReason::RetryWait, "speaker").unwrap();
        fixture.first_picture_is_in_its_file();
        until(what, || fixture.file("awake.json").is_some());
        let expected = json!({"reason": "retry_wait", "output": "speaker"});
        assert_eq!(fixture.file("awake.json"), Some(expected), "{what}");
    }
}

#[test]
fn a_first_picture_neither_taken_nor_written_is_tried_again() {
    // A file in the folder's place: as for a player that may not write there.
    let fixture = Fixture::new();
    let run = fixture.run.join("run");
    fs::write(&run, "").unwrap();
    let teller = Teller::start(fixture.socket(), run.clone()).unwrap();
    teller.ready().unwrap();
    thread::sleep(Duration::from_millis(500));
    // The service is back.
    let fixture = fixture.serves(|_, _| Some(DONE.into()));
    until("the first picture", || !fixture.asked().is_empty());
    assert_eq!(fixture.asked(), [json!({"op": "ready"})]);
    assert!(run.is_file());
}

#[test]
fn neither_waits_on_the_drawing_thread() {
    let fixture = Fixture::new().serves(|_, _| None);
    let teller = fixture.teller();
    let started = Instant::now();
    teller.ready().unwrap();
    for _ in 0..50 {
        teller.awake(AwakeReason::Playing, "wired").unwrap();
        teller.awake(AwakeReason::ScreenOn, "wired").unwrap();
    }
    let taken = started.elapsed();
    assert!(taken < Duration::from_secs(1), "{taken:?}");
    until("a request", || !fixture.asked().is_empty());
    assert_eq!(fixture.file("application-ready.json"), None);
    assert_eq!(fixture.file("awake.json"), None);
    // Such a service does not cost the first picture either.
    fixture.first_picture_is_in_its_file();
    until("the reason", || fixture.file("awake.json").is_some());
}

#[test]
fn only_the_latest_awake_reason_is_kept_for_sending() {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    let fixture = Fixture::new().serves(move |_, _| {
        until("go", || held.load(Ordering::SeqCst));
        Some(DONE.into())
    });
    let teller = fixture.teller();
    teller.awake(AwakeReason::ScreenOn, "wired").unwrap();
    until("the first", || fixture.asked().len() == 1);
    teller.awake(AwakeReason::Playing, "wired").unwrap();
    teller.awake(AwakeReason::Busy, "wired").unwrap();
    teller
        .awake(AwakeReason::RecentActivity, "speaker")
        .unwrap();
    go.store(true, Ordering::SeqCst);
    until("the last", || fixture.asked().len() == 2);
    thread::sleep(Duration::from_millis(300));
    let two = [
        awake("screen_on", "wired"),
        awake("recent_activity", "speaker"),
    ];
    assert_eq!(fixture.asked(), two);
}

#[test]
fn the_worker_sleeps_when_it_has_nothing_to_send() {
    let fixture = Fixture::new().serves(|_, _| Some(DONE.into()));
    let news = Arc::<News>::default();
    let (tx, rx) = std::sync::mpsc::channel();
    let (worker, socket, run) = (news.clone(), fixture.socket(), fixture.run.clone());
    thread::spawn(move || {
        tx.send(fs::read_link("/proc/thread-self").unwrap())
            .unwrap();
        work(&worker, &socket, &run)
    });
    let status = Path::new("/proc").join(rx.recv().unwrap()).join("status");
    let waits = || {
        let text = fs::read_to_string(&status).unwrap_or_default();
        let line = text.lines().find(|line| line.starts_with("voluntary"));
        line.map(str::to_owned)
    };
    let teller = Teller { news };
    teller.ready().unwrap();
    teller.awake(AwakeReason::Playing, "wired").unwrap();
    until("both", || fixture.asked().len() == 2);
    thread::sleep(Duration::from_millis(500));
    let before = waits();
    assert!(before.is_some(), "the worker ended");
    thread::sleep(Duration::from_secs(3));
    assert_eq!(waits(), before);
}
