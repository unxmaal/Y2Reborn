//! The one Reborn client of the Y2Linux platform service contract.
//!
//! A single worker thread asks for bounded operations from a fixed list, over the platform's
//! request socket; where nothing listens it starts `y2-platform` itself (no shell). Records are validated against their `/v1` schema and
//! projected into `reborn_core::platform` types here; the UI never receives
//! platform JSON. Observation is on demand: the application asks for a
//! refresh only while a platform-backed screen is visible and never while the
//! display is off.
use reborn_core::{
    platform::{
        BluetoothQuality, DailyCheck, DiagnosticSection, DownloadLive, Fact, FailedUpdate,
        HealthLevel, InternalSetup, LdacQuality, OperationResult, PlatformInfo, PlatformSnapshot,
        PrivatePart, RadioFirmware, ReportDestination, ReportLast, ReportLive, ReportState,
        ReportStep, ReportTopic, SdCard, SetupWait, SleepPhase, SleepProblem, SleepState,
        StorageState, UpdateFrom, UpdatePhase, UpdateProblem, UpdateSource, UpdateState,
        UsbTransfer, VolumeSpace, VolumeState, WakeReason,
    },
    PlatformTask,
};
use rustix::event::{poll as poll_for, PollFd, PollFlags, Timespec};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

const LIMIT: u64 = 1024 * 1024;
const PROGRAM: &str = "/usr/sbin/y2-platform";
use reborn_core::apps::{App, AppRequest, Apps, Failed, Permission};
use y2p_contract::lenient;
use y2p_contract::programs::{Place, Programs, Role};
use y2p_contract::radio::FirmwareStatus;
use y2p_contract::reports::{ReportPhase, ReportProgress};
use y2p_contract::request::{self, Answer, CodecSetting, OnOff, Request, SaveTo};
use y2p_contract::schema as schemas;
pub use y2p_contract::schema::{
    CAPABILITIES as CAPABILITIES_SCHEMA, HEALTH as HEALTH_SCHEMA, STATUS as STATUS_SCHEMA,
};
use y2p_contract::sleep::{Product, ProductState, WakeSource};
use y2p_contract::storage::SetupStatus;
use y2p_contract::update::{DownloadPhase, DownloadProgress, Status as UpdateStatus};
use y2p_contract::usb::Receipt;
use y2p_contract::Versions;

/// A typed reply for one task.
pub enum Reply {
    Snapshot(Box<PlatformSnapshot>),
    Health(HealthLevel, DiagnosticSection),
    Operation(PlatformTask, Result<OperationResult, String>),
    Failed(PlatformTask, String),
    Sleep(Result<SleepState, String>),
    /// An error report task and the state after it.
    Reports(PlatformTask, Result<ReportState, String>),
}

pub struct Client {
    pub commands: SyncSender<PlatformTask>,
    pub replies: Receiver<Reply>,
}
impl Client {
    pub fn spawn() -> std::io::Result<Self> {
        let (tx, rx) = sync_channel::<PlatformTask>(1);
        let (reply_tx, replies) = sync_channel(1);
        thread::Builder::new()
            .name("platform-client".into())
            .spawn(move || {
                while let Ok(task) = rx.recv() {
                    if reply_tx.send(execute(&platform(), task)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            commands: tx,
            replies,
        })
    }
}

/// Set from the UI thread to stop the running download (`update stage`): the
/// worker sends it SIGTERM and the platform removes the partial package.
static ABORT_DOWNLOAD: AtomicBool = AtomicBool::new(false);

/// Stop the update download in progress, if any (Cancel on the update screen).
pub fn abort_download() {
    platform().stop_download();
}

/// Whether the player may still do itself what the platform's services do for it: start its
/// programs, open the supplicant's sockets, write the radio's switch. Only root can.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OldWays {
    Open,
    Closed,
}

static OLD_WAYS: OnceLock<OldWays> = OnceLock::new();

impl OldWays {
    /// Settled at the start of the player, once: nobody else asks who runs it.
    pub fn settle() -> OldWays {
        *OLD_WAYS.get_or_init(|| {
            let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
            // Real, effective, saved: `geteuid` without `unsafe`.
            let ids = status.lines().find_map(|line| line.strip_prefix("Uid:"));
            match ids.and_then(|ids| ids.split_whitespace().nth(1)) {
                Some("0") => OldWays::Open,
                _ => OldWays::Closed,
            }
        })
    }

    /// What the start settled; closed until then.
    pub(crate) fn settled() -> OldWays {
        OLD_WAYS.get().copied().unwrap_or(OldWays::Closed)
    }
}

/// Where the platform is asked.
struct Platform<'a> {
    socket: &'a str,
    /// Started when nothing takes a connection, if the old ways are open.
    program: &'a str,
    old_ways: OldWays,
    cancelled: &'a AtomicBool,
}

fn platform() -> Platform<'static> {
    Platform {
        socket: request::SOCKET,
        program: PROGRAM,
        old_ways: OldWays::settled(),
        cancelled: &ABORT_DOWNLOAD,
    }
}

/// How long a socket that takes no connection is tried: the platform's service may be restarting.
const PATIENCE: Duration = Duration::from_secs(3);
/// By then the platform has taken a request that was sent.
const TAKEN: Timespec = Timespec {
    tv_sec: 1,
    tv_nsec: 0,
};
/// What the platform gets beyond a request's own limit, to answer that it ran out.
const GRACE: Duration = Duration::from_secs(5);
const STARTING: &str = "System service is starting. Try again in a moment.";
const UNREADABLE: &str = "The system response was unreadable";
const TOO_LARGE: &str = "The system response was too large";
const NO_RESPONSE: &str = "No response from the system";
/// What was asked for may have been done, or may still go on.
const UNREAD: [&str; 3] = [NO_RESPONSE, UNREADABLE, TOO_LARGE];

impl Platform<'_> {
    fn call(&self, request: &Request) -> Result<Value, String> {
        let Some(mut client) = connect(self.socket) else {
            return self.start(request);
        };
        let stage = matches!(request, Request::UpdateStage { .. });
        // Pressed while the service was waited for: its `stop_download` may have come too early.
        if stage && self.cancelled.load(Ordering::SeqCst) {
            return Err("download_cancelled".into());
        }
        // From here on the program is not started as well: the request may be running.
        send(&mut client, request)?;
        // One look, once the service knows the download: a Cancel before that has stopped nothing.
        if stage && !answers_within(&client, TAKEN) && self.cancelled.load(Ordering::SeqCst) {
            self.stop_download();
        }
        let (answer, output) = receive(client, request)?;
        match answer.failure.as_deref() {
            None => reading(&output, answer.exit == Some(0)),
            Some("busy" | "unavailable") => Err(STARTING.into()),
            Some("timeout") => Err("timeout".into()),
            Some("killed") => Err(UNREADABLE.into()),
            Some("output_limit") => Err(TOO_LARGE.into()),
            Some(_) => Err(NO_RESPONSE.into()),
        }
    }

    /// The program's own way, with the limits it always had.
    fn start(&self, request: &Request) -> Result<Value, String> {
        if self.old_ways == OldWays::Closed {
            return Err(STARTING.into());
        }
        let args = request.command().ok_or(NO_RESPONSE)?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let limit = match request {
            Request::UpdateStage { .. } => STAGE_LIMIT,
            Request::UpdateApply | Request::UpdateRollback => Duration::from_secs(INSTALL_LIMIT),
            Request::UpdateCancel => Duration::from_secs(30),
            _ => request.limit(),
        };
        let stage = matches!(request, Request::UpdateStage { .. });
        run(self.program, &args, limit, stage)
    }

    /// For the drawing thread: the request goes from a thread of its own.
    fn stop_download(&self) {
        // For a program this player started.
        self.cancelled.store(true, Ordering::SeqCst);
        let socket = self.socket.to_owned();
        let _ = thread::Builder::new()
            .name("platform-stop".into())
            .spawn(move || {
                if let Some(client) = connect(&socket) {
                    let _ = exchange(client, &Request::StopDownload);
                }
            });
    }
}

/// A connection to the platform. None once it is sure that nobody was asked. On a thread, as a
/// full queue holds `connect` without an end.
pub(crate) fn connect(socket: &str) -> Option<UnixStream> {
    let end = Instant::now() + PATIENCE;
    let socket = socket.to_owned();
    let (tx, rx) = sync_channel(1);
    thread::Builder::new()
        .name("platform-connect".into())
        .spawn(move || loop {
            match UnixStream::connect(&socket) {
                Ok(client) => {
                    let _ = tx.send(client);
                    return;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) if Instant::now() >= end => return,
                Err(_) => thread::sleep(Duration::from_millis(200)),
            }
        })
        .ok()?;
    rx.recv_timeout(PATIENCE + Duration::from_millis(500)).ok()
}

/// Send `request`, and wait for its answer and its command's output.
pub(crate) fn exchange(
    mut client: UnixStream,
    request: &Request,
) -> Result<(Answer, Vec<u8>), String> {
    send(&mut client, request)?;
    receive(client, request)
}

fn send(client: &mut UnixStream, request: &Request) -> Result<(), String> {
    let mut line = serde_json::to_vec(request).map_err(|_| NO_RESPONSE)?;
    line.push(b'\n');
    // One that is turned away may be so before it has written: the answer says it.
    let _ = client.write_all(&line);
    Ok(())
}

fn answers_within(client: &UnixStream, time: Timespec) -> bool {
    let mut entry = [PollFd::new(client, PollFlags::IN)];
    poll_for(&mut entry, Some(&time)).is_ok_and(|ready| ready > 0)
}

fn receive(mut client: UnixStream, request: &Request) -> Result<(Answer, Vec<u8>), String> {
    let end = Instant::now() + request.limit() + GRACE;
    let mut answer = receive_all(&mut client, end)?;
    let split = answer.iter().position(|b| *b == b'\n').ok_or(NO_RESPONSE)?;
    let output = answer.split_off(split + 1);
    let answer = serde_json::from_slice(&answer).map_err(|_| UNREADABLE)?;
    Ok((answer, output))
}

/// Everything the platform sends before it closes the connection. Sleeps until there is some.
fn receive_all(client: &mut UnixStream, end: Instant) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut part = [0; 16 * 1024];
    while data.len() <= LIMIT as usize + request::MAX_REQUEST {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timeout".into());
        }
        client
            .set_read_timeout(Some(left))
            .map_err(|_| NO_RESPONSE)?;
        match client.read(&mut part) {
            Ok(0) => return Ok(data),
            Ok(n) => data.extend_from_slice(&part[..n]),
            Err(e) => match e.kind() {
                std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock => {}
                _ => return Ok(data),
            },
        }
    }
    Err(TOO_LARGE.into())
}

/// `update stage` ends by itself when the download stalls; this only ends one that hangs.
const STAGE_LIMIT: Duration = Duration::from_secs(4 * 3600);

/// Seconds for `update apply` and `update rollback`.
const INSTALL_LIMIT: u64 = 150;

fn run(program: &str, args: &[&str], deadline: Duration, abortable: bool) -> Result<Value, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| STARTING.to_owned())?;
    let stdout = child.stdout.take().ok_or(NO_RESPONSE)?;
    let (tx, rx) = sync_channel(1);
    thread::spawn(move || {
        let mut data = Vec::new();
        let result = stdout.take(LIMIT + 1).read_to_end(&mut data).map(|_| data);
        let _ = tx.send(result);
    });
    let started = Instant::now();
    let mut bytes = None;
    loop {
        if bytes.is_none() {
            if let Ok(output) = rx.try_recv() {
                bytes = Some(output.map_err(|_| "Could not read the system response")?);
            }
        }
        if bytes.as_ref().is_some_and(|b| b.len() > LIMIT as usize) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(TOO_LARGE.into());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|_| "System service status unavailable")?
        {
            let raw = match bytes {
                Some(v) => v,
                None => rx
                    .recv_timeout(Duration::from_secs(2))
                    .map_err(|_| "The system did not answer in time")?
                    .map_err(|_| "Could not read the system response")?,
            };
            return reading(&raw, status.success());
        }
        if started.elapsed() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("timeout".into());
        }
        if abortable && ABORT_DOWNLOAD.swap(false, Ordering::SeqCst) {
            if let Ok(pid) = libc::pid_t::try_from(child.id()) {
                // SAFETY: `pid` is our own unreaped child, so it cannot be a
                // recycled process; SIGTERM only asks it to stop, and its
                // handler cleans up before it exits and answers.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
        thread::sleep(poll(started.elapsed()));
    }
}

/// What a command printed, as its answer.
fn reading(raw: &[u8], success: bool) -> Result<Value, String> {
    if raw.len() > LIMIT as usize {
        return Err(TOO_LARGE.into());
    }
    let value: Value = serde_json::from_slice(raw).map_err(|_| UNREADABLE)?;
    if !value.is_object() {
        return Err("The system response has an unsupported shape".into());
    }
    // Health exit 1 is valid evidence, not a transport failure.
    if !success && value["schema"] != HEALTH_SCHEMA {
        let refused = Refused::deserialize(&value).unwrap_or_default();
        return Err(refused
            .failure
            .or(refused.reason)
            .unwrap_or_else(|| "operation_failed".to_owned()));
    }
    Ok(value)
}

/// How long to sleep between looks at a running command: a long one must not keep the CPU busy.
fn poll(elapsed: Duration) -> Duration {
    Duration::from_millis(if elapsed < Duration::from_secs(5) {
        20
    } else {
        250
    })
}

/// Why the platform did not do it (an `app` command says `reason`).
#[derive(Default, Deserialize)]
struct Refused {
    failure: Option<String>,
    reason: Option<String>,
}

fn schema(value: Value, expected: &str) -> Result<Value, String> {
    if value["schema"] == expected {
        Ok(value)
    } else {
        Err("incompatible_platform_version".into())
    }
}

fn on_off(on: bool) -> OnOff {
    if on {
        OnOff::On
    } else {
        OnOff::Off
    }
}

