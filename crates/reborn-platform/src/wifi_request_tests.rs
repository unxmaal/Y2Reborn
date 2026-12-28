//! The player's Wi-Fi against a platform socket served by the test. The supplicant's own socket
//! is there too, and says whether anybody asked it.
use super::*;
use reborn_core::platform::WifiProblem;
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize},
        Arc, Mutex,
    },
};
use y2p_contract::wifi::{Name, Password, Request};

/// Longer than anything here takes, on a busy machine too.
const LONG: Duration = Duration::from_secs(20);
const SECRET: &str = "made-up-secret";
const FOUND: &str = "bssid / frequency / signal level / flags / ssid\na\t2412\t-50\t[ESS]\tHome\n";
const SAVED: &str = "network id / ssid / bssid / flags\n0\tCafe\tany\t\n";
const CONNECTED: &str = "<3>CTRL-EVENT-CONNECTED - Connection to a completed [id=3 id_str=]";

fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !holds() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// What the service does with a request.
#[derive(Clone)]
enum Does {
    Says(String),
    Fails(&'static str),
    /// This line, as it is.
    Sends(String),
    /// Says OK and closes.
    SaysLast,
    /// Closes without an answer.
    Closes,
    /// Keeps the connection and says nothing.
    Holds,
}

fn usual(request: &Request) -> Does {
    let text = match request {
        Request::Ping => "PONG\n",
        Request::Status => "wpa_state=DISCONNECTED\n",
        Request::ScanResults => FOUND,
        Request::ListNetworks => SAVED,
        Request::NetworkName { .. } => "\"Cafe\"\n",
        Request::AddNetwork => "3\n",
        _ => "OK\n",
    };
    Does::Says(text.into())
}

type Script = Arc<Mutex<Box<dyn Fn(&Request) -> Does + Send>>>;

struct Fixture {
    root: PathBuf,
    paths: Paths,
    supplicant: UnixDatagram,
    script: Script,
    asked: Arc<Mutex<Vec<Request>>>,
    /// The other ends of the connections that watch.
    watches: Arc<Mutex<Vec<UnixStream>>>,
    connections: Arc<AtomicUsize>,
    open: Arc<AtomicUsize>,
    log: Observer,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// Wi-Fi is on; nothing listens for the player.
    fn new() -> Fixture {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("reborn-air-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = Paths {
            old_ways: OldWays::Open,
            socket: root.join("wifi.sock"),
            controls: root.join("wpa"),
            clients: root.join("clients"),
            rfkill: root.join("rfkill"),
            preference: root.join("enabled"),
        };
        let radio = paths.rfkill.join("radio");
        for folder in [&paths.controls, &paths.clients, &radio] {
            fs::create_dir_all(folder).unwrap();
        }
        for (name, value) in [("type", "wlan\n"), ("soft", "0\n"), ("hard", "0\n")] {
            fs::write(radio.join(name), value).unwrap();
        }
        let supplicant = UnixDatagram::bind(paths.controls.join("wlan0")).unwrap();
        supplicant.set_nonblocking(true).unwrap();
        Fixture {
            log: Observer::new(&root.join("logs")).unwrap(),
            root,
            paths,
            supplicant,
            script: Arc::new(Mutex::new(Box::new(usual))),
            asked: Arc::default(),
            watches: Arc::default(),
            connections: Arc::default(),
            open: Arc::default(),
        }
    }

    fn served() -> Fixture {
        let fixture = Fixture::new();
        fixture.listen();
        fixture
    }

    /// Nothing of the supplicant is to be seen, as for a player without root.
    fn unseen() -> Fixture {
        let fixture = Fixture::served();
        fs::remove_dir_all(&fixture.paths.controls).unwrap();
        fixture
    }

    fn does(&self, script: impl Fn(&Request) -> Does + Send + 'static) {
        *self.script.lock().unwrap() = Box::new(script);
    }

