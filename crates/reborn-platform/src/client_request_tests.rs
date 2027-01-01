//! The player's requests against a socket served by the test, with a script in place of the
//! program that notes each start.
use super::*;
use std::{
    collections::HashMap,
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::{atomic::AtomicUsize, Arc, Mutex},
};

/// Longer than anything here takes, on a busy machine too.
const LONG: Duration = Duration::from_secs(20);

fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !holds() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A socket whose listener is gone. A program another test starts holds it for a moment.
fn nobody_listens(path: &str) {
    drop(UnixListener::bind(path).unwrap());
    until("nobody listens", || UnixStream::connect(path).is_err());
}

/// What the service does with a request.
enum Does {
    /// The command's exit code and output.
    Ends(i64, String),
    Fails(&'static str),
    /// Sends this and closes.
    Sends(&'static str),
    /// Keeps the connection and says nothing.
    Holds,
}

struct Fixture {
    dir: PathBuf,
    socket: String,
    program: String,
    old_ways: OldWays,
    cancelled: AtomicBool,
    asked: Arc<Mutex<Vec<Value>>>,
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
        let dir = std::env::temp_dir().join(format!("reborn-ask-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
        let (socket, program) = (path("request.sock"), path("y2-platform"));
        let script = "#!/bin/sh
            cd ${0%/*} || exit
            echo \"$*\" >> started
            name=$(echo \"$*\" | tr / _)
            [ -e \"$name.out\" ] || name=other
            cat \"$name.out\"
            exit $(cat \"$name.exit\")\n";
        // By another process: one forked here meanwhile would hold the script open for writing.
        let written = Command::new("/bin/sh")
            .args(["-c", "printf %s \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh"])
            .args([script, &program])
            .status()
            .unwrap();
        assert!(written.success());
        let fixture = Fixture {
            dir,
            socket,
            program,
            old_ways: OldWays::Open,
            cancelled: AtomicBool::new(false),
            asked: Arc::default(),
        };
        fixture.prints("other", 0, "{\"from\":\"program\"}");
        fixture
    }

    /// What the program prints for this command line.
    fn prints(&self, line: &str, exit: i64, output: &str) {
        let name = line.replace('/', "_");
        fs::write(self.dir.join(format!("{name}.out")), output).unwrap();
        fs::write(self.dir.join(format!("{name}.exit")), exit.to_string()).unwrap();
    }

    fn serves(self, does: impl Fn(&Value) -> Does + Send + Sync + 'static) -> Fixture {
        self.listens(UnixListener::bind(&self.socket).unwrap(), does);
        self
    }

    fn listens(
        &self,
        listener: UnixListener,
        does: impl Fn(&Value) -> Does + Send + Sync + 'static,
    ) {
        let (asked, does) = (self.asked.clone(), Arc::new(does));
        thread::spawn(move || {
            for client in listener.incoming() {
                let (mut client, asked, does) = (client.unwrap(), asked.clone(), does.clone());
                thread::spawn(move || {
                    let mut line = Vec::new();
                    let mut byte = [0];
                    while client.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'\n' {
                        line.push(byte[0]);
                    }
                    let request: Value = serde_json::from_slice(&line).unwrap();
                    asked.lock().unwrap().push(request.clone());
                    let answer = match does(&request) {
                        Does::Ends(exit, output) => {
                            format!("{{\"exit\":{exit},\"failure\":null}}\n{output}")
                        }
                        Does::Fails(why) => {
                            format!("{{\"exit\":null,\"failure\":\"{why}\"}}\n")
                        }
                        Does::Sends(text) => text.to_owned(),
                        Does::Holds => {
                            // Until the client goes.
                            let _ = client.read(&mut byte);
                            return;
                        }
                    };
                    let _ = client.write_all(answer.as_bytes());
                });
            }
        });
    }

    fn platform(&self) -> Platform<'_> {
        Platform {
            socket: &self.socket,
            program: &self.program,
            old_ways: self.old_ways,
            cancelled: &self.cancelled,
        }
    }

    fn execute(&self, task: PlatformTask) -> String {
        described(&execute(&self.platform(), task))
    }

    fn asked(&self) -> Vec<Value> {
        self.asked.lock().unwrap().clone()
    }

    /// The command lines the program was started with.
    fn started(&self) -> Vec<String> {
        let text = fs::read_to_string(self.dir.join("started")).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }
}

fn described(reply: &Reply) -> String {
    match reply {
        Reply::Snapshot(snapshot) => format!("{snapshot:?}"),
        Reply::Health(level, section) => format!("{level:?} {section:?}"),
        Reply::Operation(task, result) => format!("{task:?} {result:?}"),
        Reply::Failed(task, error) => format!("{task:?} failed {error:?}"),
        Reply::Sleep(result) => format!("{result:?}"),
        Reply::Reports(task, result) => format!("{task:?} {result:?}"),
    }
}

fn tasks() -> Vec<PlatformTask> {
    use reborn_core::platform::AacQuality as Aac;
    use PlatformTask::*;
    vec![
        Refresh,
        Health,
        UpdateCheck,
        UpdateStage(None),
        UpdateStage(Some(7)),
        UpdateStageAccepted(7),
        UpdateDaily(DailyCheck::On),
        UpdateDaily(DailyCheck::Yes),
        UpdateDaily(DailyCheck::Off),
        UpdateApply,
        UpdateCancel,
        UpdateRollback,
        UpdateSource(UpdateFrom::Fork),
        UpdateSource(UpdateFrom::Upstream),
        Export,
        DiagnosticsExport,
        SleepRequest,
        LdacQuality(super::LdacQuality::Mobile),
        LdacQuality(super::LdacQuality::Standard),
        LdacQuality(super::LdacQuality::High),
        LdacAbr(true),
        LdacAbr(false),
        SbcAbr(true),
        SbcAbr(false),
        AacQuality(Aac::Standard),
        AacQuality(Aac::High),
        AacAbr(true),
        AacAbr(false),
        StorageBenchmark,
        LibraryBenchmark,
        NetworkCheck,
        InternalStorageSetup,
        SdRepair,
        SdDisk(true),
        SdDisk(false),
        ReportEnable(true),
        ReportEnable(false),
        ReportWeekly(false),
        ReportNewId,
        ReportSend(ReportTopic::Wifi),
        ReportSave(ReportDestination::Internal),
        ReportSave(ReportDestination::Sd),
        SetClock(1_788_100_000),
    ]
}

/// What a task asks, and the command line it had before.
fn expected(task: PlatformTask) -> Vec<(Value, &'static str)> {
    use reborn_core::platform::AacQuality as Aac;
    use PlatformTask::*;
    let op = |name: &str| json!({ "op": name });
    let codec = |name: &str, value: &str| json!({"op": "codec", "setting": {name: value}});
    let one = |request, line| vec![(request, line)];
    match task {
        Refresh => vec![
            (op("status"), "status --reborn --pss"),
            (op("capabilities"), "capabilities"),
            (op("report_status"), "report status"),
        ],
        Health => one(op("health"), "health"),
        UpdateCheck => one(op("update_check"), "update check"),
        UpdateStage(None) => one(op("update_stage"), "update stage"),
        UpdateStage(Some(_)) => one(
            json!({"op": "update_stage", "sequence": 7}),
            "update stage --sequence 7",
        ),
        UpdateStageAccepted(_) => one(
            json!({"op": "update_stage", "sequence": 7, "accept_loss": true}),
            "update stage --sequence 7 --accept-loss",
        ),
        UpdateDaily(DailyCheck::On) => one(
            json!({"op": "update_daily", "set": "on"}),
            "update daily-on",
        ),
        UpdateDaily(DailyCheck::Yes) => one(
            json!({"op": "update_daily", "set": "yes"}),
            "update daily-yes",
        ),
        UpdateDaily(DailyCheck::Off) => one(
            json!({"op": "update_daily", "set": "off"}),
            "update daily-off",
        ),
        UpdateApply => one(op("update_apply"), "update apply"),
        UpdateCancel => one(op("update_cancel"), "update cancel"),
        UpdateRollback => one(op("update_rollback"), "update rollback"),
        UpdateSource(UpdateFrom::Fork) => one(
            json!({"op": "update_source", "from": "fork"}),
            "update source --source fork",
        ),
        UpdateSource(UpdateFrom::Upstream) => one(
            json!({"op": "update_source", "from": "upstream"}),
            "update source --source upstream",
        ),
        Export => one(op("export_state"), "export-state --include-database"),
        DiagnosticsExport => one(op("export_diagnostics"), "export-diagnostics"),
        SleepRequest => one(op("sleep"), "sleep request"),
        LdacQuality(super::LdacQuality::Mobile) => one(
            codec("ldac_quality", "mobile"),
            "codec-settings --ldac-quality mobile",
        ),
        LdacQuality(super::LdacQuality::Standard) => one(
            codec("ldac_quality", "standard"),
            "codec-settings --ldac-quality standard",
        ),
        LdacQuality(super::LdacQuality::High) => one(
            codec("ldac_quality", "high"),
            "codec-settings --ldac-quality high",
        ),
        LdacAbr(true) => one(codec("ldac_abr", "on"), "codec-settings --ldac-abr on"),
        LdacAbr(false) => one(codec("ldac_abr", "off"), "codec-settings --ldac-abr off"),
        SbcAbr(true) => one(codec("sbc_abr", "on"), "codec-settings --sbc-abr on"),
        SbcAbr(false) => one(codec("sbc_abr", "off"), "codec-settings --sbc-abr off"),
        AacQuality(Aac::Standard) => one(
            codec("aac_quality", "standard"),
            "codec-settings --aac-quality standard",
        ),
        AacQuality(Aac::High) => one(
            codec("aac_quality", "high"),
            "codec-settings --aac-quality high",
        ),
        AacAbr(true) => one(codec("aac_abr", "on"), "codec-settings --aac-abr on"),
        AacAbr(false) => one(codec("aac_abr", "off"), "codec-settings --aac-abr off"),
        StorageBenchmark => one(
            op("bench_storage"),
            "bench-storage --volume /data --size-mib 16 --operations 64 --seconds 60",
        ),
        LibraryBenchmark => one(
            op("bench_library"),
            "bench-library --volume /data --tracks 1000",
        ),
        NetworkCheck => one(op("status_wifi"), "status wifi"),
        InternalStorageSetup => one(
            op("internal_media_setup"),
            "internal-media setup --confirm-shown",
        ),
        SdRepair => one(op("media_repair"), "media repair"),
        SdDisk(true) => one(json!({"op": "usb_sd_disk", "on": true}), "usb-sd-disk on"),
        SdDisk(false) => one(json!({"op": "usb_sd_disk", "on": false}), "usb-sd-disk off"),
        ReportEnable(true) => one(op("report_enable"), "report enable"),
        ReportEnable(false) => one(op("report_disable"), "report disable"),
        ReportWeekly(on) => one(
            json!({"op": "report_weekly", "on": on}),
            "report weekly-off",
        ),
        ReportNewId => one(op("report_new_id"), "report new-id"),
        ReportSend(topic) => vec![
            (
                json!({"op": "report_send", "topic": topic.argument()}),
                "report send --topic wifi",
            ),
            (op("report_status"), "report status"),
        ],
        ReportSave(ReportDestination::Internal) => vec![
            (
                json!({"op": "report_save", "to": "internal"}),
                "report save --to internal",
            ),
            (op("report_status"), "report status"),
        ],
        ReportSave(ReportDestination::Sd) => vec![
            (
                json!({"op": "report_save", "to": "sd"}),
                "report save --to sd",
            ),
            (op("report_status"), "report status"),
        ],
        SetClock(epoch) => one(
            json!({"op": "time_set", "epoch": epoch}),
            "time-set 1788100000",
        ),
    }
}

/// The least a command answers for its task to go on.
fn least(line: &str) -> &'static str {
    match line.split(' ').next() {
        Some("status") => "{\"schema\":\"org.y2linux.status/v1\"}",
        Some("capabilities") => "{\"schema\":\"org.y2linux.capabilities/v1\"}",
        _ => "{\"schema\":1}",
    }
}

fn line_of(request: &Value) -> &'static str {
    let mut all = tasks().into_iter().flat_map(expected);
    let found = all.find(|(expected, _)| expected == request);
    found.unwrap_or_else(|| panic!("not expected: {request}")).1
}

#[test]
fn each_task_sends_its_request() {
    let fixture =
        Fixture::new().serves(|request| Does::Ends(0, least(line_of(request)).to_owned()));
    for task in tasks() {
        fixture.asked.lock().unwrap().clear();
        fixture.execute(task);
        let requests: Vec<Value> = expected(task).into_iter().map(|(r, _)| r).collect();
        assert_eq!(
            fixture.started(),
            [""; 0],
            "{task:?}: the program was started"
        );
        assert_eq!(fixture.asked(), requests, "{task:?}");
    }
}

#[test]
fn a_write_window_is_asked_for_from_several_threads_at_once() {
    let fixture = Fixture::new().serves(|_| Does::Ends(0, "{}".into()));
    thread::scope(|scope| {
        for release in [false, true, false, true] {
            let platform = fixture.platform();
            scope.spawn(move || {
                let answer = platform.call(&Request::MediaWrite { release });
                assert_eq!(answer, Ok(json!({})));
            });
        }
    });
    let mut asked = fixture.asked();
    asked.sort_by_key(Value::to_string);
    let write = |release: bool| json!({"op": "media_write", "release": release});
    let expected = [write(false), write(false), write(true), write(true)];
    assert_eq!(asked, expected);
    assert_eq!(fixture.started(), [""; 0]);
}

#[test]
fn the_answer_reads_as_before() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/platform-contract.json");
    let recorded: Vec<Value> = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    // By command line: its exit code and output, first the one in use.
    let mut answers: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    for case in recorded.iter().filter(|case| case["stdout"].is_object()) {
        let words: Vec<String> = serde_json::from_value(case["argv"].clone()).unwrap();
        answers
            .entry(words.join(" "))
            .or_default()
            .push((case["exit"].as_i64().unwrap(), case["stdout"].to_string()));
    }
    for all in answers.values_mut() {
        all.sort_by_key(|(exit, _)| *exit);
    }
    let now = Arc::new(Mutex::new(HashMap::<&str, (i64, String)>::new()));
    let served = now.clone();
    let service = Fixture::new().serves(move |request| {
        let line = line_of(request);
        let (exit, output) = served.lock().unwrap()[line].clone();
        Does::Ends(exit, output)
    });
    let program = Fixture::new();
    let mut compared = 0;
    for task in tasks() {
        let lines: Vec<&str> = expected(task).into_iter().map(|(_, line)| line).collect();
        let set = |line, answer: &(i64, String)| {
            program.prints(line, answer.0, &answer.1);
            now.lock().unwrap().insert(line, answer.clone());
        };
        for line in &lines {
            let answer = answers.get(*line).map(|all| all[0].clone());
            set(line, &answer.unwrap_or((0, least(line).to_owned())));
        }
        for line in &lines {
            for answer in answers.get(*line).into_iter().flatten() {
                set(line, answer);
                let (by_request, before) = (service.execute(task), program.execute(task));
                assert_eq!(by_request, before, "{line}: {answer:?}");
                compared += 1;
            }
            if let Some(all) = answers.get(*line) {
                set(line, &all[0]);
            }
        }
    }
    assert!(compared > 100, "only {compared} recorded answers");
    assert_eq!(service.started(), [""; 0]);
    assert_eq!(program.asked(), [json!(null); 0]);
}

#[test]
fn exit_1_of_health_is_an_answer() {
    let failed = "{\"schema\":\"org.y2linux.health/v1\",\"state\":\"FAILED\"}";
    let fixture = Fixture::new().serves(move |_| Does::Ends(1, failed.into()));
    let reply = execute(&fixture.platform(), PlatformTask::Health);
    assert!(matches!(reply, Reply::Health(HealthLevel::Failed, _)));
    assert_eq!(fixture.started(), [""; 0]);
    // Any other exit 1 is a failure, by its own name.
    let fixture =
        Fixture::new().serves(|_| Does::Ends(1, "{\"failure\":\"download_cancelled\"}".into()));
    let reply = fixture.platform().call(&Request::UpdateApply);
    assert_eq!(reply, Err("download_cancelled".into()));
}

#[test]
fn cancel_sends_stop_download_on_its_own_connection() {
    let stopped = AtomicBool::new(false);
    let fixture = Fixture::new().serves(move |request| match request["op"].as_str() {
        Some("stop_download") => {
            stopped.store(true, Ordering::SeqCst);
            Does::Sends("{\"exit\":null,\"failure\":null}\n")
        }
        _ => {
            until("stop_download", || stopped.load(Ordering::SeqCst));
            Does::Ends(1, "{\"failure\":\"download_cancelled\"}".into())
        }
    });
    // Left over from an earlier download.
    fixture.cancelled.store(true, Ordering::SeqCst);
    let stage = json!({"op": "update_stage", "sequence": 7});
    thread::scope(|scope| {
        let download = scope.spawn(|| fixture.execute(PlatformTask::UpdateStage(Some(7))));
        until("a download, not the program", || {
            fixture.asked() == [stage.clone()]
        });
        fixture.platform().stop_download();
        let reply = download.join().unwrap();
        assert!(reply.contains(UPDATE_CANCELLED), "{reply}");
    });
    assert_eq!(fixture.asked(), [stage, json!({"op": "stop_download"})]);
    assert_eq!(fixture.started(), [""; 0]);
}

#[test]
fn cancel_does_not_wait_for_a_service_that_never_answers() {
    let fixture = Fixture::new().serves(|_| Does::Holds);
    let started = Instant::now();
    for _ in 0..3 {
        fixture.platform().stop_download();
    }
    // Asked for, each time; the answers take 7 s to run out.
    until("three requests", || fixture.asked().len() == 3);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_cancel_while_the_service_is_waited_for_sends_no_download() {
    let fixture = Fixture::new();
    nobody_listens(&fixture.socket);
    thread::scope(|scope| {
        let download = scope.spawn(|| fixture.execute(PlatformTask::UpdateStage(None)));
        thread::sleep(Duration::from_millis(500));
        fixture.cancelled.store(true, Ordering::SeqCst);
        // Replaced in one step: a missing socket is not waited for.
        let next = fixture.dir.join("next.sock");
        let listener = UnixListener::bind(&next).unwrap();
        fixture.listens(listener, |_| Does::Ends(0, "{}".into()));
        fs::rename(&next, &fixture.socket).unwrap();
        let reply = download.join().unwrap();
        assert!(reply.contains(UPDATE_CANCELLED), "{reply}");
    });
    assert_eq!(fixture.asked(), [json!(null); 0]);
    assert_eq!(fixture.started(), [""; 0]);
}

#[test]
fn a_closed_connection_is_an_error_not_a_wait() {
    for (sent, error) in [
        ("", NO_RESPONSE),
        ("{\"exit\":0,\"fail", NO_RESPONSE),
        ("{\"exit\":0,\"failure\":null}\n", UNREADABLE),
        ("{\"exit\":0,\"failure\":null}\n{\"sch", UNREADABLE),
    ] {
        let fixture = Fixture::new().serves(move |_| Does::Sends(sent));
        let started = Instant::now();
        let reply = fixture.platform().call(&Request::MediaRepair);
        assert_eq!(reply, Err(error.into()), "{sent:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(fixture.started(), [""; 0], "run twice");
        assert_eq!(fixture.asked().len(), 1, "asked twice");
    }
}

#[test]
fn a_service_that_never_answers_ends_with_the_limit_and_5_seconds() {
    let fixture = Fixture::new().serves(|_| Does::Holds);
    let started = Instant::now();
    let reply = fixture.platform().call(&Request::TimeSet { epoch: 1 });
    assert_eq!(reply, Err("timeout".into()));
    let taken = started.elapsed();
    assert!(taken >= Duration::from_secs(15), "{taken:?}");
    assert!(taken < Duration::from_secs(25), "{taken:?}");
    assert_eq!(fixture.started(), [""; 0], "run twice");
    assert_eq!(fixture.asked().len(), 1, "asked twice");
}

#[test]
fn a_failure_of_the_service_has_its_words_and_is_never_run_again() {
    for (failure, error, page) in [
        ("busy", STARTING, "Not ready yet. Try again in a moment."),
        (
            "unavailable",
            STARTING,
            "Not ready yet. Try again in a moment.",
        ),
        (
            "timeout",
            "timeout",
            "That took too long. Please try again.",
        ),
        (
            "killed",
            UNREADABLE,
            "Couldn't complete that. Please try again.",
        ),
        (
            "output_limit",
            TOO_LARGE,
            "Couldn't complete that. Please try again.",
        ),
        (
            "invalid_request",
            NO_RESPONSE,
            "Couldn't complete that. Please try again.",
        ),
    ] {
        let fixture = Fixture::new().serves(move |_| Does::Fails(failure));
        let reply = fixture.platform().call(&Request::UpdateApply);
        assert_eq!(reply, Err(error.into()), "{failure}");
        let reply = fixture.execute(PlatformTask::SleepRequest);
        assert_eq!(reply, format!("Err({page:?})"), "{failure}");
        assert_eq!(fixture.started(), [""; 0], "{failure}: run twice");
        assert_eq!(fixture.asked().len(), 2, "{failure}: asked again");
    }
    assert_eq!(
        STARTING,
        "System service is starting. Try again in a moment."
    );
}

#[test]
fn too_long_an_answer_is_refused() {
    let long = format!("\"{}\"", "x".repeat(LIMIT as usize));
    let fixture = Fixture::new().serves(move |_| Does::Ends(0, long.clone()));
    let reply = fixture.platform().call(&Request::Status);
    assert_eq!(reply, Err(TOO_LARGE.into()));
    assert_eq!(fixture.started(), [""; 0]);
}

#[test]
fn a_running_command_does_not_wake_the_player() {
    let fixture = Fixture::new().serves(|_| Does::Holds);
    thread::scope(|scope| {
        let (tx, rx) = sync_channel(1);
        let platform = fixture.platform();
        scope.spawn(move || {
            tx.send(fs::read_link("/proc/thread-self").unwrap())
                .unwrap();
            assert!(platform.call(&Request::StopDownload).is_err());
        });
        let status = Path::new("/proc").join(rx.recv().unwrap()).join("status");
        let waits = || {
            let text = fs::read_to_string(&status).unwrap();
            text.lines()
                .find(|line| line.starts_with("voluntary"))
                .map(str::to_owned)
        };
        until("a request", || fixture.asked().len() == 1);
        thread::sleep(Duration::from_millis(300));
        let before = waits();
        assert!(before.is_some());
        thread::sleep(Duration::from_secs(1));
        assert_eq!(waits(), before);
    });
}

#[test]
fn without_a_socket_the_program_is_started_as_before() {
    let fixture = Fixture::new();
    for task in tasks() {
        for (_, line) in expected(task) {
            fixture.prints(line, 0, least(line));
        }
    }
    let started = Instant::now();
    for task in tasks() {
        let _ = fs::remove_file(fixture.dir.join("started"));
        fixture.execute(task);
        let lines: Vec<&str> = expected(task).into_iter().map(|(_, line)| line).collect();
        assert_eq!(fixture.started(), lines, "{task:?}");
    }
    assert!(started.elapsed() < LONG, "waited for a missing socket");
    let _ = fs::remove_file(fixture.dir.join("started"));
    for release in [false, true] {
        let answer = fixture.platform().call(&Request::MediaWrite { release });
        assert_eq!(answer, Ok(json!({"from": "program"})));
    }
    let write = "media write --holder reborn --seconds 60";
    assert_eq!(fixture.started(), [write, &format!("{write} --release")]);
}

#[test]
fn a_socket_that_refuses_is_tried_for_3_seconds_and_then_the_program_is_started() {
    let fixture = Fixture::new();
    // Its listener is gone.
    nobody_listens(&fixture.socket);
    let started = Instant::now();
    let answer = fixture.platform().call(&Request::Capabilities);
    assert_eq!(answer, Ok(json!({"from": "program"})));
    let taken = started.elapsed();
    assert!(taken >= Duration::from_secs(3), "{taken:?}");
    assert!(taken < Duration::from_secs(10), "{taken:?}");
    assert_eq!(fixture.started(), ["capabilities"]);
}

#[test]
fn a_service_back_within_3_seconds_is_asked() {
    let fixture = Fixture::new();
    nobody_listens(&fixture.socket);
    thread::scope(|scope| {
        let answer = scope.spawn(|| fixture.platform().call(&Request::Capabilities));
        thread::sleep(Duration::from_millis(500));
        let next = fixture.dir.join("next.sock");
        let listener = UnixListener::bind(&next).unwrap();
        fixture.listens(listener, |_| Does::Ends(0, "{\"from\":\"service\"}".into()));
        fs::rename(&next, &fixture.socket).unwrap();
        assert_eq!(answer.join().unwrap(), Ok(json!({"from": "service"})));
    });
    assert_eq!(fixture.started(), [""; 0]);
}

#[test]
fn a_service_that_takes_no_connection_is_not_waited_for_either() {
    use rustix::net;
    let fixture = Fixture::new();
    let listener = net::socket(net::AddressFamily::UNIX, net::SocketType::STREAM, None).unwrap();
    let address = net::SocketAddrUnix::new(fixture.socket.as_str()).unwrap();
    net::bind(&listener, &address).unwrap();
    net::listen(&listener, 0).unwrap();
    // The queue's only place: the next `connect` would wait for ever.
    let _first = UnixStream::connect(&fixture.socket).unwrap();
    let started = Instant::now();
    let answer = fixture.platform().call(&Request::Capabilities);
    assert_eq!(answer, Ok(json!({"from": "program"})));
    let taken = started.elapsed();
    assert!(taken >= Duration::from_secs(3), "{taken:?}");
    assert_eq!(fixture.started(), ["capabilities"]);
}

/// A word, and a service that leads to it.
type NoAnswer = (&'static str, fn() -> Does);

/// The words `call` has for what went wrong before an answer could be read, by what the service did.
fn no_answer() -> [NoAnswer; 5] {
    [
        (STARTING, || Does::Fails("busy")),
        (NO_RESPONSE, || Does::Sends("")),
        (UNREADABLE, || Does::Fails("killed")),
        (TOO_LARGE, || Does::Fails("output_limit")),
        ("timeout", || Does::Fails("timeout")),
    ]
}

#[test]
fn what_nobody_looked_at_is_not_called_broken_or_out_of_reach() {
    use PlatformTask::*;
    let ready = "Not ready yet. Try again in a moment.";
    let not_done = "Couldn't complete that. Please try again.";
    let slow = "That took too long. Please try again.";
    let running = "The repair may still be running. Look again in a few minutes.";
    let clock = "The time couldn't be set. Please try again.";
    let server = "The update server took too long. Try again in a moment.";
    for (task, texts) in [
        (SdRepair, [ready, running, running, running, running]),
        (UpdateCheck, [ready, not_done, not_done, not_done, server]),
        (
            UpdateStage(None),
            [ready, not_done, not_done, not_done, slow],
        ),
        (Export, [ready, not_done, not_done, not_done, slow]),
        (Refresh, [ready, not_done, not_done, not_done, slow]),
        (Health, [ready, not_done, not_done, not_done, slow]),
        (SleepRequest, [ready, not_done, not_done, not_done, slow]),
        (SetClock(1), [clock; 5]),
        (
            ReportNewId,
            [STARTING, NO_RESPONSE, UNREADABLE, TOO_LARGE, "timeout"],
        ),
    ] {
        for ((word, does), text) in no_answer().into_iter().zip(texts) {
            let fixture = Fixture::new().serves(move |_| does());
            let reply = fixture.execute(task);
            assert!(reply.contains(&format!("{text:?}")), "{word}: {reply}");
            assert_eq!(fixture.started(), [""; 0], "{word}");
        }
    }
}

#[test]
fn a_real_failure_keeps_its_text() {
    use PlatformTask::*;
    for (task, code, text) in [
        (
            SdRepair,
            "charger_or_battery_required",
            "Connect a charger or charge the battery to at least 30%.",
        ),
        (
            SdRepair,
            "usb_in_use",
            "Unplug the player from the computer first.",
        ),
        (
            SdRepair,
            "unmount_busy",
            "The SD card is still in use. Stop the music, then try again.",
        ),
        (SdRepair, "not_marked", "No repairs needed."),
        (
            SdRepair,
            "card_changed",
            "The SD card was changed. Try again.",
        ),
        (
            SdRepair,
            "not_repairable",
            "This card can't be repaired on the player. Check it on a computer.",
        ),
        (
            SdRepair,
            "repair_timed_out",
            "The repair took too long. Check the card on a computer.",
        ),
        (
            SdRepair,
            "repair_timeout",
            "The repair took too long. Check the card on a computer.",
        ),
        (
            SdRepair,
            "media_operation_in_progress",
            "The SD card is busy. Try again in a moment.",
        ),
        (
            SdRepair,
            "errors_left",
            "Some errors remain. Check the SD card on a computer.",
        ),
        (
            SdRepair,
            "operation_failed",
            "The SD card couldn't be repaired. Check it on a computer.",
        ),
        (
            UpdateCheck,
            "[Errno 111] Connection refused",
            "Couldn't reach the update server. Try again in a moment.",
        ),
        (
            UpdateCheck,
            "timed out",
            "The update server took too long. Try again in a moment.",
        ),
    ] {
        let fixture =
            Fixture::new().serves(move |_| Does::Ends(1, json!({ "failure": code }).to_string()));
        let reply = fixture.execute(task);
        assert_eq!(reply, format!("{task:?} Err({text:?})"), "{code}");
    }
}

#[test]
fn a_cancel_the_service_got_before_the_download_is_asked_for_again() {
    let mut fixture = Fixture::new();
    let listener = UnixListener::bind(&fixture.socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let next = |what: &str| {
        let mut client = None;
        until(what, || {
            client = listener.accept().ok();
            client.is_some()
        });
        client.unwrap().0
    };
    // The service takes connections from here, once this test lets it.
    let service = fixture.dir.join("service.sock");
    let (socket, inner) = (fixture.socket.clone(), service.to_str().unwrap().to_owned());
    let stopped = AtomicBool::new(false);
    fixture.listens(UnixListener::bind(&service).unwrap(), move |request| {
        if request["op"] == "stop_download" {
            stopped.store(true, Ordering::SeqCst);
            return Does::Sends("{\"exit\":null,\"failure\":null}\n");
        }
        // What came before the download has stopped nothing.
        stopped.store(false, Ordering::SeqCst);
        until("a stop after the download", || {
            stopped.load(Ordering::SeqCst)
        });
        Does::Ends(1, "{\"failure\":\"download_cancelled\"}".into())
    });
    fixture.socket = socket;
    thread::scope(|scope| {
        let download = scope.spawn(|| fixture.execute(PlatformTask::UpdateStage(None)));
        let late = next("a download");
        // Written, but not taken yet; the Cancel overtakes it.
        thread::sleep(Duration::from_millis(200));
        fixture.platform().stop_download();
        passed_on(next("a stop"), &inner);
        until("the first stop", || fixture.asked().len() == 1);
        passed_on(late, &inner);
        passed_on(next("a second stop"), &inner);
        let reply = download.join().unwrap();
        assert!(reply.contains(UPDATE_CANCELLED), "{reply}");
    });
    let ops: Vec<Value> = fixture.asked().iter().map(|r| r["op"].clone()).collect();
    assert_eq!(ops, ["stop_download", "update_stage", "stop_download"]);
    assert_eq!(fixture.started(), [""; 0]);
}

/// Hands a connection to the service at `socket`, both ways.
fn passed_on(client: UnixStream, socket: &str) {
    let service = UnixStream::connect(socket).unwrap();
    for (mut from, mut to) in [
        (client.try_clone().unwrap(), service.try_clone().unwrap()),
        (service, client),
    ] {
        thread::spawn(move || {
            let _ = std::io::copy(&mut from, &mut to);
            let _ = to.shutdown(std::net::Shutdown::Write);
        });
    }
}

#[test]
fn without_root_the_program_is_never_started() {
    // No socket, and one on which nobody listens any more.
    for dead in [false, true] {
        let mut fixture = Fixture::new();
        fixture.old_ways = OldWays::Closed;
        if dead {
            nobody_listens(&fixture.socket);
        }
        // Waiting 3 s for each of them would show nothing more.
        let tasks = if dead { tasks().split_off(34) } else { tasks() };
        for task in tasks {
            let reply = fixture.execute(task);
            assert_eq!(fixture.started(), [""; 0], "{task:?}");
            assert!(!reply.contains("from"), "{task:?}: {reply}");
        }
        let answer = fixture
            .platform()
            .call(&Request::MediaWrite { release: false });
        assert_eq!(answer, Err(STARTING.into()));
        assert_eq!(fixture.started(), [""; 0]);
    }
}

#[test]
fn as_root_the_old_ways_still_work() {
    let mut fixture = Fixture::new();
    for (old_ways, started) in [(OldWays::Closed, 0), (OldWays::Open, 1)] {
        fixture.old_ways = old_ways;
        let _ = fixture.platform().call(&Request::Capabilities);
        assert_eq!(fixture.started().len(), started, "{old_ways:?}");
    }
}

#[test]
fn the_start_settles_once_whether_the_old_ways_are_open() {
    let id = Command::new("id").arg("-u").output().unwrap();
    let expected = match String::from_utf8(id.stdout).unwrap().trim() {
        "0" => OldWays::Open,
        _ => OldWays::Closed,
    };
    assert_eq!(OldWays::settle(), expected);
    assert_eq!(OldWays::settled(), expected);
    assert_eq!(platform().old_ways, expected);
}

#[test]
fn an_install_whose_answer_was_lost_is_not_called_undone() {
    use PlatformTask::{UpdateApply, UpdateRollback};
    let ready = "Not ready yet. Try again in a moment.";
    let texts = [
        ready,
        INSTALL_UNKNOWN,
        INSTALL_UNKNOWN,
        INSTALL_UNKNOWN,
        INSTALL_UNKNOWN,
    ];
    for task in [UpdateApply, UpdateRollback] {
        for ((word, does), text) in no_answer().into_iter().zip(texts) {
            let fixture = Fixture::new().serves(move |_| does());
            let reply = fixture.execute(task);
            assert!(reply.contains(&format!("{text:?}")), "{word}: {reply}");
        }
        // One the platform gave a reason for keeps it: `install_refusal` says it to the owner.
        let fixture = Fixture::new()
            .serves(|_| Does::Ends(1, "{\"failure\":\"update_signature_invalid\"}".into()));
        let reply = fixture.execute(task);
        assert!(reply.contains("update_signature_invalid"), "{reply}");
    }
}