fn execute(platform: &Platform, task: PlatformTask) -> Reply {
    use PlatformTask::*;
    let call = |request| platform.call(&request);
    let codec = |setting| platform.call(&Request::Codec { setting });
    let result = match task {
        Refresh => {
            let status = call(Request::Status).and_then(|v| schema(v, STATUS_SCHEMA));
            let capabilities =
                call(Request::Capabilities).and_then(|v| schema(v, CAPABILITIES_SCHEMA));
            return match (status, capabilities) {
                (Ok(status), Ok(capabilities)) => {
                    let mut snapshot = snapshot(&status, &capabilities);
                    // An older platform without error reports answers an error.
                    snapshot.reports = call(Request::ReportStatus)
                        .ok()
                        .and_then(|v| report_state(&v));
                    snapshot.apps = apps();
                    Reply::Snapshot(Box::new(snapshot))
                }
                (Err(error), _) | (_, Err(error)) => Reply::Failed(task, friendly_error(&error)),
            };
        }
        Health => {
            return match call(Request::Health).and_then(|v| schema(v, HEALTH_SCHEMA)) {
                Ok(value) => {
                    let (level, section) = health(&value);
                    Reply::Health(level, section)
                }
                Err(error) => Reply::Failed(task, friendly_error(&error)),
            }
        }
        UpdateCheck => {
            return Reply::Operation(
                task,
                call(Request::UpdateCheck)
                    .map(|v| operation(&v))
                    .map_err(|e| update_check_error(&e)),
            )
        }
        UpdateStage(_) | UpdateStageAccepted(_) => {
            let (sequence, accept_loss) = match task {
                UpdateStageAccepted(sequence) => (Some(sequence), true),
                UpdateStage(sequence) => (sequence, false),
                _ => (None, false),
            };
            // A Cancel left over from an earlier download must not stop this one.
            platform.cancelled.store(false, Ordering::SeqCst);
            // Only the release the page offered: another one is offered again, not downloaded.
            return Reply::Operation(
                task,
                call(Request::UpdateStage {
                    sequence,
                    accept_loss,
                })
                .map(|v| operation(&v))
                .map_err(|e| update_stage_error(&e)),
            );
        }
        UpdateApply | UpdateRollback => {
            let request = match task {
                UpdateApply => Request::UpdateApply,
                _ => Request::UpdateRollback,
            };
            return Reply::Operation(
                task,
                call(request)
                    .map(|v| operation(&v))
                    .map_err(|e| install_error(&e)),
            );
        }
        UpdateCancel => call(Request::UpdateCancel),
        UpdateSource(from) => call(Request::UpdateSource {
            from: match from {
                UpdateFrom::Fork => request::UpdateFrom::Fork,
                UpdateFrom::Upstream => request::UpdateFrom::Upstream,
            },
        }),
        UpdateDaily(set) => call(Request::UpdateDaily {
            set: match set {
                DailyCheck::On => request::UpdateDaily::On,
                DailyCheck::Yes => request::UpdateDaily::Yes,
                DailyCheck::Off => request::UpdateDaily::Off,
            },
        }),
        Export => call(Request::ExportState),
        DiagnosticsExport => call(Request::ExportDiagnostics),
        LdacQuality(quality) => codec(CodecSetting::LdacQuality(match quality {
            reborn_core::platform::LdacQuality::Mobile => request::LdacQuality::Mobile,
            reborn_core::platform::LdacQuality::Standard => request::LdacQuality::Standard,
            reborn_core::platform::LdacQuality::High => request::LdacQuality::High,
        })),
        AacQuality(quality) => codec(CodecSetting::AacQuality(match quality {
            reborn_core::platform::AacQuality::Standard => request::AacQuality::Standard,
            reborn_core::platform::AacQuality::High => request::AacQuality::High,
        })),
        SbcAbr(on) => codec(CodecSetting::SbcAbr(on_off(on))),
        AacAbr(on) => codec(CodecSetting::AacAbr(on_off(on))),
        LdacAbr(on) => codec(CodecSetting::LdacAbr(on_off(on))),
        SleepRequest => {
            return Reply::Sleep(
                call(Request::Sleep)
                    .and_then(|v| schema(v, schemas::SLEEP))
                    .map(|v| sleep(&v))
                    .map_err(|e| friendly_error(&e)),
            );
        }
        InternalStorageSetup => call(Request::InternalMediaSetup),
        // A large card can take minutes; the platform bounds it at 30.
        SdRepair => {
            return Reply::Operation(
                task,
                call(Request::MediaRepair)
                    .map(|v| sd_repair_result(&v))
                    .map_err(|e| sd_repair_error(&e)),
            )
        }
        SdDisk(on) => call(Request::UsbSdDisk { on }),
        StorageBenchmark => call(Request::BenchStorage),
        LibraryBenchmark => call(Request::BenchLibrary),
        // Passive IP/route/DNS readiness only; never pings an external host.
        NetworkCheck => call(Request::StatusWifi).and_then(|v| schema(v, STATUS_SCHEMA)),
        ReportEnable(_) | ReportWeekly(_) | ReportNewId | ReportSend(_) | ReportSave(..) => {
            return Reply::Reports(task, reports(platform, task))
        }
        SetClock(epoch) => {
            return Reply::Operation(
                task,
                call(Request::TimeSet { epoch })
                    .map(|v| operation(&v))
                    .map_err(|e| clock_error(&e)),
            )
        }
    };
    Reply::Operation(
        task,
        result
            .map(|v| operation(&v))
            .map_err(|e| friendly_error(&e)),
    )
}

/// Only a player that is root may start the program for them; the service takes no such request.
fn app_call(args: &[&str], seconds: u64) -> Result<Value, String> {
    if OldWays::settled() == OldWays::Closed {
        return Err("not_offered".into());
    }
    run(PROGRAM, args, Duration::from_secs(seconds), false)
}

/// Whether the platform's own apps are offered. Off: ours run beside the music, theirs instead.
const APPS_OFFERED: bool = false;

/// The other programs of the player; `None`: not offered, or an older platform.
pub fn apps() -> Option<Apps> {
    apps_by(|| app_call(&["app", "list"], 10))
}

fn apps_by(ask: impl FnOnce() -> Result<Value, String>) -> Option<Apps> {
    if !APPS_OFFERED {
        return None;
    }
    let answer = ask().ok()?;
    Some(apps_of(Programs::deserialize(&answer).ok()?))
}

/// `y2-platform app list` as the core type: every program but Reborn. One on a storage is listed
/// while its version is not the installed one.
fn apps_of(list: Programs) -> Apps {
    let own = list.default_home;
    Apps {
        apps: list
            .programs
            .into_iter()
            .filter(|p| Some(&p.id) != own.as_ref())
            .filter(|p| p.from.is_none() || p.installed.as_ref() != Some(&p.version))
            .map(|p| App {
                id: p.id,
                name: p.name,
                version: p.version,
                description: p.description.unwrap_or_default(),
                home: p.role == Role::Home,
                removable: p.place == Place::Installed,
                from: p.from,
                storage: match p.place {
                    Place::Sd => "SD Card",
                    _ => "Internal Storage",
                },
                installed: p.installed,
                permissions: p.permissions.into_iter().map(permission).collect(),
                icon: p.icon,
                revision: p.store_revision.unwrap_or(0),
            })
            .collect(),
        rejected: list
            .rejected
            .into_iter()
            .map(|r| {
                let folder = r.from.rsplit('/').next().unwrap_or_default().to_owned();
                (folder, unusable(&r.reason).to_owned())
            })
            .collect(),
        other_home: list.home.filter(|home| Some(home) != own.as_ref()),
        failed: list.last_failure.map(|f| Failed {
            silent: f.reason == "no_first_frame",
            replaced: f.home_replaced,
            name: f.name,
        }),
    }
}

fn permission(of: y2p_contract::programs::Permission) -> Permission {
    use y2p_contract::programs::Permission as Platform;
    match of {
        Platform::Sound => Permission::Sound,
        Platform::Network => Permission::Network,
        Platform::Files => Permission::Files,
        Platform::Vibration => Permission::Vibration,
        Platform::Music => Permission::Music,
        Platform::Video => Permission::Video,
        Platform::Listening => Permission::Listening,
        Platform::FullAccess => Permission::FullAccess,
    }
}

/// The newest program interface this player has.
pub const APP_INTERFACE: u32 = y2p_contract::programs::API;
/// Where an app with the permission finds the copy of the listening history.
pub const LISTENING: &str = y2p_contract::programs::LISTENING;

/// Why a folder in `Apps` can't be used, short enough for its row.
fn unusable(reason: &str) -> &'static str {
    match reason {
        "needs_newer_player" => "Needs an update",
        "no_program_file" => "Program missing",
        "part_of_the_system" => "Name is taken",
        "manifest_permissions"
        | "manifest_home_needs_full_access"
        | "manifest_listening_and_network" => "Permissions are wrong",
        _ => "Damaged",
    }
}

/// Open, install or remove an app, or choose the home. An app that opens ends Reborn, so the answer
/// may never come.
pub fn app_request(request: &AppRequest) -> Result<(), String> {
    let (args, seconds): ([&str; 4], u64) = match request {
        AppRequest::Open(id) => (["app", "open", "--id", id], 15),
        AppRequest::Home(id) => (["app", "home", "--id", id], 15),
        AppRequest::Remove(id) => (["app", "remove", "--id", id], 60),
        AppRequest::Install(from) => (["app", "install", "--from", from], 300),
        // The store's own worker does these.
        AppRequest::Store | AppRequest::Get(_) | AppRequest::Update(_) | AppRequest::Cancel => {
            return Ok(())
        }
    };
    app_call(&args, seconds).map(|_| ()).map_err(|reason| {
        match reason.as_str() {
            "no_space" => "Not enough free space on the player.",
            "running" => "Close the app first.",
            "update_check" => "The player is finishing an update. Try again in a few minutes.",
            "busy" => "The player is busy. Try again in a moment.",
            "not_installed" => "This app is no longer installed.",
            "needs_newer_player" => "Update Y2Linux in Settings › System › Software Update.",
            "isolation_unavailable" => {
                "Can't run apps safely. Update Y2Linux in Settings › System."
            }
            "timeout" => "That took too long. Please try again.",
            _ => "That didn't work. Please try again.",
        }
        .to_owned()
    })
}

/// Run an error report task, then read the state it left.
fn reports(platform: &Platform, task: PlatformTask) -> Result<ReportState, String> {
    use PlatformTask::*;
    let call = |request| platform.call(&request);
    let answer = match task {
        ReportEnable(true) => call(Request::ReportEnable)?,
        ReportEnable(false) => call(Request::ReportDisable)?,
        ReportWeekly(on) => call(Request::ReportWeekly { on })?,
        ReportNewId => call(Request::ReportNewId)?,
        // Building a report reads every log (about 10 s on the Y2), then it is
        // sent at once when Wi-Fi allows (30 s timeout per queued report).
        ReportSend(topic) => call(Request::ReportSend {
            topic: Some(match topic {
                ReportTopic::Sound => y2p_contract::request::ReportTopic::Sound,
                ReportTopic::Display => y2p_contract::request::ReportTopic::Display,
                ReportTopic::Battery => y2p_contract::request::ReportTopic::Battery,
                ReportTopic::Bluetooth => y2p_contract::request::ReportTopic::Bluetooth,
                ReportTopic::Wifi => y2p_contract::request::ReportTopic::Wifi,
                ReportTopic::Crash => y2p_contract::request::ReportTopic::Crash,
                ReportTopic::Other => y2p_contract::request::ReportTopic::Other,
            }),
        })?,
        ReportSave(to) => call(Request::ReportSave {
            to: match to {
                ReportDestination::Internal => SaveTo::Internal,
                ReportDestination::Sd => SaveTo::Sd,
            },
        })?,
        _ => return Err("not_a_report_task".into()),
    };
    if answer["saved"] == false {
        return Err(match answer["reason"].as_str() {
            Some("not_mounted") => "That storage isn't available.",
            Some("no_space") => "Not enough free space for the report.",
            _ => "The report couldn't be saved. Please try again.",
        }
        .into());
    }
    if answer["queued"] == false {
        return Err(match answer["reason"].as_str() {
            Some("not_enabled") => "Turn on Error Reports first.",
            Some("daily_limit") => "Daily report limit reached. Try again tomorrow.",
            _ => "Couldn't create the report. Try again.",
        }
        .into());
    }
    let status = if matches!(task, ReportSend(_) | ReportSave(..)) {
        call(Request::ReportStatus)?
    } else {
        answer
    };
    report_state(&status).ok_or_else(|| "incompatible_platform_version".into())
}

/// `y2-platform report status` (schema 1) as the core type.
pub fn report_state(value: &Value) -> Option<ReportState> {
    if value["schema"] != 1 {
        return None;
    }
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let last = &value["last"];
    Some(ReportState {
        enabled: value["enabled"].as_bool(),
        install_id: text(&value["install_id"]),
        weekly: value.get("weekly") == Some(&Value::Bool(true)),
        queued: value["queued"].as_array().map_or(0, Vec::len),
        last: last.is_object().then(|| ReportLast {
            report_id: text(&last["report_id"]).unwrap_or_default(),
            trigger: text(&last["trigger"]).unwrap_or_default(),
            state: text(&last["state"]).unwrap_or_default(),
            created_utc: text(&last["created_utc"]).unwrap_or_default(),
            bytes: last["bytes"].as_u64().unwrap_or(0),
            destination: last["destination"]
                .as_str()
                .and_then(ReportDestination::from_argument),
        }),
        upload: value["upload"].as_bool().unwrap_or(false),
        destinations: value["destinations"]
            .as_array()
            .map_or_else(Vec::new, |list| {
                list.iter()
                    .filter_map(|d| d.as_str().and_then(ReportDestination::from_argument))
                    .collect()
            }),
    })
}

/// What `y2-platform media repair` changed, as facts for Latest Result.
fn sd_repair_result(v: &Value) -> OperationResult {
    let changed = &v["repair"]["changed"];
    let count = |key: &str| changed[key].as_u64().unwrap_or(0);
    let mut facts = vec![Fact::new("State", shown(&v["state"]))];
    for (label, key) in [
        ("Files shortened", "files_shortened"),
        ("Entries removed", "entries_removed"),
        ("Shared parts split", "shared_chains"),
    ] {
        facts.push(Fact::new(label, count(key).to_string()));
    }
    facts.push(Fact::new(
        "Copy of the card's tables",
        if v["repair"]["backup"]["saved"] == true {
            "Saved on the player"
        } else {
            "Not saved"
        },
    ));
    OperationResult {
        succeeded: v["state"] == "Ready",
        facts,
    }
}

/// `y2-platform media repair` refusals in the owner's words.
fn sd_repair_error(error: &str) -> String {
    if error == STARTING {
        return friendly_error(error);
    }
    if error == "timeout" || UNREAD.contains(&error) {
        "The repair may still be running. Look again in a few minutes."
    } else if error.contains("charger_or_battery") {
        "Connect a charger or charge the battery to at least 30%."
    } else if error.contains("usb") {
        "Unplug the player from the computer first."
    } else if error.contains("unmount_busy") || error.contains("busy") {
        "The SD card is still in use. Stop the music, then try again."
    } else if error.contains("not_marked") {
        "No repairs needed."
    } else if error.contains("card_changed") {
        "The SD card was changed. Try again."
    } else if error.contains("not_repairable") {
        "This card can't be repaired on the player. Check it on a computer."
    } else if error.contains("may_not_finish") {
        "The repair needs more memory than the player has. Repair the card on a computer."
    } else if error.contains("timed_out") || error.contains("timeout") {
        "The repair took too long. Check the card on a computer."
    } else if error.contains("in_progress") {
        "The SD card is busy. Try again in a moment."
    } else if error.contains("errors_left") {
        "Some errors remain. Check the SD card on a computer."
    } else {
        "The SD card couldn't be repaired. Check it on a computer."
    }
    .into()
}

/// The clock chip wakes the player after so many seconds; 0 clears it. A platform that does not
/// know the request refuses it.
pub fn set_wake_alarm(seconds: i64) -> Result<(), String> {
    platform().call(&Request::RtcAlarm { seconds }).map(|_| ())
}

/// Where the SD card is mounted.
pub const SD_ROOT: &str = "/media/sd";