    fn listen(&self) {
        let listener = UnixListener::bind(&self.paths.socket).unwrap();
        let (script, asked) = (self.script.clone(), self.asked.clone());
        let (watches, open) = (self.watches.clone(), self.open.clone());
        let connections = self.connections.clone();
        thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                connections.fetch_add(1, Ordering::SeqCst);
                open.fetch_add(1, Ordering::SeqCst);
                let (script, asked) = (script.clone(), asked.clone());
                let (watches, open) = (watches.clone(), open.clone());
                thread::spawn(move || {
                    let end = client.try_clone().unwrap();
                    serve(client, &script, &asked, &watches);
                    // A program another test starts may still hold the connection open.
                    let _ = end.shutdown(std::net::Shutdown::Both);
                    drop(end);
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }

    fn asked(&self) -> Vec<Request> {
        self.asked.lock().unwrap().clone()
    }

    /// Everything but what the player looks at again and again.
    fn changes(&self) -> Vec<Request> {
        let looks = [
            Request::Ping,
            Request::Status,
            Request::ScanResults,
            Request::ListNetworks,
        ];
        let mut asked = self.asked();
        asked.retain(|request| !looks.contains(request));
        asked
    }

    fn event(&self, text: &str) {
        let line = json!({ "event": text });
        let mut watches = self.watches.lock().unwrap();
        writeln!(watches.last_mut().expect("nobody watches"), "{line}").unwrap();
    }

    /// Every connection that watches ends.
    fn end_watches(&self) {
        for watch in self.watches.lock().unwrap().drain(..) {
            watch.shutdown(std::net::Shutdown::Both).unwrap();
        }
    }

    fn supplicant_was_not_asked(&self) {
        let mut data = [0; 4096];
        if let Ok(n) = self.supplicant.recv(&mut data) {
            let command = String::from_utf8_lossy(&data[..n]).into_owned();
            panic!("the player opened the supplicant's socket: {command}");
        }
    }

    fn join(&self, password: &str) -> Result<PendingJoin, String> {
        PendingJoin::start(&self.paths, 1, "Home", Some(password), None, false)
    }
}

fn serve(
    mut client: UnixStream,
    script: &Script,
    asked: &Mutex<Vec<Request>>,
    watches: &Mutex<Vec<UnixStream>>,
) {
    let mut byte = [0];
    loop {
        let mut line = Vec::new();
        while client.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        if line.is_empty() {
            return;
        }
        let request: Request = serde_json::from_slice(&line).unwrap();
        let does = script.lock().unwrap()(&request);
        if request == Request::Watch && matches!(does, Does::Says(_)) {
            watches.lock().unwrap().push(client.try_clone().unwrap());
        }
        asked.lock().unwrap().push(request);
        let answer = match does {
            Does::Says(text) => json!({"ok": true, "text": text}).to_string(),
            Does::Fails(reason) => json!({"ok": false, "reason": reason}).to_string(),
            Does::Sends(line) => line,
            Does::SaysLast => {
                let _ = client.write_all(b"{\"ok\":true,\"text\":\"OK\\n\"}\n");
                return;
            }
            Does::Closes => return,
            Does::Holds => {
                let _ = client.read(&mut byte);
                return;
            }
        };
        let _ = writeln!(client, "{answer}");
    }
}

/// The worker with everything it told the player.
struct Worker {
    commands: SyncSender<Command>,
    told: Arc<Mutex<Vec<Status>>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    fn start(fixture: &Fixture) -> Worker {
        let (commands, received) = sync_channel(8);
        let (events, statuses) = sync_channel(2);
        let (log, paths) = (fixture.log.clone(), fixture.paths.clone());
        let thread = thread::spawn(move || run(log, received, events, paths));
        let told = Arc::new(Mutex::new(Vec::new()));
        let list = told.clone();
        thread::spawn(move || {
            for status in statuses {
                list.lock().unwrap().push(status);
            }
        });
        Worker {
            commands,
            told,
            thread: Some(thread),
        }
    }

    fn tells(&self, what: &str, holds: impl Fn(&Status) -> bool) {
        until(what, || self.told.lock().unwrap().iter().any(&holds));
    }

    fn ended(&self, outcome: JoinOutcome) {
        self.tells("the join's end", |s| {
            s.join.as_ref().is_some_and(|j| j.outcome == outcome)
        });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        let _ = self.thread.take().unwrap().join();
    }
}

fn connect(password: &str, hidden: bool) -> Command {
    Command::Connect {
        ssid: "Home".into(),
        password: password.into(),
        hidden,
    }
}

/// Each action with what it asks for.
fn actions() -> Vec<(&'static str, Command, Vec<Request>)> {
    let id = 3;
    let name = Name::try_from(b"Home".to_vec()).unwrap();
    let password = Password::try_from(SECRET.to_owned()).unwrap();
    let joined = |set: Vec<Request>| {
        let mut all = vec![
            Request::Watch,
            Request::AddNetwork,
            Request::SetName {
                id,
                name: name.clone(),
            },
        ];
        all.extend(set);
        all.extend([
            Request::Select { id },
            Request::NetworkName { id: 0 },
            Request::EnableAll,
            Request::Save,
        ]);
        all
    };
    let secret = Request::SetPassword { id, password };
    let chosen = vec![
        Request::Watch,
        Request::Select { id: 0 },
        Request::EnableAll,
        Request::Save,
    ];
    let forgotten = vec![Request::Remove { id: 0 }, Request::Save];
    let hidden = vec![Request::SetHidden { id }, secret.clone()];
    vec![
        ("scan", Command::Scan, vec![Request::Watch, Request::Scan]),
        (
            "open",
            connect("", false),
            joined(vec![Request::SetOpen { id }]),
        ),
        ("password", connect(SECRET, false), joined(vec![secret])),
        ("hidden", connect(SECRET, true), joined(hidden)),
        ("saved", Command::Saved(0), chosen),
        ("forget", Command::Forget(0), forgotten),
        ("disconnect", Command::Disconnect, vec![Request::Disconnect]),
    ]
}

/// The event that ends this action, if one does.
fn ending(name: &str) -> Option<&'static str> {
    match name {
        "scan" => Some("<3>CTRL-EVENT-SCAN-RESULTS "),
        "saved" => Some("<3>CTRL-EVENT-CONNECTED - Connection to a completed [id=0 id_str=]"),
        "forget" | "disconnect" => None,
        _ => Some(CONNECTED),
    }
}

fn is_done(name: &str, worker: &Worker) {
    match name {
        "scan" => worker.tells("the scan's end", |s| {
            s.scan == RadioScan::Complete { found: 1 } && s.networks[0].ssid == "Home"
        }),
        "forget" | "disconnect" => {}
        _ => worker.ended(JoinOutcome::Joined),
    }
}

#[test]
fn each_action_sends_its_requests() {
    for (name, command, expected) in actions() {
        let fixture = Fixture::served();
        let worker = Worker::start(&fixture);
        worker.commands.send(command).unwrap();
        if let Some(event) = ending(name) {
            until(name, || {
                fixture.supplicant_was_not_asked();
                let changes = fixture.changes();
                let last = changes.last();
                matches!(last, Some(Request::Scan | Request::Select { .. }))
            });
            fixture.event(event);
        }
        until(name, || {
            fixture.supplicant_was_not_asked();
            fixture.changes().len() >= expected.len()
        });
        is_done(name, &worker);
        drop(worker);
        assert_eq!(fixture.changes(), expected, "{name}");
        fixture.supplicant_was_not_asked();
    }
}

#[test]
fn without_the_socket_the_supplicant_is_asked_directly() {
    for (name, command, expected) in actions() {
        let fixture = Fixture::new();
        let global = UnixDatagram::bind(fixture.paths.controls.join("global")).unwrap();
        global.set_nonblocking(true).unwrap();
        let sockets = [fixture.supplicant.try_clone().unwrap(), global];
        let sent = Arc::new(Mutex::new(Vec::<String>::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (list, stopped) = (sent.clone(), stop.clone());
        let supplicant = thread::spawn(move || {
            let mut watching = None;
            while !stopped.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(2));
                for socket in &sockets {
                    let mut data = [0; 4096];
                    let Ok((n, from)) = socket.recv_from(&mut data) else {
                        continue;
                    };
                    let from = from.as_pathname().unwrap().to_owned();
                    let command = String::from_utf8(data[..n].to_vec()).unwrap();
                    let answer = match command.as_str() {
                        "PING" => "PONG\n",
                        "STATUS" => "wpa_state=DISCONNECTED\n",
                        "SCAN_RESULTS" => FOUND,
                        "LIST_NETWORKS" => SAVED,
                        "GET_NETWORK 0 ssid" => "\"Cafe\"\n",
                        "ADD_NETWORK" => "3\n",
                        _ => "OK\n",
                    };
                    let _ = socket.send_to(answer.as_bytes(), &from);
                    if command == "ATTACH" {
                        watching = Some(from);
                    } else if command == "SCAN" || command.starts_with("SELECT_NETWORK") {
                        let event = ending(name).unwrap();
                        let to = watching.as_ref().unwrap();
                        socket.send_to(event.as_bytes(), to).unwrap();
                    }
                    list.lock().unwrap().push(command);
                }
            }
        });
        // Saving is allowed first only when it was refused.
        let expected: Vec<String> = expected
            .iter()
            .flat_map(|request| match request {
                Request::Save => vec!["SAVE_CONFIG".into()],
                other => other.commands(),
            })
            .collect();
        let changes = || {
            let looks = ["PING", "STATUS", "SCAN_RESULTS", "LIST_NETWORKS", "DETACH"];
            let mut sent = sent.lock().unwrap().clone();
            sent.retain(|command| !looks.contains(&command.as_str()));
            sent
        };
        let worker = Worker::start(&fixture);
        worker.commands.send(command).unwrap();
        until(name, || changes().len() >= expected.len());
        is_done(name, &worker);
        drop(worker);
        stop.store(true, Ordering::SeqCst);
        supplicant.join().unwrap();
        assert_eq!(changes(), expected, "{name}");
    }
}

#[test]
fn a_wrong_password_is_told_as_before() {
    let fixture = Fixture::served();
    let worker = Worker::start(&fixture);
    worker.commands.send(connect(SECRET, false)).unwrap();
    until("the choice", || {
        fixture.supplicant_was_not_asked();
        fixture.asked().contains(&Request::Select { id: 3 })
    });
    fixture.event("<3>Authentication with aa:bb:cc:dd:ee:ff timed out.");
    fixture.event("<3>CTRL-EVENT-DISCONNECTED bssid=a reason=3 locally_generated=1");
    fixture.event("<3>CTRL-EVENT-SSID-TEMP-DISABLED id=3 ssid=\"Home\" reason=WRONG_KEY");
    worker.ended(JoinOutcome::WrongPassword);
    drop(worker);
    // It is not kept, and the others may connect again.
    let changes = fixture.changes();
    let end = [Request::Remove { id: 3 }, Request::EnableAll];
    assert_eq!(changes[changes.len() - 2..], end);
    assert!(!changes.contains(&Request::Save));
    fixture.supplicant_was_not_asked();
}

#[test]
fn events_come_from_the_watch_connection() {
    let fixture = Fixture::served();
    // One comes together with the answer.
    fixture.does(|request| match request {
        Request::Watch => {
            let event = json!({"event": "<3>CTRL-EVENT-SCAN-RESULTS "});
            Does::Sends(format!("{}\n{event}", json!({"ok": true, "text": "OK\n"})))
        }
        other => usual(other),
    });
    let (mut scan, mut state) = (Scan::new(1, Instant::now()), Status::default());
    let mut step = || scan.step(&fixture.paths, &mut state, Instant::now());
    let begun = step();
    fixture.supplicant_was_not_asked();
    begun.unwrap();
    step().unwrap();
    assert_eq!(state.scan, RadioScan::Complete { found: 1 });
    // It is a connection of its own, on which nothing else is asked.
    assert_eq!(fixture.asked()[..2], [Request::Watch, Request::Scan]);
    assert_eq!(fixture.connections.load(Ordering::SeqCst), 3);

    // An event in two parts, and one that is no event at all.
    fixture.does(usual);
    let mut join = fixture.join(SECRET).unwrap();
    let mut watch = fixture.watches.lock().unwrap().pop().unwrap();
    let line = format!("nonsense\n{}\n", json!({ "event": CONNECTED }));
    let (first, second) = line.split_at(40);
    watch.write_all(first.as_bytes()).unwrap();
    assert_eq!(join.step(&fixture.paths, Instant::now()), None);
    watch.write_all(second.as_bytes()).unwrap();
    let outcome = join.step(&fixture.paths, Instant::now());
    assert_eq!(outcome, Some(JoinOutcome::Joined));
}

#[test]
fn a_refused_request_is_not_sent_the_other_way() {
    let ways = [
        Does::Fails("rejected"),
        Does::Fails("busy"),
        Does::Fails("invalid_request"),
        Does::Fails("too_many_networks"),
        Does::Fails("timeout"),
        Does::Fails("unavailable"),
        Does::Fails("no_interface"),
        Does::Fails("a reason of a later platform"),
        Does::Sends("nonsense".into()),
        Does::Closes,
    ];
    for does in ways {
        let fixture = Fixture::served();
        let refused = does.clone();
        fixture.does(move |request| match request {
            Request::AddNetwork | Request::Disconnect | Request::Status => refused.clone(),
            other => usual(other),
        });
        assert!(fixture.join(SECRET).is_err());
        assert!(
            status_at(&fixture.paths).error.is_some() || {
                matches!(does, Does::Fails("no_interface"))
            }
        );
        let worker = Worker::start(&fixture);
        worker.commands.send(Command::Disconnect).unwrap();
        until("the request", || {
            fixture.supplicant_was_not_asked();
            fixture.asked().contains(&Request::Disconnect)
        });
        worker.tells("the refusal", |s| s.error.is_some());
        drop(worker);
        fixture.supplicant_was_not_asked();
        let times = |request| fixture.asked().iter().filter(|r| **r == request).count();
        assert_eq!(times(Request::AddNetwork), 1);
        assert_eq!(times(Request::Disconnect), 1);
    }
}

#[test]
fn wifi_switched_off_reads_as_off_and_not_as_unavailable() {
    let fixture = Fixture::unseen();
    fs::write(fixture.paths.rfkill.join("radio/soft"), "1\n").unwrap();
    // Without an interface: the driver takes it away.
    fixture.does(|request| match request {
        Request::Ping => usual(request),
        _ => Does::Fails("no_interface"),
    });
    let status = status_at(&fixture.paths);
    assert_eq!(status.state, "OFF");
    assert!(status.available && !status.enabled && status.error.is_none());
    assert_eq!(fixture.asked(), [Request::Ping]);
    assert!(service_answers(&fixture.paths));
    // A supplicant that does not run is still told apart.
    fixture.does(|_| Does::Fails("unavailable"));
    let status = status_at(&fixture.paths);
    assert_eq!((status.available, &*status.state), (false, "unavailable"));
    assert!(!service_answers(&fixture.paths));
}

#[test]
fn no_interface_reads_as_starting() {
    let fixture = Fixture::unseen();
    fixture.does(|request| match request {
        Request::Ping => usual(request),
        _ => Does::Fails("no_interface"),
    });
    let status = status_at(&fixture.paths);
    assert_eq!(status.state, "STARTING");
    assert!(status.available && status.enabled && status.error.is_none());
    assert_eq!(problem(&status), None);
    let (mut scan, mut state) = (Scan::new(1, Instant::now()), Status::default());
    scan.step(&fixture.paths, &mut state, Instant::now())
        .unwrap();
    assert!(!fixture.asked().contains(&Request::Scan));
    // Not for ever, and with today's text.
    let late = Instant::now() + Duration::from_secs(16);
    let end = scan.step(&fixture.paths, &mut state, late);
    assert_eq!(end.unwrap_err(), "Wi-Fi startup timed out");
}

/// The supplicant refuses a scan while its own runs or a join is under way.
#[test]
fn a_refused_scan_waits_for_the_running_one_or_asks_again() {
    let refusing = || {
        let fixture = Fixture::served();
        fixture.does(|request| match request {
            Request::Scan => Does::Fails("rejected"),
            other => usual(other),
        });
        fixture
    };
    let second = |n| Duration::from_secs(n);
    let now = Instant::now();
    let begun = |fixture: &Fixture| {
        let (mut scan, mut state) = (Scan::new(1, now), Status::default());
        scan.step(&fixture.paths, &mut state, now).unwrap();
        assert_eq!(state.scan, RadioScan::Scanning);
        (scan, state)
    };
    let scans = |fixture: &Fixture| {
        let asked = fixture.asked();
        asked.iter().filter(|r| **r == Request::Scan).count()
    };

    let fixture = refusing();
    let (mut scan, mut state) = begun(&fixture);
    fixture.event("<3>CTRL-EVENT-SCAN-RESULTS ");
    scan.step(&fixture.paths, &mut state, now).unwrap();
    assert_eq!(state.scan, RadioScan::Complete { found: 1 });
    assert_eq!(scans(&fixture), 1, "the running one brought the list");

    let fixture = refusing();
    let (mut scan, mut state) = begun(&fixture);
    fixture.event("<3>CTRL-EVENT-SCAN-FAILED ret=-16");
    scan.step(&fixture.paths, &mut state, now + second(1))
        .unwrap();
    assert_eq!(scans(&fixture), 1, "not at every pass");
    fixture.does(usual);
    scan.step(&fixture.paths, &mut state, now + second(2))
        .unwrap();
    scan.step(&fixture.paths, &mut state, now + second(9))
        .unwrap();
    assert_eq!(scans(&fixture), 2, "asked until it is taken");
    fixture.event("<3>CTRL-EVENT-SCAN-RESULTS ");
    scan.step(&fixture.paths, &mut state, now + second(9))
        .unwrap();
    assert_eq!(state.scan, RadioScan::Complete { found: 1 });

    let fixture = refusing();
    let (mut scan, mut state) = begun(&fixture);
    let end = scan.step(&fixture.paths, &mut state, now + second(15));
    assert_eq!(end.unwrap_err(), "Wi-Fi is busy; try again");
}

#[test]
fn a_scan_waits_through_a_restart() {
    let fixture = Fixture::unseen();
    let now = Instant::now();
    let (mut scan, mut state) = (Scan::new(1, now), Status::default());
    state.scan = RadioScan::Starting;
    // The interface is gone, the new supplicant is not there yet, the service itself ends.
    for does in [
        Does::Fails("no_interface"),
        Does::Fails("unavailable"),
        Does::Closes,
    ] {
        fixture.does(move |_| does.clone());
        scan.step(&fixture.paths, &mut state, now).unwrap();
        assert_eq!(state.scan, RadioScan::Starting);
    }
    fixture.does(usual);
    scan.step(&fixture.paths, &mut state, now).unwrap();
    assert_eq!(state.scan, RadioScan::Scanning);
    // Another restart, with the scan under way: its result would never be told.
    let scans = || {
        let asked = fixture.asked();
        asked.iter().filter(|r| **r == Request::Scan).count()
    };
    assert_eq!(scans(), 1);
    fixture.end_watches();
    scan.step(&fixture.paths, &mut state, now).unwrap();
    scan.step(&fixture.paths, &mut state, now).unwrap();
    assert_eq!(scans(), 2);
    fixture.event("<3>CTRL-EVENT-SCAN-RESULTS ");
    scan.step(&fixture.paths, &mut state, now).unwrap();
    assert_eq!(state.scan, RadioScan::Complete { found: 1 });

    // One that never lasts is not asked again and again.
    let (mut scan, mut state) = (Scan::new(2, now), Status::default());
    for _ in 0..8 {
        scan.step(&fixture.paths, &mut state, now).unwrap();
        fixture.end_watches();
    }
    assert_eq!(scans(), 4);
    let late = now + Duration::from_secs(16);
    let end = scan.step(&fixture.paths, &mut state, late);
    assert_eq!(end.unwrap_err(), "Wi-Fi scan timed out");
}

#[test]
fn the_end_of_the_watch_only_means_no_more_events() {
    let fixture = Fixture::served();
    let connected = Arc::new(AtomicBool::new(false));
    let state = connected.clone();
    fixture.does(move |request| match request {
        Request::Status if state.load(Ordering::SeqCst) => {
            Does::Says("wpa_state=COMPLETED\nid=3\nssid=Home\n".into())
        }
        other => usual(other),
    });
    let join = fixture.join(SECRET);
    fixture.supplicant_was_not_asked();
    let mut join = join.unwrap();
    fixture.end_watches();
    let start = Instant::now();
    let looks = || {
        let asked = fixture.asked();
        asked.iter().filter(|r| **r == Request::Status).count()
    };
    let before = looks();
    for tenth in 11..=30 {
        let now = start + Duration::from_millis(tenth * 100);
        assert_eq!(join.step(&fixture.paths, now), None);
    }
    // Once a second, and nobody watches again.
    assert_eq!(looks() - before, 2);
    connected.store(true, Ordering::SeqCst);
    let now = start + Duration::from_secs(4);
    let outcome = join.step(&fixture.paths, now);
    assert_eq!(outcome, Some(JoinOutcome::Joined));
    let asked = fixture.asked();
    assert_eq!(asked.iter().filter(|r| **r == Request::Watch).count(), 1);
}

#[test]
fn the_password_is_in_no_log() {
    // The service repeats it wherever it can.
    let repeated = [
        json!({"ok": false, "reason": SECRET}).to_string(),
        json!({"ok": false, "reason": "rejected", "text": SECRET}).to_string(),
        json!({"ok": SECRET}).to_string(),
        format!("psk {SECRET}"),
        json!({"ok": true, "text": SECRET}).to_string(),
    ];
    for line in repeated {
        let fixture = Fixture::served();
        let taken = line.starts_with("{\"ok\":true");
        fixture.does(move |request| match request {
            Request::SetPassword { .. } => Does::Sends(line.clone()),
            Request::Save => Does::Sends(json!({"ok": false, "reason": SECRET}).to_string()),
            other => usual(other),
        });
        let worker = Worker::start(&fixture);
        worker.commands.send(connect(SECRET, false)).unwrap();
        until("the password", || {
            fixture.supplicant_was_not_asked();
            let asked = fixture.asked();
            asked
                .iter()
                .any(|r| matches!(r, Request::SetPassword { .. }))
        });
        if taken {
            until("the choice", || {
                fixture.asked().contains(&Request::Select { id: 3 })
            });
            fixture.event(&format!("<3>CTRL-EVENT-PASSWORD-CHANGED {SECRET}"));
            fixture.event(CONNECTED);
            worker.tells("a network that is not kept", |s| {
                s.join.as_ref().is_some_and(|j| j.unsaved)
            });
        } else {
            worker.tells("the refusal", |s| s.error.is_some());
        }
        let told = worker.told.clone();
        drop(worker);
        for status in told.lock().unwrap().iter() {
            assert!(!format!("{status:?}").contains(SECRET), "{status:?}");
        }
        let events = serde_json::to_string(&fixture.log.events(1000, None, None, None)).unwrap();
        assert!(events.contains("\"connect\""), "nothing was logged");
        assert!(!events.contains(SECRET), "{events}");
        assert!(!is_below(&fixture.root, SECRET.as_bytes()));
        assert!(!format!("{:?}", fixture.asked()).contains(SECRET));
    }
}

/// Whether any file in this folder has these bytes.
fn is_below(folder: &Path, bytes: &[u8]) -> bool {
    fs::read_dir(folder).unwrap().flatten().any(|entry| {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            return is_below(&entry.path(), bytes);
        }
        let data = fs::read(entry.path()).unwrap_or_default();
        data.windows(bytes.len()).any(|part| part == bytes)
    })
}

/// What the page says for each way of failing. None of it may be "wrong password" or
/// "no network address": nobody looked at either.
#[test]
fn each_way_of_failing_is_told_as_what_it_is() {
    let gone = (false, "unavailable", Some("Wi-Fi service unavailable"));
    let error = |text| (true, "ERROR", Some(text));
    let rejected = error("wpa_supplicant rejected operation");
    for (does, expected) in [
        (Does::Fails("no_interface"), (true, "STARTING", None)),
        (Does::Fails("rejected"), rejected),
        (Does::Fails("a reason of a later platform"), rejected),
        (
            Does::Fails("invalid_request"),
            error("invalid control request"),
        ),
        (
            Does::Fails("timeout"),
            error("wpa_supplicant did not answer in time"),
        ),
        (
            Does::Fails("unavailable"),
            error("wpa_supplicant is not reachable"),
        ),
        (
            Does::Fails("too_many_networks"),
            error("too many saved networks"),
        ),
        (Does::Fails("busy"), gone),
        (Does::Sends("nonsense".into()), gone),
        (Does::Closes, gone),
        (Does::Holds, gone),
    ] {
        let fixture = Fixture::served();
        let answer = does.clone();
        fixture.does(move |request| match request {
            Request::Status => answer.clone(),
            other => usual(other),
        });
        let start = Instant::now();
        let status = status_at(&fixture.paths);
        fixture.supplicant_was_not_asked();
        let read = (status.available, &*status.state, status.error.as_deref());
        assert_eq!(read, expected);
        let shown = status.error.as_ref().map(|_| WifiProblem::Other);
        assert_eq!(problem(&status), shown);
        // One request may be two commands of 2 s each.
        if matches!(does, Does::Holds) {
            assert!(start.elapsed() >= Duration::from_secs(6));
        }
    }
}

#[test]
fn a_network_that_was_not_finished_is_removed_on_a_new_connection() {
    // The service ends a connection on which the supplicant did not answer.
    let fixture = Fixture::served();
    fixture.does(|request| match request {
        Request::SetPassword { .. } => Does::Fails("timeout"),
        other => usual(other),
    });
    let error = fixture.join(SECRET).err().unwrap();
    fixture.supplicant_was_not_asked();
    assert_eq!(error, "wpa_supplicant did not answer in time");
    assert_eq!(fixture.asked().last(), Some(&Request::Remove { id: 3 }));
    // The one that asked, the watch, and the new one.
    assert_eq!(fixture.connections.load(Ordering::SeqCst), 3);
}

#[test]
fn a_connection_the_service_closed_is_opened_again() {
    let fixture = Fixture::served();
    let control = Control::at(&fixture.paths).unwrap();
    // As after 10 s without a request, and as one that ended before it had answered.
    for does in [Does::SaysLast, Does::Closes] {
        let ends = does.clone();
        fixture.does(move |_| ends.clone());
        let first = save(&control);
        fixture.supplicant_was_not_asked();
        assert_eq!(first.is_ok(), matches!(does, Does::SaysLast));
        until("the end", || fixture.open.load(Ordering::SeqCst) == 0);
        fixture.does(usual);
        save(&control).unwrap();
    }
    // The one without an answer may have been done: it was not sent again.
    assert_eq!(fixture.asked(), [const { Request::Save }; 4]);
}

#[test]
fn a_dead_socket_leaves_the_supplicant_to_the_player() {
    let fixture = Fixture::new();
    drop(UnixListener::bind(&fixture.paths.socket).unwrap());
    // A program another test starts holds the listener for a moment.
    until("nobody listens", || {
        UnixStream::connect(&fixture.paths.socket).is_err()
    });
    let start = Instant::now();
    let control = Control::at(&fixture.paths).unwrap();
    // A restart was waited for first.
    assert!(start.elapsed() >= Duration::from_secs(3));
    // The made-up supplicant does not answer, but it was asked.
    assert!(save(&control).is_err());
    let mut data = [0; 64];
    let n = fixture.supplicant.recv(&mut data).unwrap();
    assert_eq!(&data[..n], b"SAVE_CONFIG");
}

#[test]
fn a_player_nobody_uses_asks_no_more_often_than_before() {
    for on in [true, false] {
        let fixture = Fixture::served();
        let soft = if on { "0\n" } else { "1\n" };
        fs::write(fixture.paths.rfkill.join("radio/soft"), soft).unwrap();
        let worker = Worker::start(&fixture);
        until("the first look", || {
            fixture.supplicant_was_not_asked();
            fixture.asked().contains(&Request::Ping)
        });
        until("rest", || fixture.open.load(Ordering::SeqCst) == 0);
        thread::sleep(Duration::from_millis(6500));
        until("rest", || fixture.open.load(Ordering::SeqCst) == 0);
        drop(worker);
        let asked = fixture.asked();
        let times = |request| asked.iter().filter(|r| **r == request).count();
        // Every 3 s, both questions on one connection, which is not kept.
        let looks = times(Request::Ping);
        assert!((2..=3).contains(&looks), "{looks}");
        assert_eq!(fixture.connections.load(Ordering::SeqCst), looks);
        assert_eq!(times(Request::Status), if on { looks } else { 0 });
        assert_eq!(times(Request::Watch), 0);
    }
}

/// A player without root, with the supplicant's sockets to be seen all the same.
fn without_root() -> (Fixture, UnixDatagram) {
    let mut fixture = Fixture::new();
    fixture.paths.old_ways = OldWays::Closed;
    let global = UnixDatagram::bind(fixture.paths.controls.join("global")).unwrap();
    global.set_nonblocking(true).unwrap();
    fs::write(&fixture.paths.preference, "0\n").unwrap();
    (fixture, global)
}

#[test]
fn without_root_the_supplicant_and_rfkill_are_never_touched() {
    let (fixture, global) = without_root();
    let soft = fixture.paths.rfkill.join("radio/soft");
    let untouched = || {
        fixture.supplicant_was_not_asked();
        assert!(global.recv(&mut [0; 64]).is_err(), "the global socket");
        assert_eq!(fs::read_to_string(&soft).unwrap(), "0\n");
        let kept = fs::read_to_string(&fixture.paths.preference);
        assert_eq!(kept.unwrap(), "0\n");
        let made = fs::read_dir(&fixture.paths.clients).unwrap().count();
        assert_eq!(made, 0, "a socket of the player's own");
    };
    // The switch, and the restart of a join that found nothing.
    for result in [
        fixture.paths.radio(false, true),
        fixture.paths.radio(true, true),
        fixture.paths.restart(),
    ] {
        untouched();
        assert!(result.is_err());
    }
    assert!(Control::at(&fixture.paths).is_err());
    untouched();
    // It reads as a service that is not there yet, and not as a failed network.
    let status = status_at(&fixture.paths);
    untouched();
    assert_eq!((status.available, &*status.state), (false, "unavailable"));
    assert!(!service_answers(&fixture.paths));
    let (mut scan, mut state) = (Scan::new(1, Instant::now()), Status::default());
    scan.step(&fixture.paths, &mut state, Instant::now())
        .unwrap();
    assert!(fixture.join(SECRET).is_err());
    untouched();
    for (name, command, _) in actions() {
        let worker = Worker::start(&fixture);
        worker.commands.send(command).unwrap();
        worker.tells(name, |s| s.error.is_some());
        drop(worker);
        untouched();
    }
}

#[test]
fn without_root_the_service_is_asked_as_with_it() {
    let (fixture, global) = without_root();
    fixture.listen();
    assert_eq!(status_at(&fixture.paths).state, "DISCONNECTED");
    assert!(service_answers(&fixture.paths));
    fixture.join(SECRET).unwrap();
    assert!(fixture.asked().contains(&Request::Select { id: 3 }));
    fixture.supplicant_was_not_asked();
    assert!(global.recv(&mut [0; 64]).is_err());
}

#[test]
fn as_root_the_old_ways_still_work() {
    let fixture = Fixture::new();
    let soft = fixture.paths.rfkill.join("radio/soft");
    fixture.paths.radio(false, true).unwrap();
    assert_eq!(fs::read_to_string(&soft).unwrap(), "1");
    let kept = fs::read_to_string(&fixture.paths.preference).unwrap();
    assert_eq!(kept, "0\n");
    fixture.paths.restart().unwrap();
    assert_eq!(fs::read_to_string(&soft).unwrap(), "0");
    // The socket itself: without_the_socket_the_supplicant_is_asked_directly.
    assert!(Control::at(&fixture.paths).is_ok());
}

#[test]
fn without_root_and_the_radio_daemon_the_switch_is_left_alone_and_a_scan_says_it_could_not_search()
{
    let (fixture, _global) = without_root();
    // The Wi-Fi service is there: only the radio daemon is missing.
    fixture.listen();
    let soft = fixture.paths.rfkill.join("radio/soft");
    let worker = Worker::start(&fixture);
    let failed = |s: &Status| s.error.as_deref() == Some(NO_RADIO_SERVICE);
    worker.commands.send(Command::Scan).unwrap();
    worker.tells("a failed scan", |s| {
        matches!(s.scan, RadioScan::Failed { .. }) && failed(s)
    });
    worker.commands.send(Command::Power(false)).unwrap();
    worker.tells("a failed switch", |s| {
        s.scan == RadioScan::Idle && failed(s)
    });
    // Neither is a connection that failed.
    for status in worker.told.lock().unwrap().iter().filter(|s| failed(s)) {
        assert_eq!(problem(status), None);
        let said = format!("{status:?}");
        assert!(!said.contains("os error"), "{said}");
    }
    assert_eq!(fs::read_to_string(&soft).unwrap(), "0\n");
    let kept = fs::read_to_string(&fixture.paths.preference);
    assert_eq!(kept.unwrap(), "0\n");
}

#[test]
fn a_saved_network_that_is_gone_is_told_in_plain_words() {
    for command in [Command::Saved(0), Command::Forget(0)] {
        let fixture = Fixture::served();
        fixture.does(|request| match request {
            Request::Select { .. } | Request::Remove { .. } => Does::Fails("rejected"),
            other => usual(other),
        });
        let worker = Worker::start(&fixture);
        let listed = || {
            let lists = |r: &&Request| **r == Request::ListNetworks;
            fixture.asked().iter().filter(lists).count()
        };
        until("the first list", || listed() > 0);
        let before = listed();
        worker.commands.send(command).unwrap();
        worker.tells("the reason", |s| {
            s.error.as_deref() == Some("This network is no longer saved")
        });
        assert!(listed() > before, "the list is read again");
    }
}

#[test]
fn an_old_refusal_is_no_problem_while_connected() {
    let status = |error: &str, readiness: &str| Status {
        available: true,
        ssid: "Home".into(),
        readiness: readiness.into(),
        error: Some(error.into()),
        ..Status::default()
    };
    let gone = "This network is no longer saved";
    let late = "wpa_supplicant did not answer in time";
    assert_eq!(problem(&status(late, "Online")), None);
    assert_eq!(problem(&status(late, "")), Some(WifiProblem::Other));
    assert_eq!(
        problem(&status(gone, "Online")),
        Some(WifiProblem::NotSaved)
    );
    assert_eq!(problem(&status(gone, "")), Some(WifiProblem::NotSaved));
}

#[test]
fn an_open_network_with_harmless_flags_is_open() {
    let needs = |security: &str| {
        let security = security.into();
        Network {
            security,
            ..Network::default()
        }
        .password_required()
    };
    for open in [
        "",
        "[ESS]",
        "[WPS][ESS]",
        "[ESS][UTF-8]",
        "[WPS-PBC][ESS][UTF-8]",
    ] {
        assert_eq!(needs(open), Some(false), "{open}");
    }
    for other in [
        "[WEP][ESS]",
        "[WPA2--CCMP][ESS]",
        "[WPA2-EAP-CCMP][ESS][UTF-8]",
        "[OWE-TRANS][ESS]",
        "[NEW][ESS]",
        "ESS",
    ] {
        assert_eq!(needs(other), None, "{other}");
    }
    assert_eq!(needs("[WPA2-PSK-CCMP][ESS][UTF-8]"), Some(true));
}