/// The SD card is read-only between writes (Y2Linux 8.27): open (or end)
/// Reborn's write window around a change to a file on it. Off the platform,
/// and on a damaged card (refused), the write is simply tried. Only for `sd_window`, which counts
/// the writers: an end asked for here closes the card under all of them.
#[inline(never)]
pub fn sd_write_window(open: bool) -> Result<(), String> {
    if !crate::storage::platform_manages_media() {
        return Ok(());
    }
    platform()
        .call(&Request::MediaWrite { release: !open })
        .map(|_| ())
}

/// User-language text for a platform failure code. Raw service text is never
/// echoed; Diagnostics keeps the observation itself.
/// `y2-platform time-set` refusals in the owner's words.
fn clock_error(error: &str) -> String {
    if error.contains("date_out_of_range") {
        "Choose a date closer to today.".into()
    } else if error.contains("network_time_active") {
        "The clock already syncs over the internet.".into()
    } else {
        "The time couldn't be set. Please try again.".into()
    }
}

/// A failed `update check` in the owner's words. Every failure used to read "Couldn't reach the update
/// server", also the ones that are not about the server: the clock still unset right after Wi-Fi came
/// up (NTP has not answered yet), a check the daily one already holds, a Wi-Fi link without internet.
/// The first match decides, so the specific codes come before the broad ones (`network_not_online`
/// and `clock_or_entropy_not_ready_for_TLS` also contain "network" and "tls").
pub fn update_check_error(error: &str) -> String {
    // Nobody asked the server, or nobody knows what it said.
    if error == STARTING || UNREAD.contains(&error) {
        return friendly_error(error);
    }
    let e = error.to_ascii_lowercase();
    if e.contains("clock") || e.contains("entropy") {
        "Waiting for the clock to sync. Try again in a minute."
    } else if e.contains("network_not_online") {
        "No internet connection yet. Try again in a moment."
    } else if e.contains("update_in_progress") {
        "An update check is already running. Try again in a moment."
    } else if e.contains("update_source_other_key") {
        UPDATE_OTHER_KEY
    } else if e.contains("update_release_index_missing") {
        UPDATE_NO_INDEX
    } else if e.contains("index replay") {
        "The update server sent an older list than before. Nothing was changed."
    } else if e.contains("update_already_pending") {
        "An update is ready to install."
    } else if e.contains("timeout") || e.contains("timed out") {
        "The update server took too long. Try again in a moment."
    } else if e.contains("name resolution") || e.contains("errno -3") || e.contains("dns") {
        reborn_core::platform::WIFI_DNS_HINT
    } else if e.contains("[ssl]") || e.contains("tls") || e.contains("certificate") {
        "Couldn't make a secure connection. Try again in a moment."
    } else if e.contains("http error") {
        "The update server didn't answer properly. Try again later."
    } else if e.contains("signature")
        || e.contains("hash")
        || e.contains("manifest")
        || e.contains("space")
        || e.contains("reserve")
    {
        return friendly_error(error);
    } else {
        "Couldn't reach the update server. Try again in a moment."
    }
    .into()
}

/// What a Cancel pressed during the download answers.
pub const UPDATE_CANCELLED: &str = "Update cancelled. Nothing was changed.";
/// The channel published another release since the check the page showed (Y2Reborn #192).
pub const UPDATE_RELEASE_CHANGED: &str = "A newer version came out. Nothing was downloaded.";
/// The release the page showed was withdrawn after it came out (the signed release index): the page
/// now offers the release to install instead (Y2Linux 9.3.44).
pub const UPDATE_RELEASE_WITHDRAWN: &str =
    "This version was withdrawn. Nothing was downloaded. The current version is shown instead.";

/// The release lacks private parts of this image and nobody was asked: the page names them now.
pub const UPDATE_LACKS_PARTS: &str =
    "That version lacks something this one has. Nothing was downloaded; look at it again.";
/// Signed, but not by the source that was chosen.
pub const UPDATE_OTHER_KEY: &str =
    "That version isn't signed by the chosen update source. Nothing was changed.";

/// The source has a signed release list and does not serve it.
pub const UPDATE_NO_INDEX: &str =
    "The update server doesn't show its list of versions. Nothing was changed.";

/// A failed `update stage` in the owner's words: a Cancel and a release that changed since the
/// check are not failures (both used to read "Couldn't complete that").
pub fn update_stage_error(error: &str) -> String {
    if error.contains("download_cancelled") {
        UPDATE_CANCELLED.into()
    } else if error.contains("update_release_changed") {
        UPDATE_RELEASE_CHANGED.into()
    } else if error.contains("update_release_withdrawn") {
        UPDATE_RELEASE_WITHDRAWN.into()
    } else if error.contains("update_loses_private_parts") {
        UPDATE_LACKS_PARTS.into()
    } else if error.contains("update_source_other_key") {
        UPDATE_OTHER_KEY.into()
    } else if error.contains("update_release_index_missing") {
        UPDATE_NO_INDEX.into()
    } else if error.contains("update_release_index_mismatch") {
        "The update server sent an unexpected version. Nothing was downloaded.".into()
    } else {
        friendly_error(error)
    }
}

pub fn friendly_error(error: &str) -> String {
    let e = error.to_ascii_lowercase();
    if e.contains("password") || e.contains("wrong_key") || e.contains("wrong_credentials") {
        "Check the password and try again."
    } else if e.contains("dns") {
        reborn_core::platform::WIFI_DNS_HINT
    } else if e.contains("dhcp") || e.contains("no_address") {
        reborn_core::platform::WIFI_ADDRESS_HINT
    } else if e.contains("space") || e.contains("reserve") {
        "Not enough free storage. Remove some files using a computer."
    } else if e.contains("signature") || e.contains("hash") || e.contains("manifest") {
        "The update couldn't be verified. Nothing was changed."
    } else if e.contains("kernel") || e.contains("compatib") || e.contains("incompatible") {
        "This needs a system update from a computer."
    } else if e.contains("exactly_one") || e.contains("channel") || e.contains("_url") {
        "Use a computer to install updates."
    } else if ["clock", "tls", "network", "urlopen"]
        .iter()
        .any(|w| e.contains(w))
    {
        "Connect to Wi-Fi to check for updates."
    } else if e.contains("update_daily_needs_yes") {
        "Turn the daily check on once more and confirm it."
    } else if e.contains("update_in_progress") {
        // Y2Linux 8.44: a check or download already holds the update (the daily check, say).
        "An update check is already running. Try again in a moment."
    } else if e.contains("timeout") {
        "That took too long. Please try again."
    } else if e.contains("starting") || e.contains("unavailable") || e.contains("not_found") {
        "Not ready yet. Try again in a moment."
    } else {
        "Couldn't complete that. Please try again."
    }
    .into()
}

/// What an install or a rollback says when nobody knows whether the platform goes on with it.
pub const INSTALL_UNKNOWN: &str =
    "The player may still restart for this. Wait a minute, then look again.";

pub fn install_error(error: &str) -> String {
    if error == "timeout" || UNREAD.contains(&error) {
        return INSTALL_UNKNOWN.into();
    }
    // The owner's words are chosen from the reason.
    if update_problem(error) != UpdateProblem::Other {
        return error.into();
    }
    friendly_error(error)
}

pub fn update_problem(error: &str) -> UpdateProblem {
    let e = error.to_ascii_lowercase();
    if e.contains("exactly_one") || e.contains("channel") || e.contains("local_package") {
        UpdateProblem::NoUpdateSource
    } else if e.contains("clock")
        || e.contains("tls")
        || e.contains("http")
        || e.contains("url")
        || e.contains("network")
    {
        UpdateProblem::NeedsNetwork
    } else if e.contains("space") || e.contains("reserve") {
        UpdateProblem::NotEnoughSpace
    } else if [
        "signature",
        "hash",
        "manifest",
        "other_key",
        "replay",
        "index_missing",
    ]
    .iter()
    .any(|w| e.contains(w))
    {
        UpdateProblem::VerificationFailed
    } else if e.contains("charger") || e.contains("battery") {
        UpdateProblem::NeedsCharge
    } else if e.contains("kernel")
        || e.contains("compatib")
        || e.contains("maintenance")
        || e.contains("recovery")
    {
        UpdateProblem::NeedsComputer
    } else {
        UpdateProblem::Other
    }
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.into()),
        Value::Array(a) if !a.is_empty() => Some(
            a.iter()
                .take(8)
                .filter_map(text)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    }
}
/// A diagnostic value. Absence is stated plainly; this is Diagnostics, where
/// an engineer wants to know a field was not reported.
fn shown(v: &Value) -> String {
    text(v).unwrap_or_else(|| "Not reported".into())
}
fn fact(label: &str, v: &Value) -> Fact {
    Fact::new(label, shown(v))
}
fn entries(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn mib_from_kib(v: &Value) -> String {
    v.as_u64()
        .map(|n| format!("{:.1} MiB", n as f64 / 1024.))
        .unwrap_or_else(|| "Not reported".into())
}
fn bytes(v: &Value) -> String {
    v.as_u64()
        .map(reborn_core::platform::human_bytes)
        .unwrap_or_else(|| "Not reported".into())
}

fn volume(status: &Value, path: &str) -> Option<Value> {
    entries(&status["storage"]["volumes"])
        .find(|v| v["path"] == path)
        .cloned()
}

fn space(v: &Value) -> VolumeSpace {
    let state = match (v["state"].as_str(), v["space_state"].as_str()) {
        (Some("Ready"), Some("Normal")) => VolumeState::Ready,
        (Some("Ready"), Some("LowSpace")) => VolumeState::LowSpace,
        (Some("Ready"), Some("CriticalSpace")) => VolumeState::AlmostFull,
        (_, Some("ReadOnlyRisk")) => VolumeState::ReadOnly,
        (Some("Ready"), _) => VolumeState::Ready,
        (Some("Failed"), _) | (_, Some("Failed")) => VolumeState::Error,
        _ => VolumeState::Unknown,
    };
    VolumeSpace {
        state,
        free_bytes: v["available_bytes"].as_u64(),
        total_bytes: v["total_bytes"].as_u64(),
    }
}

pub fn storage(status: &Value) -> StorageState {
    // Internal storage is the Y2Media partition once the platform reports it Ready; before
    // that (an unprovisioned device) it is the Y2DATA volume that holds the music folder.
    let internal = volume(status, "/media/internal")
        .filter(|v| v["state"] == "Ready")
        .or_else(|| volume(status, "/data"))
        .map(|v| space(&v))
        .unwrap_or_default();
    let lent = usb_receipt(status)
        .and_then(|receipt| receipt.sd_disk)
        .is_some_and(|disk| disk.on_computer());
    let sd = match volume(status, "/media/sd") {
        _ if lent => SdCard::OnComputer,
        None => SdCard::Unknown,
        Some(v) if v["state"] == "Ready" => SdCard::Ready(space(&v)),
        // Mounted read-only by the platform after its check (Y2Linux 8.27).
        Some(v) if v["state"] == "Degraded" && v["reason"] == "read_only" => {
            match v["read_only_reason"].as_str() {
                Some("filesystem_errors") => SdCard::ReadOnly(space(&v)),
                Some("check_timed_out") => SdCard::Unchecked(space(&v)),
                _ => SdCard::Error,
            }
        }
        Some(v) => match v["reason"].as_str() {
            // The platform's own vocabulary for "no card inserted".
            Some(r)
                if r.contains("absent") || r.contains("no_media") || r.contains("not_present") =>
            {
                SdCard::Absent
            }
            Some(r) if r.contains("not_uniquely_mounted") || r.contains("not_mounted") => {
                SdCard::Absent
            }
            // Inserted, but refused by its filesystem check (still this card).
            // A check that ran out of time found nothing (F12).
            Some("filesystem_check_failed")
                if entries(&v["findings"]).any(|f| f.as_str() == Some("timeout")) =>
            {
                SdCard::CheckTimedOut
            }
            Some("filesystem_check_failed") => SdCard::NeedsRepair,
            _ if v["state"] == "Unavailable" => SdCard::Absent,
            _ => SdCard::Error,
        },
    };
    StorageState { internal, sd }
}

pub fn usb(status: &Value) -> UsbTransfer {
    let cable = entries(&status["system"]["usb"]["udcs"])
        .filter_map(|u| u["state"].as_str())
        .find(|s| !s.is_empty());
    let attached = match cable {
        None => return UsbTransfer::Unknown,
        Some("not attached") => false,
        Some(_) => true,
    };
    if !attached {
        return UsbTransfer::Disconnected;
    }
    if let Some(transfer) = usb_receipt(status) {
        if transfer.error.is_some_and(|code| code > 0) {
            return UsbTransfer::Error;
        }
        return match transfer.state.as_deref() {
            Some("Copying") => UsbTransfer::Copying,
            Some("Ready") if transfer.mode.as_deref() == Some("mtp") => UsbTransfer::Ready,
            Some("Ready") => UsbTransfer::Developer,
            Some("Failed" | "Unavailable") => UsbTransfer::Error,
            _ => UsbTransfer::Starting,
        };
    }
    match status["system"]["ssh"]["state"].as_str() {
        Some("Ready") if cable == Some("configured") => UsbTransfer::Developer,
        Some("Failed") => UsbTransfer::Error,
        _ => UsbTransfer::Starting,
    }
}

/// The USB state from the cable's kernel state and the platform's transfer
/// receipt in RAM, without the status call (≈1.6 s): read twice a second, so
/// the computer screen follows the cable on every screen (Beta 7.1).
pub fn usb_now() -> UsbTransfer {
    // The boot never changes while Reborn runs: read once (this runs every
    // second, also between the main loop's passes while the screen is dark).
    static BOOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let boot = match BOOT.get() {
        Some(boot) => boot.as_str(),
        None => match fs::read_to_string(BOOT_ID) {
            Ok(id) if !id.trim().is_empty() => BOOT.get_or_init(|| id.trim().to_owned()),
            _ => "",
        },
    };
    usb_with_boot(Path::new("/sys/class/udc"), Path::new(USB_RECEIPT), boot)
}

const USB_RECEIPT: &str = "/run/y2/usb-transfer.json";
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";
/// Which start of the player this is, and the seconds since it began, sleep included.
pub fn this_start() -> (String, u64) {
    let boot = fs::read_to_string(BOOT_ID).unwrap_or_default();
    (
        boot.trim().to_owned(),
        crate::scrobble::boottime_ms() / 1000,
    )
}

#[cfg(test)]
fn usb_from(udc: &Path, receipt: &Path, boot_id: &Path) -> UsbTransfer {
    let boot = fs::read_to_string(boot_id).unwrap_or_default();
    usb_with_boot(udc, receipt, boot.trim())
}

fn usb_with_boot(udc: &Path, receipt: &Path, boot: &str) -> UsbTransfer {
    let udcs: Vec<Value> = fs::read_dir(udc)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| fs::read_to_string(e.path().join("state")).ok())
        .map(|state| json!({"state": state.trim()}))
        .collect();
    let transfer = fs::read(receipt)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);
    usb(&json!({
        "record": {"boot_id": boot},
        "system": {"usb": {"udcs": udcs, "file_transfer": transfer}},
    }))
}

const DOWNLOAD_PROGRESS: &str = "/run/y2/update-progress.json";
const CHECK_PROGRESS: &str = "/run/y2/update-check-progress";

/// The platform's live download record and the package check's
/// "<percent> check [<seconds left>]" line (the seconds since Beta 8.3). Reads two small files in RAM; never blocks on the
/// platform worker, which is busy with the download itself.
pub fn download_progress() -> Option<DownloadLive> {
    let record: Value = serde_json::from_slice(&fs::read(DOWNLOAD_PROGRESS).ok()?).ok()?;
    let check = fs::read_to_string(CHECK_PROGRESS).ok();
    parse_download(&record, check.as_deref())
}

const REPORT_PROGRESS: &str = "/run/y2/report-progress.json";

/// The platform's live record of a report the owner started (Y2Linux 1.0
/// Beta 8.10): read while *Send Report Now* or *Save Report* runs; the task
/// itself answers only at the end.
pub fn report_progress() -> Option<ReportLive> {
    parse_report_progress(&serde_json::from_slice(&fs::read(REPORT_PROGRESS).ok()?).ok()?)
}

pub fn parse_report_progress(record: &Value) -> Option<ReportLive> {
    let record = ReportProgress::deserialize(record).ok()?;
    if record.schema != 1 {
        return None;
    }
    let step = match record.phase {
        ReportPhase::Collect => ReportStep::Collect,
        ReportPhase::Scrub | ReportPhase::Pack => ReportStep::Clean,
        ReportPhase::Upload | ReportPhase::Save => ReportStep::Finish,
    };
    Some(ReportLive {
        step,
        percent: (record.percent as f32).clamp(0., 100.),
        seconds_left: record.seconds_left.and_then(|s| u64::try_from(s).ok()),
        bytes_done: record.bytes_done,
        bytes_total: record.bytes_total,
    })
}

pub fn parse_download(record: &Value, check: Option<&str>) -> Option<DownloadLive> {
    let record = DownloadProgress::deserialize(record).ok()?;
    if record.schema != 1 {
        return None;
    }
    let verifying = match record.phase {
        DownloadPhase::Download => false,
        DownloadPhase::Verify => true,
        DownloadPhase::Done | DownloadPhase::Failed => return None,
    };
    let unsigned = |n: Option<i64>| n.and_then(|n| u64::try_from(n).ok());
    Some(DownloadLive {
        verifying,
        release: record.release_version.as_str().map(str::to_owned),
        bytes_done: unsigned(Some(record.bytes_done))?,
        bytes_total: unsigned(Some(record.bytes_total))?,
        speed_bytes_per_s: unsigned(record.speed_bytes_per_s).filter(|&s| s > 0),
        seconds_left: if verifying {
            check
                .and_then(|line| line.split_whitespace().nth(2))
                .and_then(|s| s.parse::<u64>().ok())
        } else {
            unsigned(record.seconds_left)
        },
        check_percent: if verifying {
            check
                .and_then(|line| line.split_whitespace().next())
                .and_then(|p| p.parse::<u8>().ok())
                .map(|p| p.min(100))
                .or(Some(0))
        } else {
            None
        },
    })
}

pub fn update(status: &Value, ota_enabled: bool) -> UpdateState {
    let u = UpdateStatus::deserialize(&status["system"]["update"]).unwrap_or_default();
    let state = u.journal.state.as_deref().unwrap_or("");
    let download = u.download();
    let downloading = |states: &[&str]| download.is_some_and(|d| states.iter().any(|s| d.is(s)));
    let current = release_version(status);
    let current = current.as_deref();
    let terminal = u.journal.terminal();
    // A cancel is the owner's choice, not a failure, and a check made after a
    // failed update (download.json) supersedes it: otherwise the page kept
    // saying "didn't finish" and never offered the newer release.
    let failure = u.failure().unwrap_or("");
    let superseded =
        failure.contains("cancelled") || downloading(&["Checking", "Checked", "Staging"]);
    let phase = match state {
        "Queued" => UpdatePhase::ReadyToInstall,
        "PendingHealth" => UpdatePhase::Installing,
        "RollbackPending" => UpdatePhase::Restoring,
        "Failed" if !superseded => UpdatePhase::Failed(update_problem(failure)),
        _ => match download {
            Some(d) if d.is("Checking") => UpdatePhase::Checking,
            Some(d) if d.is("Staging") => UpdatePhase::Downloading,
            Some(d) if d.is("Checked") => match d.release() {
                Some(v) if Some(v) != current => UpdatePhase::Available {
                    version: v.to_owned(),
                },
                Some(_) => UpdatePhase::UpToDate,
                None => UpdatePhase::Unknown,
            },
            Some(d) if d.is("Failed") => {
                UpdatePhase::Failed(update_problem(d.failure.as_deref().unwrap_or("")))
            }
            _ => UpdatePhase::Unknown,
        },
    };
    let daily = u.records.as_ref().and_then(|r| r.daily_check.clone());
    let daily = daily.unwrap_or_default();
    let bytes = |n: Option<i64>| n.and_then(|n| u64::try_from(n).ok());
    let (went_back, restored) = way_back(&u.journal);
    UpdateState {
        can_check: ota_enabled && terminal,
        can_download: ota_enabled && terminal && matches!(phase, UpdatePhase::Available { .. }),
        can_install: ota_enabled && state == "Queued",
        can_cancel: ota_enabled && state == "Queued",
        can_rollback: ota_enabled
            && u.journal.rollback_allowed == Some(true)
            && matches!(state, "Acknowledged" | "PendingHealth"),
        download_bytes: bytes(download.and_then(|d| d.download_bytes)),
        offered_sequence: download
            .filter(|d| d.is("Checked"))
            .and_then(|d| d.sequence.as_ref()?.as_i64()),
        queued_version: u
            .journal
            .release_version
            .clone()
            .filter(|_| state == "Queued"),
        space_needed_mb: bytes(download.and_then(|d| d.needed_bytes))
            .map(|b| b.div_ceil(1_000_000)),
        sources: update_sources(&u),
        daily_on: daily.on,
        daily_agreed: daily.agreed,
        went_back,
        restored,
        loses: download.map_or_else(Vec::new, |d| d.loses.iter().map(lost).collect()),
        phase,
    }
}

/// The release the player went back from: one that failed, or one nobody gave a reason for (a core
/// before that word). By the owner's choice it is no news.
fn way_back(
    journal: &y2p_contract::update::CoreJournal,
) -> (Option<FailedUpdate>, Option<FailedUpdate>) {
    if journal.state.as_deref() != Some("RolledBack") || journal.by_owner() {
        return (None, None);
    }
    let back = journal.sequence.map(|sequence| FailedUpdate {
        sequence,
        version: journal.release_version.clone(),
    });
    match journal.by.as_deref() {
        Some("health") => (back, None),
        _ => (None, back),
    }
}

fn lost(part: &y2p_contract::update::PrivatePart) -> PrivatePart {
    use y2p_contract::update::PrivatePart as Part;
    match part {
        Part::Launcher => PrivatePart::Launcher,
        Part::Aptx => PrivatePart::Aptx,
        Part::Lastfm => PrivatePart::LastFm,
        Part::Reports => PrivatePart::Reports,
        Part::Sync => PrivatePart::Sync,
        Part::Other => PrivatePart::Other,
    }
}

/// The sources Reborn has a request for.
fn update_sources(u: &UpdateStatus) -> Vec<UpdateSource> {
    let sources = u.records.iter().flat_map(|records| &records.sources);
    sources
        .filter_map(|source| {
            Some(UpdateSource {
                from: match source.id.as_str() {
                    "fork" => UpdateFrom::Fork,
                    "upstream" => UpdateFrom::Upstream,
                    _ => return None,
                },
                title: source.title.clone(),
                chosen: source.chosen,
                one_way: source.one_way,
            })
        })
        .collect()
}

pub fn health(value: &Value) -> (HealthLevel, DiagnosticSection) {
    let level = match value["state"].as_str() {
        Some("OK") => HealthLevel::Ok,
        Some("DEGRADED") => HealthLevel::Degraded,
        Some("FAILED") => HealthLevel::Failed,
        _ => HealthLevel::Unknown,
    };
    let mut facts = vec![fact("Overall", &value["state"])];
    for c in entries(&value["checks"]) {
        facts.push(Fact::new(
            shown(&c["name"]),
            format!("{} · {}", shown(&c["state"]), shown(&c["reason"])),
        ));
    }
    (
        level,
        DiagnosticSection {
            id: "health",
            title: "Health",
            facts,
        },
    )
}

fn enabled_capabilities(caps: &Value) -> Vec<String> {
    caps["capabilities"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, c)| c["enabled"] == true)
        .map(|(k, _)| k.clone())
        .collect()
}

/// Project one status/capabilities pair. Pure; covered by host tests.
pub fn snapshot(status: &Value, caps: &Value) -> PlatformSnapshot {
    let enabled = enabled_capabilities(caps);
    let ota = enabled.iter().any(|c| c == "ota");
    PlatformSnapshot {
        observed: true,
        radio_firmware: radio_firmware(status),
        firmware_in_internal: firmware(status)
            .is_some_and(|f| f.location.as_deref() == Some("internal")),
        firmware_no_space: firmware(status)
            .is_some_and(|f| f.reason.as_deref() == Some("no_space")),
        internal_setup: internal_setup(status),
        info: PlatformInfo {
            release_version: release_version(status),
            build_epoch: status["system"]["time"]["build_epoch"].as_i64(),
            clock_source: text(&status["system"]["time"]["source"]),
        },
        storage: storage(status),
        usb: usb(status),
        usb_refresh_generation: usb_refresh_generation(status),
        sd_disk: usb_receipt(status)
            .and_then(|receipt| receipt.sd_disk)
            .map(|disk| disk.enabled),
        sleep: sleep(&status["power"]["sleep"]),
        bluetooth_quality: bluetooth_quality(&status["bluetooth"]["codec_settings"]),
        update: update(status, ota),
        health: HealthLevel::Unknown,
        diagnostics: diagnostics(status, caps),
        reports: None,
        apps: None,
        enabled,
    }
}

pub fn internal_setup(status: &Value) -> InternalSetup {
    let v = SetupStatus::deserialize(&status["storage"]["internal_setup"]).unwrap_or_default();
    let count = |n: Option<u64>| n.unwrap_or(0);
    match v.state.as_deref() {
        Some("NotNeeded") => InternalSetup::NotNeeded,
        Some("Pending") => InternalSetup::Pending(match v.reason.as_deref() {
            Some("battery_low" | "battery_unknown") => SetupWait::Battery,
            _ => SetupWait::Restart,
        }),
        Some("Waiting") if v.reason.as_deref() == Some("old_storage_unreadable") => {
            InternalSetup::Pending(SetupWait::Unreadable)
        }
        Some("Waiting") => InternalSetup::Waiting {
            files: count(v.files).min(u32::MAX as u64) as u32,
            bytes: count(v.bytes),
        },
        Some("Running") => InternalSetup::Running,
        Some("Done") => InternalSetup::Done {
            kept: count(v.kept).min(u32::MAX as u64) as u32,
        },
        Some("Failed") => InternalSetup::Failed,
        _ => InternalSetup::Unknown,
    }
}

/// The radio firmware's state in a status snapshot.
fn firmware(status: &Value) -> Option<FirmwareStatus> {
    FirmwareStatus::deserialize(&status["system"]["radio_firmware"]).ok()
}
/// The installed release in a status snapshot (none when it is empty or not reported).
fn release_version(status: &Value) -> Option<String> {
    Versions::deserialize(&status["system"]["versions"])
        .ok()?
        .release_version
        .filter(|v| !v.is_empty())
}
pub fn radio_firmware(status: &Value) -> RadioFirmware {
    match firmware(status).as_ref().map(|f| f.state.as_str()) {
        Some("Ready") => RadioFirmware::Ready,
        Some("Missing") => RadioFirmware::Missing,
        Some("Installing") => RadioFirmware::Installing,
        Some("Failed") => RadioFirmware::Failed,
        _ => RadioFirmware::Unknown,
    }
}

/// The USB receipt in a status snapshot, when it is this snapshot's boot's.
fn usb_receipt(status: &Value) -> Option<Receipt> {
    let boot = status["record"]["boot_id"].as_str()?;
    Receipt::deserialize(&status["system"]["usb"]["file_transfer"])
        .ok()
        .filter(|receipt| receipt.of_boot(Some(boot)))
}
fn usb_refresh_generation(status: &Value) -> u64 {
    usb_receipt(status)
        .and_then(|receipt| receipt.refresh_generation)
        .unwrap_or(0)
}

fn ldac_quality(value: &Value) -> Option<LdacQuality> {
    match value.as_str() {
        Some("mobile") => Some(LdacQuality::Mobile),
        Some("standard") => Some(LdacQuality::Standard),
        Some("high") => Some(LdacQuality::High),
        _ => None,
    }
}

fn aac_quality(value: &Value) -> Option<reborn_core::platform::AacQuality> {
    match value.as_str() {
        Some("standard") => Some(reborn_core::platform::AacQuality::Standard),
        Some("high") => Some(reborn_core::platform::AacQuality::High),
        _ => None,
    }
}

pub fn bluetooth_quality(value: &Value) -> BluetoothQuality {
    if value["schema"] != schemas::CODEC_SETTINGS {
        return BluetoothQuality::default();
    }
    BluetoothQuality {
        ldac_supported: value["supported"]["ldac_quality"]
            .as_array()
            .is_some_and(|v| {
                ["mobile", "standard", "high"]
                    .iter()
                    .all(|name| v.iter().any(|x| x == name))
            }),
        abr_supported: value["supported"]["ldac_abr"] == true,
        requested_quality: ldac_quality(&value["requested"]["ldac_quality"]),
        effective_quality: ldac_quality(&value["effective"]["ldac_quality"]),
        requested_abr: value["requested"]["ldac_abr"].as_bool(),
        effective_abr: value["effective"]["ldac_abr"].as_bool(),
        aac_supported: value["supported"]["aac_quality"]
            .as_array()
            .is_some_and(|v| {
                ["standard", "high"]
                    .iter()
                    .all(|name| v.iter().any(|x| x == name))
            }),
        requested_aac: aac_quality(&value["requested"]["aac_quality"]),
        aac_abr_supported: value["supported"]["aac_abr"] == true,
        requested_aac_abr: value["requested"]["aac_abr"].as_bool(),
        sbc_abr_supported: value["supported"]["sbc_abr"] == true,
        requested_sbc_abr: value["requested"]["sbc_abr"].as_bool(),
        pending_restart: value["pending_restart"] == true,
    }
}

/// A successful kernel exit is insufficient: only the service's complete
/// restoration record and same-boot identity may present a restored player.
pub fn sleep(value: &Value) -> SleepState {
    let product: Product = match value {
        Value::Object(map) => lenient::read(map.clone()),
        _ => return SleepState::default(),
    };
    sleep_state(&product)
}

/// The sleep state Reborn shows for the platform's product.
fn sleep_state(product: &Product) -> SleepState {
    if product.schema.as_deref() != Some(schemas::SLEEP) {
        return SleepState::default();
    }
    let mut phase = match product.state {
        Some(ProductState::Requested) => SleepPhase::SleepRequested,
        Some(ProductState::Preparing) => SleepPhase::SleepPreparing,
        Some(ProductState::Refused) => SleepPhase::SleepRefused,
        Some(ProductState::Sleeping) => SleepPhase::Sleeping,
        Some(ProductState::Restoring | ProductState::Waking) => SleepPhase::Waking,
        Some(ProductState::Restored) => SleepPhase::Restored,
        Some(ProductState::RestoreFailed) => SleepPhase::RestoreFailed,
        Some(ProductState::Idle) | None => SleepPhase::Awake,
    };
    let same_boot = product.same_boot;
    let reason = product.reason.as_deref().filter(|s| !s.is_empty());
    // F48: Power (or the wake timer) during the preparation cancels the sleep
    // on purpose; that is a wake, not a task the player was busy with.
    if phase == SleepPhase::SleepRefused && reason.is_some_and(|s| s.contains("wake_event")) {
        return SleepState {
            phase: SleepPhase::Restored,
            problem: None,
            same_boot,
            wake: WakeReason::Power,
        };
    }
    let problem = if phase == SleepPhase::Restored
        && (same_boot != Some(true) || !product.kernel_completed)
    {
        phase = SleepPhase::RestoreFailed;
        Some(SleepProblem::DifferentBoot)
    } else {
        reason.map(|s| {
            if s.contains("retries_exhausted") {
                SleepProblem::RetriesExhausted
            } else if s.contains("recovery_required") {
                SleepProblem::RecoveryRequired
            } else if s.contains("qualification") {
                SleepProblem::QualificationPending
            } else if s.contains("charger") {
                SleepProblem::ChargerActive
            } else if s.contains("playback") || s.contains("audio_active") {
                SleepProblem::PlaybackActive
            } else if s.contains("busy")
                || s.contains("maintenance")
                || s.contains("in_progress")
                || s.contains("workload")
                || s.contains("firmware_update")
                || s.contains("activity_operation")
            {
                SleepProblem::Busy
            } else if s.contains("boot") {
                SleepProblem::DifferentBoot
            } else if s.contains("restore") {
                SleepProblem::RestorationFailed
            } else {
                SleepProblem::Other
            }
        })
    };
    SleepState {
        phase,
        problem,
        same_boot,
        wake: match product.wake_reason {
            Some(WakeSource::Power) => WakeReason::Power,
            Some(WakeSource::Rtc) => WakeReason::Rtc,
            _ => WakeReason::Unknown,
        },
    }
}

fn diagnostics(s: &Value, caps: &Value) -> Vec<DiagnosticSection> {
    let mut out = vec![];
    // Battery and power source
    let p = &s["power"];
    let mut battery = vec![
        Fact::new(
            "State of charge",
            p["soc_percent"]
                .as_u64()
                .filter(|v| *v <= 100)
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "Not reported".into()),
        ),
        fact("SOC source", &p["soc_source"]),
        fact("SOC confidence", &p["soc_confidence"]),
        fact("Calibration", &p["battery"]["calibration_source"]),
        fact("Low-battery policy", &p["low_battery"]["state"]),
        Fact::new(
            "Battery voltage",
            p["low_battery"]["voltage_uv"]
                .as_f64()
                .map(|v| format!("{:.3} V", v / 1e6))
                .unwrap_or_else(|| "Not reported".into()),
        ),
        fact("Measured current (µA)", &p["measured_current_ua"]),
        fact("Pack temperature (m°C)", &p["pack_temperature"]),
    ];
    for supply in entries(&p["supplies"]) {
        battery.push(Fact::new(
            format!("Supply {}", shown(&supply["name"])),
            format!(
                "{} · {}",
                shown(&supply["type"]),
                text(&supply["status"])
                    .or_else(|| text(&supply["online"]).map(|o| format!("online {o}")))
                    .unwrap_or_else(|| "Not reported".into())
            ),
        ));
    }
    out.push(DiagnosticSection {
        id: "battery",
        title: "Battery",
        facts: battery,
    });
    // Storage
    let mut storage = vec![];
    for (path, label) in [
        ("/media/internal", "Internal"),
        ("/data", "System data"),
        ("/media/sd", "SD card"),
        ("/", "System"),
    ] {
        if let Some(v) = volume(s, path) {
            storage.push(Fact::new(
                label,
                format!("{} · {}", shown(&v["state"]), shown(&v["space_state"])),
            ));
            storage.push(Fact::new(
                format!("{label} free / total"),
                format!(
                    "{} / {}",
                    bytes(&v["available_bytes"]),
                    bytes(&v["total_bytes"])
                ),
            ));
            storage.push(fact(&format!("{label} filesystem"), &v["filesystem"]));
            for key in ["uuid", "device", "mount_generation", "reason"] {
                if !v[key].is_null() {
                    storage.push(fact(&format!("{label} {}", key.replace('_', " ")), &v[key]));
                }
            }
        }
    }
    for c in entries(&s["storage"]["controllers"]) {
        let name = match c["name"].as_str() {
            Some("11230000.mmc") => "eMMC".to_owned(),
            Some("11240000.mmc") => "SD".to_owned(),
            _ => shown(&c["name"]),
        };
        let m = &c["mode"];
        if m.is_object() {
            let mhz = |v: &Value| {
                v.as_u64()
                    .map(|hz| format!("{} MHz", hz / 1_000_000))
                    .unwrap_or_else(|| "?".into())
            };
            storage.push(Fact::new(
                format!("{name} mode"),
                format!(
                    "{} · {}-bit · {} · {} mV · ceiling {}",
                    shown(&m["level"]),
                    shown(&m["width"]),
                    mhz(&m["actual_hz"]),
                    shown(&m["signal_mv"]),
                    shown(&m["ceiling"])
                ),
            ));
            storage.push(Fact::new(
                format!("{name} card"),
                format!(
                    "supports {} · caps {}",
                    shown(&m["card_level"]),
                    m["card_caps"]
                        .as_u64()
                        .map(|v| format!("{v:#x}"))
                        .unwrap_or_else(|| "?".into())
                ),
            ));
            storage.push(Fact::new(
                format!("{name} tuning"),
                format!(
                    "{} · runs {} · readback {}",
                    shown(&m["tuning"]),
                    shown(&m["tuning_runs"]),
                    shown(&m["verify"])
                ),
            ));
            storage.push(Fact::new(
                format!("{name} faults"),
                format!(
                    "CRC {} · timeout {} · controller {} · tuning {} · voltage {} · readback {} · fallbacks {}",
                    shown(&m["crc_events"]),
                    shown(&m["timeout_events"]),
                    shown(&m["controller_events"]),
                    shown(&m["tuning_events"]),
                    shown(&m["voltage_events"]),
                    shown(&m["verify_events"]),
                    shown(&m["fallbacks"])
                ),
            ));
        } else {
            storage.push(Fact::new(
                name,
                format!(
                    "cap {} Hz · actual {} Hz · errors {} · fallbacks {}",
                    shown(&c["cap_hz"]),
                    shown(&c["actual_hz"]),
                    shown(&c["transport_errors"]),
                    shown(&c["fallbacks"])
                ),
            ));
        }
    }
    out.push(DiagnosticSection {
        id: "storage",
        title: "Storage",
        facts: storage,
    });
    // Network
    let w = &s["wifi"];
    out.push(DiagnosticSection {
        id: "network",
        title: "Network",
        facts: vec![
            fact("Readiness", &w["state"]),
            fact("Reason", &w["reason"]),
            fact("IP address", &w["ip_addresses"]),
            Fact::new(
                "Default route",
                entries(&w["default_route"])
                    .take(4)
                    .map(|r| format!("via {} · {}", shown(&r["gateway"]), shown(&r["dev"])))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            fact("DNS ready", &w["dns_ready"]),
            fact("Signal (dBm)", &w["rssi_dbm"]),
            fact("RX bytes", &w["traffic_counters"]["rx_bytes"]),
            fact("TX bytes", &w["traffic_counters"]["tx_bytes"]),
            fact("Power save", &w["power_save"]["enabled"]),
        ],
    });
    // Bluetooth service state (transport facts are added by the application)
    out.push(DiagnosticSection {
        id: "bluetooth",
        title: "Bluetooth",
        facts: vec![
            fact("Trusted peer", &s["bluetooth"]["selected_peer"]["trusted"]),
            fact("Reconnect state", &s["bluetooth"]["reconnect"]["state"]),
            fact(
                "Saved SBC quality",
                &s["bluetooth"]["codec_settings"]["requested"]["sbc_quality"],
            ),
            fact(
                "Effective SBC quality",
                &s["bluetooth"]["codec_settings"]["effective"]["sbc_quality"],
            ),
            fact(
                "Saved LDAC quality",
                &s["bluetooth"]["codec_settings"]["requested"]["ldac_quality"],
            ),
            fact(
                "Effective LDAC quality",
                &s["bluetooth"]["codec_settings"]["effective"]["ldac_quality"],
            ),
            fact(
                "Saved LDAC ABR",
                &s["bluetooth"]["codec_settings"]["requested"]["ldac_abr"],
            ),
            fact(
                "Effective LDAC ABR",
                &s["bluetooth"]["codec_settings"]["effective"]["ldac_abr"],
            ),
            fact(
                "Quality restart pending",
                &s["bluetooth"]["codec_settings"]["pending_restart"],
            ),
            fact(
                "Optional codecs built",
                &caps["capabilities"]["bluetooth"]["optional_codecs"],
            ),
            fact(
                "Auto-eligible codecs",
                &caps["capabilities"]["bluetooth"]["codec_auto"]["eligible_codecs"],
            ),
        ],
    });
    // Audio hardware parameters (pipeline facts are added by the application)
    let mut audio = vec![
        fact(
            "Enabled formats",
            &caps["capabilities"]["audio"]["enabled_formats"],
        ),
        fact(
            "Enabled rates (Hz)",
            &caps["capabilities"]["audio"]["enabled_rates_hz"],
        ),
    ];
    for (path, v) in s["audio"]["hw_params"].as_object().into_iter().flatten() {
        audio.push(Fact::new(path.clone(), shown(v)));
    }
    out.push(DiagnosticSection {
        id: "audio",
        title: "Audio",
        facts: audio,
    });
    // CPU, memory and thermal
    let mut cpu = vec![
        fact("Sleep state", &s["power"]["sleep"]["state"]),
        fact("Sleep reason", &s["power"]["sleep"]["reason"]),
        fact("Wake reason", &s["power"]["sleep"]["wake_reason"]),
        fact("Sleep same boot", &s["power"]["sleep"]["same_boot"]),
        fact("Cores online", &s["cpu"]["online"]),
        fact("Load average", &s["cpu"]["load_average"]),
        Fact::new(
            "Memory available",
            mib_from_kib(&s["memory"]["meminfo"]["MemAvailable"]),
        ),
        Fact::new(
            "Memory total",
            mib_from_kib(&s["memory"]["meminfo"]["MemTotal"]),
        ),
        fact("Clocksource", &s["cpu"]["timer"]["clocksource"]),
        fact("High resolution", &s["cpu"]["timer"]["highres_active"]),
        fact("Tickless idle", &s["cpu"]["timer"]["no_hz_active"]),
    ];
    for c in entries(&s["cpu"]["policies"]) {
        cpu.push(Fact::new(
            format!("CPU {}", shown(&c["affected_cpus"])),
            format!(
                "{} MHz · {}",
                c["scaling_cur_freq"]
                    .as_str()
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|k| (k / 1000).to_string())
                    .unwrap_or_else(|| "?".into()),
                shown(&c["scaling_governor"])
            ),
        ));
    }
    for idle in entries(&s["cpu"]["idle"]) {
        cpu.push(Fact::new(
            format!("{} {}", shown(&idle["cpu"]), shown(&idle["name"])),
            format!(
                "{} entries · {} µs",
                shown(&idle["usage"]),
                shown(&idle["time_us"])
            ),
        ));
    }
    for zone in entries(&s["thermal"]["zones"]) {
        cpu.push(Fact::new(
            format!("{} (die)", shown(&zone["type"])),
            zone["temperature_millicelsius"]
                .as_f64()
                .map(|n| format!("{:.1} °C", n / 1000.))
                .unwrap_or_else(|| "Not reported".into()),
        ));
    }
    for process in entries(&s["memory"]["processes"]) {
        cpu.push(Fact::new("Reborn PSS", mib_from_kib(&process["pss_kib"])));
    }
    out.push(DiagnosticSection {
        id: "cpu",
        title: "CPU & Power",
        facts: cpu,
    });
    // USB
    let dma = &s["system"]["usb"]["dma"];
    let transfer = &s["system"]["usb"]["file_transfer"];
    let mut usb = vec![
        fact("File transfer", &transfer["state"]),
        fact("USB mode", &transfer["mode"]),
        fact("Transfer error", &transfer["error"]),
        fact("Advanced transfer", &s["system"]["ssh"]["state"]),
        fact("Address", &s["system"]["ssh"]["bind"]),
        fact("SFTP", &s["system"]["ssh"]["sftp"]),
        fact("Transfer path", &dma["transfer"]),
        fact("DMA errors", &dma["dma_errors"]),
        fact("DMA RX bytes", &dma["dma_rx_programmed_bytes"]),
        fact("DMA TX bytes", &dma["dma_tx_programmed_bytes"]),
        fact("PIO RX bytes", &dma["pio_rx_bytes"]),
        fact("PIO TX bytes", &dma["pio_tx_bytes"]),
    ];
    for udc in entries(&s["system"]["usb"]["udcs"]) {
        usb.insert(0, fact("Cable", &udc["state"]));
        usb.insert(1, fact("USB speed", &udc["speed"]));
    }
    out.push(DiagnosticSection {
        id: "usb",
        title: "USB",
        facts: usb,
    });
    // Update
    let u = &s["system"]["update"];
    out.push(DiagnosticSection {
        id: "update",
        title: "Update",
        facts: vec![
            fact("Journal state", &u["state"]),
            fact("Download", &u["download"]["state"]),
            fact("Offered release", &u["download"]["release_version"]),
            fact("Failure", &u["failure"]),
            fact("Download failure", &u["download"]["failure"]),
            fact("Signing key ID", &u["key_id"]),
            fact("Sequence", &u["sequence"]),
            fact("Rollback allowed", &u["rollback_allowed"]),
            Fact::new("Scope", "System root only; boot image stays manual"),
        ],
    });
    // Boot and services
    let mut boot = vec![
        fact("Boot ID", &s["record"]["boot_id"]),
        fact(
            "Previous boot",
            &s["system"]["boot_history"]["previous_boot_id"],
        ),
        fact(
            "Clean shutdown",
            &s["system"]["previous_boot_evidence"]["previous_orderly_shutdown"],
        ),
        fact("Last stage", &s["system"]["boot_history"]["last_stage"]),
        fact("Reset cause", &s["system"]["reset_cause"]),
        fact("Kernel taint", &s["system"]["kernel_taint"]),
        fact("Clock trusted", &s["system"]["time"]["tls_ready"]),
        fact("Clock source", &s["system"]["time"]["source"]),
    ];
    for (name, v) in s["readiness"].as_object().into_iter().flatten() {
        boot.push(Fact::new(
            name.clone(),
            format!("{} · {}", shown(&v["state"]), shown(&v["reason"])),
        ));
    }
    out.push(DiagnosticSection {
        id: "boot",
        title: "Boot & Services",
        facts: boot,
    });
    // Build information
    let v = &s["system"]["versions"];
    out.push(DiagnosticSection {
        id: "build",
        title: "Build Information",
        facts: vec![
            Fact::new("Reborn", reborn_core::BUILD_LABEL),
            fact("Y2Linux release", &v["release_version"]),
            fact("Build ID", &v["build_id"]),
            fact("Kernel", &s["record"]["kernel"]),
            fact("Root filesystem", &v["rootfs_version"]),
            fact("Reborn source", &v["reborn_source_commit"]),
            fact("Y2Linux source", &v["build_git_commit"]),
        ],
    });
    // Capabilities
    let mut capabilities = vec![];
    for (key, c) in caps["capabilities"].as_object().into_iter().flatten() {
        capabilities.push(Fact::new(
            key.replace('_', " "),
            format!(
                "{} · {}{}",
                if c["implemented"] != true {
                    "not implemented"
                } else if c["enabled"] == true {
                    "enabled"
                } else {
                    "disabled"
                },
                if c["qualified"] == true {
                    "qualified"
                } else {
                    "qualification pending"
                },
                if c["experimental"] == true {
                    " · experimental"
                } else {
                    ""
                }
            ),
        ));
    }
    out.push(DiagnosticSection {
        id: "capabilities",
        title: "Capabilities",
        facts: capabilities,
    });
    out
}

/// Reduce an explicit operation's record to public facts.
fn operation(r: &Value) -> OperationResult {
    let mut facts = vec![];
    for (label, key) in [
        ("State", "state"),
        ("Release", "release_version"),
        ("Archive", "path"),
        ("SHA-256", "sha256"),
        ("Redacted", "redacted"),
    ] {
        if let Some(v) = text(&r[key]) {
            facts.push(Fact::new(label, v));
        }
    }
    if r["redacted"] == true {
        facts.push(Fact::new(
            "Retrieve report",
            "Connect to your computer and copy this archive from the exports folder.",
        ));
    }
    if let Some(v) = text(&r["record"]["result"]) {
        facts.push(Fact::new("Result", v));
    }
    for m in entries(&r["measurements"]) {
        facts.push(Fact::new(
            shown(&m["operation"]),
            format!(
                "{} · {} MB/s · p95 {} ms",
                shown(&m["result"]),
                shown(&m["MB_per_second"]),
                shown(&m["p95_ms"])
            ),
        ));
    }
    if !r["wifi"].is_null() {
        facts.push(fact("Wi-Fi readiness", &r["wifi"]["state"]));
        facts.push(fact("IP address", &r["wifi"]["ip_addresses"]));
        facts.push(fact("DNS ready", &r["wifi"]["dns_ready"]));
    }
    OperationResult {
        succeeded: r["record"]["result"] != "FAILED" && r["state"] != "Failed",
        facts,
    }
}

/// A projection with no observation yet; used before the first refresh.
pub fn unobserved() -> PlatformSnapshot {
    let mut s = snapshot(&json!({}), &json!({}));
    s.observed = false;
    s
}

#[cfg(test)]
#[path = "contract_tests.rs"]
mod contract_tests;

#[cfg(test)]
#[path = "client_request_tests.rs"]
mod request_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Home's place for apps is another list's then: it must not get this one.
    #[test]
    fn without_the_platforms_apps_nothing_is_asked_and_none_are_named() {
        let answer = json!({"home": "reborn", "default_home": "reborn", "programs": [
            {"id": "clock", "name": "Clock", "version": "1",
             "role": "app", "place": "installed"}]});
        let mut asked = false;
        let named = apps_by(|| {
            asked = true;
            Ok(answer)
        });
        assert_eq!((named, asked), (None, false));
        assert_eq!(apps(), None);
    }

    #[test]
    fn apps_are_every_program_but_reborn_and_new_versions_on_a_storage() {
        let list = json!({"schema": "org.y2linux.programs/v1", "home": "shell",
            "default_home": "reborn", "programs": [
            {"id": "reborn", "name": "Reborn", "version": "1", "role": "home", "place": "image"},
            {"id": "shell", "name": "Shell", "version": "1", "role": "home", "place": "installed"},
            {"id": "maps", "name": "Maps", "version": "1", "role": "app", "place": "installed"},
            {"id": "maps", "name": "Maps", "version": "1", "role": "app", "place": "sd",
             "from": "/media/sd/Apps/maps", "installed": "1"},
            {"id": "maps", "name": "Maps", "version": "2", "role": "app", "place": "internal",
             "from": "/media/internal/music/Apps/maps", "installed": "1"}],
            "rejected": [{"from": "/media/sd/Apps/x", "reason": "manifest_invalid"}],
            "last_failure": {"schema": 1, "id": "shell", "name": "Shell", "status": null,
             "reason": "no_first_frame", "home_replaced": true}});
        let apps = apps_of(Programs::deserialize(&list).unwrap());
        let ids: Vec<_> = apps
            .apps
            .iter()
            .map(|a| (a.id.as_str(), a.version.as_str()))
            .collect();
        assert_eq!(ids, [("shell", "1"), ("maps", "1"), ("maps", "2")]);
        assert!(apps.apps[0].home && apps.apps[1].removable);
        assert_eq!(apps.other_home.as_deref(), Some("shell"));
        assert_eq!(apps.rejected, [("x".to_owned(), "Damaged".to_owned())]);
        // Given up as a home, it is still in the list (Y2Linux #207).
        let why = apps.failed.unwrap().words();
        assert_eq!(why, "Shell didn't say it was ready, so Reborn took over.");
    }

    #[test]
    fn report_progress_is_read_from_the_platform_record() {
        let live = parse_report_progress(&json!({"schema":1,"phase":"scrub","percent":41.5,
            "seconds_left":6,"destination":null}))
        .unwrap();
        assert_eq!(
            (live.step, live.percent, live.seconds_left, live.bytes_total),
            (ReportStep::Clean, 41.5, Some(6), None)
        );
        let sending = parse_report_progress(&json!({"schema":1,"phase":"upload","percent":90.0,
            "seconds_left":1,"bytes_done":250_000,"bytes_total":500_000}))
        .unwrap();
        assert_eq!(
            (sending.step, sending.bytes_done, sending.bytes_total),
            (ReportStep::Finish, Some(250_000), Some(500_000))
        );
        assert_eq!(
            parse_report_progress(&json!({"schema":1,"phase":"collect","percent":0,
                "seconds_left":null}))
            .unwrap()
            .step,
            ReportStep::Collect
        );
        assert_eq!(
            parse_report_progress(&json!({"schema":1,"phase":"save","percent":120}))
                .unwrap()
                .percent,
            100.
        );
        for bad in [
            json!({"schema":2,"phase":"scrub","percent":1}),
            json!({"schema":1,"phase":"done","percent":100}),
            json!({"schema":1,"phase":"scrub"}),
        ] {
            assert!(parse_report_progress(&bad).is_none());
        }
    }

    #[test]
    fn report_status_is_read_from_the_platform_record() {
        let state = report_state(&json!({"schema": 1, "enabled": null, "install_id": null,
            "queued": [], "last": null}))
        .unwrap();
        assert_eq!(state, ReportState::default());
        let state = report_state(&json!({"schema": 1, "enabled": true,
            "install_id": "da2c48ea-218a-40c6-b0fc-144cbff777de",
            "queued": ["a.tar.gz", "b.tar.gz"],
            "last": {"report_id": "r", "trigger": "manual", "state": "queued",
                     "created_utc": "2026-10-18T21:23:43+00:00", "bytes": 409177}}))
        .unwrap();
        assert_eq!(state.enabled, Some(true));
        assert_eq!(state.queued, 2);
        assert_eq!(state.short_id().as_deref(), Some("DA2C48EA"));
        assert_eq!(state.last.unwrap().bytes, 409177);
        // Test builds 96-98 had no upload or destinations: no upload, nowhere to save.
        assert!(!state.upload && state.destinations.is_empty());
        let state = report_state(&json!({"schema": 1, "enabled": null, "install_id": null,
            "queued": [], "upload": false, "destinations": ["internal", "sd", "usb"],
            "last": {"report_id": "r", "trigger": "manual", "state": "saved",
                     "destination": "sd", "file": "Error Reports/y2linux-report-20261019-140000.tar.gz",
                     "created_utc": "2026-10-19T12:00:00+00:00", "bytes": 401234}}))
        .unwrap();
        assert_eq!(
            state.destinations,
            [ReportDestination::Internal, ReportDestination::Sd]
        );
        assert_eq!(state.last.unwrap().destination, Some(ReportDestination::Sd));
        // Another schema is an older or newer platform: no state, no screen.
        assert!(report_state(&json!({"schema": 2})).is_none());
        assert!(report_state(&json!({"failure": "report_failed"})).is_none());
    }

    fn status() -> Value {
        json!({"schema":STATUS_SCHEMA,
            "storage":{"volumes":[
                {"path":"/data","state":"Ready","space_state":"LowSpace","available_bytes":1_000_000_000_u64,"total_bytes":6_000_000_000_u64,"uuid":"abcd"},
                {"path":"/media/sd","state":"Unavailable","reason":"not_uniquely_mounted"}]},
            "system":{"versions":{"release_version":"1.0"},
                "usb":{"udcs":[{"state":"configured"}]},"ssh":{"state":"Ready","bind":"10.42.0.1:22"},
                "update":{"state":"Idle","download":{"state":"Checked","release_version":"1.1"}}}})
    }
    fn caps() -> Value {
        json!({"schema":CAPABILITIES_SCHEMA,"capabilities":{"ota":{"implemented":true,"enabled":true},"usb_host":{"implemented":false}}})
    }

    #[test]
    fn sd_repair_answers_are_counts_and_plain_words() {
        let done = json!({"state":"Ready","repair":{"changed":{"files_shortened":2,"entries_removed":1,
            "shared_chains":0},"backup":{"saved":true}}});
        let result = sd_repair_result(&done);
        assert!(result.succeeded);
        assert!(result
            .facts
            .iter()
            .any(|f| f.label == "Files shortened" && f.value == "2"));
        assert!(result
            .facts
            .iter()
            .any(|f| f.value == "Saved on the player"));
        for (failure, words) in [
            ("repair_needs_charger_or_battery", "charger"),
            ("usb_release_failed", "computer"),
            ("unmount_busy", "Stop the music"),
            ("card_not_marked_for_repair", "No repairs needed"),
            ("errors_left", "errors remain"),
            ("repair_timed_out", "too long"),
            ("repair_may_not_finish", "on a computer"),
            ("something_new", "couldn't be repaired"),
        ] {
            assert!(sd_repair_error(failure).contains(words), "{failure}");
        }
    }

    #[test]
    fn typed_projection_presents_states_not_platform_fields() {
        let s = snapshot(&status(), &caps());
        assert!(s.observed);
        assert_eq!(s.storage.internal.state, VolumeState::LowSpace);
        assert_eq!(s.storage.internal.free_bytes, Some(1_000_000_000));
        assert_eq!(s.storage.sd, SdCard::Absent);
        // A card the platform refused after a failed check (issue #44).
        let mut refused = status();
        for v in refused["storage"]["volumes"].as_array_mut().unwrap() {
            if v["path"] == "/media/sd" {
                *v = json!({"path":"/media/sd","state":"Degraded",
                    "reason":"filesystem_check_failed","filesystem":"vfat"});
            }
        }
        assert_eq!(snapshot(&refused, &caps()).storage.sd, SdCard::NeedsRepair);
        // The same refusal after a check that only ran out of time.
        for v in refused["storage"]["volumes"].as_array_mut().unwrap() {
            if v["path"] == "/media/sd" {
                v["findings"] = json!(["timeout"]);
            }
        }
        assert_eq!(
            snapshot(&refused, &caps()).storage.sd,
            SdCard::CheckTimedOut
        );
        // Y2Linux 8.27: mounted read-only after the check; a protected healthy
        // card is Ready (writable only inside a window).
        for (fields, expected) in [
            (
                json!({"state":"Degraded","reason":"read_only","read_only_reason":"filesystem_errors"}),
                "ReadOnly",
            ),
            (
                json!({"state":"Degraded","reason":"read_only","read_only_reason":"check_timed_out"}),
                "Unchecked",
            ),
            (
                json!({"state":"Degraded","reason":"read_only","read_only_reason":"mounted_read_only"}),
                "Error",
            ),
            (
                json!({"state":"Ready","reason":null,"writable":false}),
                "Ready",
            ),
        ] {
            for v in refused["storage"]["volumes"].as_array_mut().unwrap() {
                if v["path"] == "/media/sd" {
                    *v = json!({"path":"/media/sd","available_bytes":5_u64,"free_bytes":5_u64,"total_bytes":9_u64});
                    for (k, value) in fields.as_object().unwrap() {
                        v[k] = value.clone();
                    }
                }
            }
            let sd = snapshot(&refused, &caps()).storage.sd;
            assert!(format!("{sd:?}").starts_with(expected), "{sd:?}");
            assert_eq!(
                sd.repairable(),
                matches!(expected, "ReadOnly" | "Unchecked")
            );
        }
        assert_eq!(s.usb, UsbTransfer::Developer);
        assert_eq!(
            s.update.phase,
            UpdatePhase::Available {
                version: "1.1".into()
            }
        );
        assert!(s.update.can_download && s.update.can_check && !s.update.can_install);
        assert!(s.enabled("ota") && !s.enabled("usb_host"));
        // Engineering details live only in Diagnostics.
        let usb = s.section("usb").unwrap();
        assert!(usb.facts.iter().any(|f| f.value.contains("10.42.0.1")));
    }

    #[test]
    fn internal_storage_is_y2media_when_ready_and_y2data_before_provisioning() {
        let data = json!({"path":"/data","state":"Ready","space_state":"Normal","available_bytes":200_u64,"total_bytes":800_u64});
        let media = |state: &str| json!({"path":"/media/internal","state":state,"space_state":"Normal","available_bytes":5_000_u64,"total_bytes":5_400_u64});
        let status = |volumes: Vec<Value>| json!({"storage":{"volumes":volumes}});
        let ready = storage(&status(vec![data.clone(), media("Ready")]));
        assert_eq!(ready.internal.free_bytes, Some(5_000));
        assert_eq!(ready.internal.total_bytes, Some(5_400));
        // Not provisioned, failed or absent: the Y2DATA music folder still backs internal storage.
        for volumes in [
            vec![data.clone()],
            vec![data.clone(), media("Failed")],
            vec![data.clone(), media("Unavailable")],
        ] {
            let fallback = storage(&status(volumes));
            assert_eq!(fallback.internal.free_bytes, Some(200));
            assert_eq!(fallback.internal.total_bytes, Some(800));
        }
    }

    #[test]
    fn optional_absent_and_unknown_fields_stay_unknown_not_invented() {
        let s = snapshot(&json!({"schema":STATUS_SCHEMA}), &json!({}));
        assert_eq!(s.storage.internal.state, VolumeState::Unknown);
        assert_eq!(s.storage.sd, SdCard::Unknown);
        assert_eq!(s.usb, UsbTransfer::Unknown);
        assert_eq!(s.update.phase, UpdatePhase::Unknown);
        assert!(!s.update.can_check, "no capability, no action");
        assert!(!unobserved().observed);
    }

    #[test]
    fn update_states_and_failures_become_user_states() {
        let mut v = status();
        v["system"]["update"] = json!({"state":"Queued"});
        let u = update(&v, true);
        assert_eq!(u.phase, UpdatePhase::ReadyToInstall);
        assert!(u.can_install && u.can_cancel && !u.can_check);
        assert_eq!(u.queued_version, None);
        // The queued package's version, from the core's journal (Y2Reborn #192).
        v["system"]["update"] = json!({"state":"Queued","release_version":"1.0.0-beta.9.3.43"});
        assert_eq!(
            update(&v, true).queued_version.as_deref(),
            Some("1.0.0-beta.9.3.43")
        );
        v["system"]["update"] =
            json!({"state":"Idle","download":{"state":"Checked","release_version":"1.0"}});
        assert_eq!(update(&v, true).phase, UpdatePhase::UpToDate);
        v["system"]["update"] = json!({"state":"Idle","download":{"state":"Failed","failure":"clock_or_entropy_not_ready_for_TLS"}});
        assert_eq!(
            update(&v, true).phase,
            UpdatePhase::Failed(UpdateProblem::NeedsNetwork)
        );
        // A check made before Wi-Fi reconnected (Y2Linux 8.15 waits, then says so).
        assert_eq!(
            update_problem("network_not_online"),
            UpdateProblem::NeedsNetwork
        );
        // A failed check keeps the release already offered: Update Now stays.
        v["system"]["update"] = json!({"state":"Idle","download":{"state":"Checked","release_version":"9.9","last_check_failure":"<urlopen error timed out>"}});
        assert!(matches!(
            update(&v, true).phase,
            UpdatePhase::Available { ref version } if version == "9.9"
        ));
        assert_eq!(
            update_problem("exactly_one_local_package_or_HTTPS_manifest_required"),
            UpdateProblem::NoUpdateSource
        );
        assert!(!update(&v, false).can_check);
    }

    #[test]
    fn full_system_update_progress_restore_and_power_gate() {
        let mut v = status();
        v["system"]["update"] = json!({"state":"Idle","download":{"state":"Checking"}});
        assert_eq!(update(&v, true).phase, UpdatePhase::Checking);
        v["system"]["update"] = json!({"state":"Idle","download":{"state":"Checked",
            "release_version":"1.2","download_bytes":57_000_000_u64}});
        let u = update(&v, true);
        assert_eq!(
            u.phase,
            UpdatePhase::Available {
                version: "1.2".into()
            }
        );
        assert_eq!(u.download_bytes, Some(57_000_000));
        assert_eq!(u.offered_sequence, None);
        // Update Now pins the release on offer by its sequence (Y2Reborn #192).
        v["system"]["update"]["download"]["sequence"] = json!(19900);
        assert_eq!(update(&v, true).offered_sequence, Some(19900));
        v["system"]["update"] = json!({"state":"Idle","download":{"state":"Staging"}});
        assert_eq!(update(&v, true).phase, UpdatePhase::Downloading);
        assert_eq!(update(&v, true).offered_sequence, None);
        v["system"]["update"] = json!({"state":"RollbackPending"});
        assert_eq!(update(&v, true).phase, UpdatePhase::Restoring);
        v["system"]["update"] = json!({"state":"PendingHealth"});
        assert_eq!(update(&v, true).phase, UpdatePhase::Installing);
        assert_eq!(
            update_problem("update_needs_charger_or_half_battery"),
            UpdateProblem::NeedsCharge
        );
        for (state, want) in [
            ("Ready", RadioFirmware::Ready),
            ("Missing", RadioFirmware::Missing),
            ("Failed", RadioFirmware::Failed),
            ("odd", RadioFirmware::Unknown),
        ] {
            let s = json!({"system":{"radio_firmware":{"state":state}}});
            assert_eq!(radio_firmware(&s), want);
        }
        assert_eq!(radio_firmware(&json!({})), RadioFirmware::Unknown);
        // STORAGE-SETUP and #39 hints.
        let status = json!({"storage":{"internal_setup":{"state":"Waiting","files":541,"bytes":21_000_000_u64}},
            "system":{"radio_firmware":{"state":"Missing","location":"internal","reason":"no_space"}}});
        assert_eq!(
            internal_setup(&status),
            InternalSetup::Waiting {
                files: 541,
                bytes: 21_000_000
            }
        );
        let s = snapshot(&status, &json!({}));
        assert!(s.firmware_in_internal && s.firmware_no_space);
        assert_eq!(
            internal_setup(&json!({"storage":{"internal_setup":{"state":"Done","kept":3}}})),
            InternalSetup::Done { kept: 3 }
        );
        assert_eq!(internal_setup(&json!({})), InternalSetup::Unknown);
        for (reason, wait) in [
            ("battery_low", SetupWait::Battery),
            ("battery_unknown", SetupWait::Battery),
            ("update_in_progress", SetupWait::Restart),
        ] {
            let s = json!({"storage":{"internal_setup":{"state":"Pending","reason":reason}}});
            assert_eq!(internal_setup(&s), InternalSetup::Pending(wait));
        }
        // Never offered for erasing: the platform refuses.
        let unreadable = json!({"state":"Waiting","reason":"old_storage_unreadable","files":0});
        let s = json!({"storage":{"internal_setup":unreadable}});
        assert_eq!(
            internal_setup(&s),
            InternalSetup::Pending(SetupWait::Unreadable)
        );
        // A cancelled queue followed by a check: the newer release is offered.
        v["system"]["update"] = json!({"state":"Failed","failure":"owner cancelled before installation",
            "download":{"state":"Checked","release_version":"1.0.0-platform-v1-power-final-candidate.49"}});
        let u = update(&v, true);
        assert!(matches!(u.phase, UpdatePhase::Available { .. }) && u.can_download);
        v["system"]["update"] =
            json!({"state":"Failed","failure":"owner cancelled before installation"});
        assert_eq!(update(&v, true).phase, UpdatePhase::Unknown);
        // A real failure still shows until a later check.
        v["system"]["update"] = json!({"state":"Failed","failure":"verification failed: hash"});
        assert_eq!(
            update(&v, true).phase,
            UpdatePhase::Failed(UpdateProblem::VerificationFailed)
        );
        let live = parse_download(
            &json!({"schema":1,"phase":"download","bytes_done":25,"bytes_total":100,
                "speed_bytes_per_s":3_300_000,"seconds_left":12}),
            None,
        )
        .unwrap();
        assert_eq!(
            (live.verifying, live.speed_bytes_per_s, live.seconds_left),
            (false, Some(3_300_000), Some(12))
        );
        assert_eq!(live.release, None);
        let live = parse_download(
            &json!({"schema":1,"phase":"download","release_version":"1.0.0-beta.9.3.43",
                "bytes_done":25,"bytes_total":100}),
            None,
        )
        .unwrap();
        assert_eq!(live.release.as_deref(), Some("1.0.0-beta.9.3.43"));
        assert!((live.fraction() - 0.25).abs() < 1e-6);
        let checking = parse_download(
            &json!({"schema":1,"phase":"verify","bytes_done":100,"bytes_total":100,
                "speed_bytes_per_s":null,"seconds_left":null}),
            Some("42 check\n"),
        )
        .unwrap();
        assert_eq!(
            (
                checking.verifying,
                checking.check_percent,
                checking.seconds_left
            ),
            (true, Some(42), None)
        );
        // Since Beta 8.3 the check line also carries the seconds left.
        let timed = parse_download(
            &json!({"schema":1,"phase":"verify","bytes_done":100,"bytes_total":100,
                "speed_bytes_per_s":null,"seconds_left":null}),
            Some("42 check 6\n"),
        )
        .unwrap();
        assert_eq!(
            (timed.check_percent, timed.seconds_left),
            (Some(42), Some(6))
        );
        // Finished, failed or foreign records are not a running download.
        for phase in ["done", "failed", "other"] {
            assert!(parse_download(
                &json!({"schema":1,"phase":phase,"bytes_done":1,"bytes_total":1}),
                None
            )
            .is_none());
        }
        v["system"]["update"] = json!({"state":"Idle","download":{"state":"Failed",
            "failure":"update_data_space_reserve","needed_bytes":280_100_000u64}});
        let u = update(&v, true);
        assert_eq!(
            (u.phase, u.space_needed_mb),
            (
                UpdatePhase::Failed(UpdateProblem::NotEnoughSpace),
                Some(281)
            )
        );
        assert_eq!(
            update_problem("RECOVERY holds no Y2 recovery image"),
            UpdateProblem::NeedsComputer
        );
    }

    #[test]
    fn an_sd_card_lent_to_the_computer_is_on_the_computer_and_the_switch_is_read() {
        let mut v = status();
        v["record"]["boot_id"] = json!("this-boot");
        assert_eq!(
            snapshot(&v, &json!({})).sd_disk,
            None,
            "a platform without the drive"
        );
        v["system"]["usb"]["file_transfer"] = json!({"schema":"org.y2linux.usb-transfer/v1",
            "boot_id":"this-boot","mode":"mtp","state":"Ready",
            "sd_disk":{"enabled":true,"state":"Lent","reason":null}});
        assert_eq!(storage(&v).sd, SdCard::OnComputer);
        assert_eq!(snapshot(&v, &json!({})).sd_disk, Some(true));
        v["system"]["usb"]["file_transfer"]["sd_disk"] =
            json!({"enabled":true,"state":"Kept","reason":"computer_ejected"});
        assert_ne!(storage(&v).sd, SdCard::OnComputer);
        // Another boot's receipt says nothing about this boot's card.
        v["system"]["usb"]["file_transfer"]["boot_id"] = json!("old-boot");
        v["system"]["usb"]["file_transfer"]["sd_disk"]["state"] = json!("Lent");
        assert_ne!(storage(&v).sd, SdCard::OnComputer);
    }

    #[test]
    fn mtp_state_and_refresh_require_current_boot_receipt() {
        let mut v = status();
        v["record"]["boot_id"] = json!("this-boot");
        v["system"]["usb"]["file_transfer"] = json!({"schema":"org.y2linux.usb-transfer/v1","boot_id":"this-boot","mode":"mtp","state":"Ready","refresh_generation":9});
        assert_eq!(usb(&v), UsbTransfer::Ready);
        assert_eq!(usb_refresh_generation(&v), 9);
        v["system"]["usb"]["file_transfer"]["state"] = json!("Copying");
        assert_eq!(usb(&v), UsbTransfer::Copying);
        v["system"]["usb"]["file_transfer"]["error"] = json!(28);
        assert_eq!(usb(&v), UsbTransfer::Error);
        v["system"]["usb"]["file_transfer"]["boot_id"] = json!("old-boot");
        assert_eq!(usb(&v), UsbTransfer::Developer);
        assert_eq!(usb_refresh_generation(&v), 0);
    }
    #[test]
    fn usb_cable_and_service_states() {
        let mut v = status();
        v["system"]["usb"]["udcs"] = json!([{"state":"not attached"}]);
        assert_eq!(usb(&v), UsbTransfer::Disconnected);
        v["system"]["usb"]["udcs"] = json!([{"state":"configured"}]);
        v["system"]["ssh"]["state"] = json!("Starting");
        assert_eq!(usb(&v), UsbTransfer::Starting);
        v["system"]["ssh"]["state"] = json!("Failed");
        assert_eq!(usb(&v), UsbTransfer::Error);
    }

    #[test]
    fn malformed_future_and_oversize_records_fail_closed() {
        assert!(schema(json!({"schema":"v2"}), STATUS_SCHEMA).is_err());
        assert!(run(
            "/bin/sh",
            &["-c", "printf '[]'"],
            Duration::from_secs(1),
            false
        )
        .is_err());
        assert!(run(
            "/bin/sh",
            &["-c", "head -c 1048577 /dev/zero"],
            Duration::from_secs(1),
            false
        )
        .is_err());
    }

    #[test]
    fn failed_health_is_observation_and_commands_have_deadlines() {
        let value = run(
            "/bin/sh",
            &[
                "-c",
                "printf '{\"schema\":\"org.y2linux.health/v1\",\"state\":\"FAILED\"}'; exit 1",
            ],
            Duration::from_secs(1),
            false,
        )
        .unwrap();
        assert_eq!(health(&value).0, HealthLevel::Failed);
        assert!(run("/bin/sleep", &["2"], Duration::from_millis(40), false).is_err());
    }

    #[test]
    fn usb_now_follows_the_cable_and_the_receipt_without_a_status_call() {
        let root = std::env::temp_dir().join(format!("reborn-usb-now-{}", std::process::id()));
        let udc = root.join("udc/musb-hdrc.4.auto");
        fs::create_dir_all(&udc).unwrap();
        let (receipt, boot) = (root.join("usb-transfer.json"), root.join("boot_id"));
        fs::write(&boot, "this-boot\n").unwrap();
        let state = |s: &str| fs::write(udc.join("state"), s).unwrap();
        let ready = |b: &str| {
            fs::write(
                &receipt,
                json!({"schema":"org.y2linux.usb-transfer/v1","boot_id":b,"mode":"mtp","state":"Ready"})
                    .to_string(),
            )
            .unwrap()
        };
        let now = || usb_from(&root.join("udc"), &receipt, &boot);
        state("configured\n");
        ready("this-boot");
        assert_eq!(now(), UsbTransfer::Ready);
        state("not attached\n");
        assert_eq!(now(), UsbTransfer::Disconnected);
        // A receipt of an earlier boot is not this connection.
        state("configured\n");
        ready("earlier-boot");
        assert_eq!(now(), UsbTransfer::Starting);
        fs::write(
            &receipt,
            json!({"schema":"org.y2linux.usb-transfer/v1","boot_id":"this-boot","mode":"mtp","state":"Copying"})
                .to_string(),
        )
        .unwrap();
        assert_eq!(now(), UsbTransfer::Copying);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cancel_stops_an_abortable_download_and_reports_its_answer() {
        // Stands in for `update stage`: SIGTERM makes it answer and exit.
        let script = "trap 'printf \"{\\\"state\\\":\\\"Failed\\\",\\\"failure\\\":\\\"download_cancelled\\\"}\"; exit 1' TERM; \
                      sleep 5 >/dev/null & wait";
        let started = Instant::now();
        let abort = thread::spawn(|| {
            thread::sleep(Duration::from_millis(150));
            abort_download();
        });
        let result = run("/bin/sh", &["-c", script], Duration::from_secs(10), true);
        abort.join().unwrap();
        assert_eq!(result.unwrap_err(), "download_cancelled");
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(!ABORT_DOWNLOAD.load(Ordering::SeqCst));
    }

    #[test]
    fn an_install_is_given_the_time_the_platform_gives_it() {
        // Y2Linux service/update/apply.rs: rollback 15 s, prepare 120 s, then the restart.
        let platform = 15 + 120;
        assert!(INSTALL_LIMIT > platform + 10, "{INSTALL_LIMIT}");
    }
    #[test]
    fn a_slow_download_is_given_the_time_the_platform_gives_it() {
        // 120 s for each MiB of a 57 MiB release (Y2Linux, update/staging.rs).
        assert!(STAGE_LIMIT > Duration::from_secs(57 * 120));
        assert!(poll(Duration::ZERO) <= Duration::from_millis(20));
        assert!(poll(Duration::from_secs(60)) >= Duration::from_millis(250));
    }

    #[test]
    fn a_cancel_and_a_changed_release_are_named_not_failures() {
        // Both read "Couldn't complete that" before: the runtime never saw the platform's code.
        assert_eq!(update_stage_error("download_cancelled"), UPDATE_CANCELLED);
        assert_eq!(
            update_stage_error("update_release_changed"),
            UPDATE_RELEASE_CHANGED
        );
        assert_eq!(
            update_stage_error("update_release_withdrawn"),
            UPDATE_RELEASE_WITHDRAWN
        );
        assert_eq!(
            update_stage_error("update_data_space_reserve"),
            friendly_error("update_data_space_reserve")
        );
    }

    #[test]
    fn errors_are_user_language_and_never_echo_service_text() {
        assert!(friendly_error("wrong_key").contains("password"));
        assert!(friendly_error("dhcp_timeout").contains("IP address"));
        assert!(friendly_error("dns_unavailable").contains("DNS settings"));
        assert!(friendly_error("update_in_progress").contains("already running"));
        assert!(friendly_error("release_URL_without_tag").contains("Use a computer"));
        for lost in ["<urlopen error timed out>", "curl ended by a signal"] {
            assert!(!friendly_error(lost).contains("computer"), "{lost}");
        }
        let raw = friendly_error("org.bluez.Error.Failed private details");
        assert!(!raw.contains("org.bluez") && !raw.contains("private"));
    }

    #[test]
    fn a_failed_update_check_names_its_cause() {
        // The failure texts `y2-platform update check` prints (Y2Linux `download.rs`).
        // The clock case was seen on the player: Wi-Fi joined, the first NTP sync 30 s later.
        let words = |raw| update_check_error(raw);
        assert!(words("clock_or_entropy_not_ready_for_TLS").contains("clock to sync"));
        assert!(words("network_not_online").contains("No internet connection"));
        assert!(words("update_in_progress").contains("already running"));
        assert!(words("update_already_pending").contains("ready to install"));
        assert!(words("timed out").contains("took too long"));
        assert!(words("timeout").contains("took too long"));
        assert!(
            words("<urlopen error [Errno -3] Temporary failure in name resolution>")
                .contains("DNS settings")
        );
        assert!(
            words("[SSL] TLS handshake or certificate check failed (curl 60)")
                .contains("secure connection")
        );
        assert!(words("HTTP Error 503: Service Unavailable").contains("didn't answer"));
        assert!(words("manifest_signature_invalid").contains("couldn't be verified"));
        // What stays unknown still says where it failed, and never echoes service text.
        for raw in [
            "[Errno 111] Connection refused",
            "curl exit 7",
            "weird private detail",
        ] {
            let text = words(raw);
            assert!(
                text.starts_with("Couldn't reach the update server"),
                "{raw}"
            );
            assert!(!text.contains("private") && !text.contains("curl"));
        }
    }

    #[test]
    fn diagnostics_name_the_negotiated_storage_mode() {
        let v = json!({"storage":{"controllers":[
            {"name":"11230000.mmc","cap_hz":200000000,"actual_hz":200000000,
             "transport_errors":0,"fallbacks":0,
             "mode":{"level":"HS200","ceiling":"HS200","width":8,"actual_hz":200000000,
                     "signal_mv":1800,"card_level":"HS200","card_caps":87,"tuning":"pass",
                     "tuning_runs":1,"verify":"pass","crc_events":0,"timeout_events":2,
                     "controller_events":0,"tuning_events":0,"voltage_events":0,
                     "verify_events":0,"fallbacks":0}},
            {"name":"11240000.mmc","cap_hz":50000000,"actual_hz":50000000,
             "transport_errors":0,"fallbacks":0,"mode":null}]}});
        let sections = diagnostics(&v, &json!({}));
        let facts = &sections.iter().find(|s| s.id == "storage").unwrap().facts;
        let get = |label: &str| {
            facts
                .iter()
                .find(|f| f.label == label)
                .map(|f| f.value.clone())
                .unwrap()
        };
        assert_eq!(
            get("eMMC mode"),
            "HS200 · 8-bit · 200 MHz · 1800 mV · ceiling HS200"
        );
        assert_eq!(get("eMMC card"), "supports HS200 · caps 0x57");
        assert_eq!(get("eMMC tuning"), "pass · runs 1 · readback pass");
        assert!(get("eMMC faults").contains("timeout 2"));
        // An older kernel without the mode record keeps the clock summary.
        assert!(get("SD").starts_with("cap 50000000 Hz"));
    }
}

#[cfg(test)]
mod feature_completion_tests {
    use super::*;

    #[test]
    fn sleep_preparation_and_waking_are_typed_and_legacy_restoring_is_supported() {
        for (state, expected) in [
            ("requested", SleepPhase::SleepRequested),
            ("preparing", SleepPhase::SleepPreparing),
            ("waking", SleepPhase::Waking),
            ("restoring", SleepPhase::Waking),
        ] {
            assert_eq!(
                sleep(&json!({"schema":"org.y2linux.sleep/v1","state":state})).phase,
                expected
            );
        }
    }

    #[test]
    fn sleep_requires_complete_same_boot_restoration_and_names_refusal() {
        let mut v = json!({"schema":"org.y2linux.sleep/v1", "state":"refused", "reason":"physical_qualification_required"});
        assert_eq!(sleep(&v).phase, SleepPhase::SleepRefused);
        assert_eq!(sleep(&v).problem, Some(SleepProblem::QualificationPending));
        v["state"] = json!("restored");
        assert_eq!(sleep(&v).phase, SleepPhase::RestoreFailed);
        v["same_boot"] = json!(true);
        v["kernel_completed"] = json!(true);
        v["reason"] = Value::Null;
        v["wake_reason"] = json!("rtc");
        assert_eq!(
            sleep(&v),
            SleepState {
                phase: SleepPhase::Restored,
                same_boot: Some(true),
                wake: WakeReason::Rtc,
                problem: None
            }
        );
        v["same_boot"] = json!(false);
        assert_eq!(sleep(&v).phase, SleepPhase::RestoreFailed);
        v["schema"] = json!("org.y2linux.sleep/v2");
        assert_eq!(sleep(&v), SleepState::default());
    }

    #[test]
    fn a_wake_during_preparation_is_a_wake_not_a_busy_player() {
        let v = json!({"schema":"org.y2linux.sleep/v1", "state":"refused",
            "reason":"wake_event_in_progress", "same_boot":true});
        let s = sleep(&v);
        assert_eq!(s.phase, SleepPhase::Restored);
        assert_eq!(s.wake, WakeReason::Power);
        assert_eq!(s.problem, None);
        let busy = json!({"schema":"org.y2linux.sleep/v1", "state":"refused",
            "reason":"sleep_operation_in_progress"});
        assert_eq!(sleep(&busy).problem, Some(SleepProblem::Busy));
        let kernel = json!({"schema":"org.y2linux.sleep/v1", "state":"refused",
            "reason":"kernel_suspend_refused"});
        assert_eq!(sleep(&kernel).problem, Some(SleepProblem::Other));
        let given_up = json!({"schema":"org.y2linux.sleep/v1", "state":"refused",
            "reason":"sleep_retries_exhausted"});
        assert_eq!(
            sleep(&given_up).problem,
            Some(SleepProblem::RetriesExhausted)
        );
        for reason in ["sleep_recovery_required", "refused_sleep_recovery_required"] {
            let blocked = json!({"schema":"org.y2linux.sleep/v1", "state":"refused",
                "reason":reason});
            assert_eq!(
                sleep(&blocked).problem,
                Some(SleepProblem::RecoveryRequired)
            );
        }
    }

    #[test]
    fn quality_settings_keep_saved_and_effective_values_separate() {
        let v = json!({"schema":"org.y2linux.codec-settings/v1",
            "requested":{"ldac_quality":"high","ldac_abr":true,"sbc_quality":"xq"},
            "effective":{"ldac_quality":"standard","ldac_abr":false,"sbc_quality":"high"},
            "supported":{"ldac_quality":["mobile","standard","high"],"ldac_abr":true,"sbc_quality":["high","xq","xq+"]},
            "pending_restart":true});
        let q = bluetooth_quality(&v);
        assert!(q.pending_restart && q.ldac_supported && q.abr_supported);
        assert!(!q.aac_supported && q.requested_aac.is_none());
        let aac = json!({"schema":"org.y2linux.codec-settings/v1",
            "requested":{"aac_quality":"high","aac_abr":false},
            "supported":{"aac_quality":["standard","high"],"aac_abr":true}});
        let a = bluetooth_quality(&aac);
        assert!(a.aac_supported && a.aac_abr_supported);
        assert_eq!(
            a.requested_aac,
            Some(reborn_core::platform::AacQuality::High)
        );
        assert_eq!(a.requested_aac_abr, Some(false));
        // Y2Linux #99: SBC's auto rate, read like AAC's.
        let sbc = json!({"schema":"org.y2linux.codec-settings/v1",
            "requested":{"sbc_abr":false},"supported":{"sbc_abr":true}});
        let s = bluetooth_quality(&sbc);
        assert!(s.sbc_abr_supported && s.requested_sbc_abr == Some(false));
        assert_eq!(q.requested_quality, Some(LdacQuality::High));
        assert_eq!(q.effective_quality, Some(LdacQuality::Standard));
        assert_eq!(q.requested_abr, Some(true));
        assert_eq!(q.effective_abr, Some(false));
        assert_eq!(bluetooth_quality(&json!({})), BluetoothQuality::default());
    }

    #[test]
    fn export_failure_is_not_reported_as_complete_and_retrieval_is_explained() {
        let failed = operation(&json!({"state":"Failed","failure":"disk_full"}));
        assert!(!failed.succeeded);
        let success = operation(
            &json!({"state":"Complete","redacted":true,"path":"/data/exports/report.tar.gz"}),
        );
        assert!(success.succeeded);
        assert!(success.facts.iter().any(|f| f.label == "Retrieve report"));
        assert!(success
            .facts
            .iter()
            .any(|f| f.label == "Archive" && f.value == "/data/exports/report.tar.gz"));
    }
}

#[cfg(test)]
mod update_source_tests {
    use super::*;

    #[test]
    fn a_release_that_went_back_is_named_until_the_next_one() {
        let read = |state: &str, download: serde_json::Value| {
            let update = serde_json::json!({"state": state, "sequence": 23103,
                "release_version": "1.1.0", "previous_sequence": 23102,
                "failure": "owner/health requested restore", "by": "health",
                "download": download});
            super::update(&serde_json::json!({"system": {"update": update}}), true)
        };
        let none = serde_json::Value::Null;
        let failed = reborn_core::platform::FailedUpdate {
            sequence: 23103,
            version: Some("1.1.0".into()),
        };
        assert_eq!(
            read("RolledBack", none.clone()).went_back,
            Some(failed.clone())
        );
        // A check afterwards does not take it away.
        let offer = serde_json::json!({"state": "Checked", "sequence": 23103,
            "release_version": "1.1.0"});
        let u = read("RolledBack", offer);
        assert_eq!(
            (u.went_back, u.offered_sequence),
            (Some(failed), Some(23103))
        );
        for state in ["Idle", "Queued", "PendingHealth", "Acknowledged", "Failed"] {
            assert_eq!(read(state, none.clone()).went_back, None, "{state}");
        }
    }

    /// Restore Previous System ends in the same state as a failed update; `by` tells them apart.
    #[test]
    fn a_way_back_the_owner_chose_is_not_a_failed_update() {
        for (by, failed, unknown) in [
            (json!("health"), true, false),
            (json!("owner"), false, false),
            (json!(null), false, true),
            (json!("another"), false, true),
            (json!(5), false, true),
        ] {
            let update = json!({"state": "RolledBack", "sequence": 23103, "by": by,
                "release_version": "1.1.0", "failure": "interrupted update"});
            let u = super::update(&json!({"system": {"update": update}}), true);
            assert_eq!(
                (u.went_back.is_some(), u.restored.is_some()),
                (failed, unknown),
                "{by}"
            );
        }
    }

    #[test]
    fn the_daily_check_and_what_a_version_lacks_are_read() {
        let read = |more: Value| {
            let mut u = json!({"schema": 1, "state": "Idle"});
            u.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            let u = update(&json!({"system": {"update": u}}), true);
            (u.daily_on, u.daily_agreed, u.loses)
        };
        assert_eq!(read(json!({})), (false, false, vec![]));
        assert_eq!(
            read(json!({"daily_check": {"on": false, "agreed": true}})),
            (false, true, vec![])
        );
        let checked = |loses: Value| {
            json!({"daily_check": {"on": true, "agreed": true},
                   "download": {"schema": 1, "state": "Checked", "loses": loses}})
        };
        assert_eq!(
            read(checked(json!([
                "launcher", "aptx", "lastfm", "reports", "sync", "new"
            ])))
            .2,
            [
                PrivatePart::Launcher,
                PrivatePart::Aptx,
                PrivatePart::LastFm,
                PrivatePart::Reports,
                PrivatePart::Sync,
                PrivatePart::Other
            ]
        );
        assert_eq!(read(checked(json!([]))), (true, true, vec![]));
    }

    #[test]
    fn a_refused_update_says_why() {
        let no_index = "update_release_index_missing";
        assert_eq!(update_problem(no_index), UpdateProblem::VerificationFailed);
        assert_eq!(update_check_error(no_index), UPDATE_NO_INDEX);
        assert_eq!(update_stage_error(no_index), UPDATE_NO_INDEX);
        let other_key = "update_source_other_key";
        assert_eq!(update_problem(other_key), UpdateProblem::VerificationFailed);
        for error in [other_key, "update_loses_private_parts"] {
            let said = update_stage_error(error);
            assert!(said.contains("Nothing was"), "{said}");
        }
        assert!(update_check_error(other_key).contains("source"));
        // The server was reached; what it said is older than what this player saw.
        let replay = "release index replay refused";
        assert!(update_check_error(replay).contains("older"));
        assert_eq!(update_problem(replay), UpdateProblem::VerificationFailed);
        assert!(friendly_error("update_daily_needs_yes").contains("confirm"));
    }

    #[test]
    fn only_sources_that_can_be_asked_for_are_shown() {
        let read = |sources: Value| {
            let status =
                json!({"system": {"update": {"schema": 1, "state": "Idle", "sources": sources}}});
            let shown = update(&status, true).sources;
            shown
                .into_iter()
                .map(|s| (s.from, s.title, s.chosen, s.one_way))
                .collect::<Vec<_>>()
        };
        let place = |id: &str, chosen: bool| {
            let one_way = id == "upstream";
            json!({"id": id, "title": id, "chosen": chosen, "one_way": one_way})
        };
        assert_eq!(
            read(json!([place("fork", true), place("upstream", false)])),
            [
                (UpdateFrom::Fork, "fork".to_owned(), true, false),
                (UpdateFrom::Upstream, "upstream".to_owned(), false, true)
            ]
        );
        assert!(read(json!(null)).is_empty() && read(json!("fork")).is_empty());
        assert_eq!(
            read(json!([place("fork", true), place("else", false)])).len(),
            1
        );
    }
}
