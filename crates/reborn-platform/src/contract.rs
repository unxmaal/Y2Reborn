//! Versioned platform policy and application readiness. Hardware still belongs
//! to standard Linux interfaces; absent capabilities never become implicit true.
#![forbid(unsafe_code)]
use crate::client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
    time::{Duration, Instant},
};
use y2p_contract::request::{self, Output, Request};
use y2p_contract::sleep::AwakeReason;

#[derive(Debug, Deserialize)]
pub struct Capability {
    #[serde(default)]
    pub implemented: bool,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub qualified: bool,
    #[serde(default)]
    pub experimental: bool,
    #[serde(flatten)]
    pub details: BTreeMap<String, Value>,
}
#[derive(Debug, Deserialize)]
pub struct Capabilities {
    pub schema: String,
    pub capabilities: BTreeMap<String, Capability>,
}
fn parse(raw: &[u8]) -> Result<Capabilities, String> {
    if raw.len() > 65536 {
        return Err("platform capability size limit".into());
    }
    let value: Capabilities = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    if value.schema != y2p_contract::schema::CAPABILITIES {
        return Err("unsupported platform capability schema".into());
    }
    Ok(value)
}
pub fn capabilities() -> Result<Capabilities, String> {
    let mut raw = Vec::new();
    fs::File::open("/etc/y2linux/capabilities.json")
        .map_err(|e| e.to_string())?
        .take(65537)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    parse(&raw)
}

/// Called only after the actual first KMS frame and creation of runtime workers.
/// The platform independently checks this PID generation and responsive health.
pub fn application_ready() -> Result<(), String> {
    if !Path::new("/etc/y2linux/platform-contract").exists() {
        return Ok(());
    }
    match teller() {
        Some(teller) => teller.ready(),
        None => write_ready(Path::new(RUN)),
    }
    .map_err(|e| e.to_string())
}

/// Tell the platform why the player is awake and where it plays; nobody waits for it.
pub(crate) fn tell_awake(reason: AwakeReason, output: &str) -> io::Result<()> {
    match teller() {
        Some(teller) => teller.awake(reason, output),
        None => write_awake(Path::new(RUN), reason, output),
    }
}

fn write_awake(run: &Path, reason: AwakeReason, output: &str) -> io::Result<()> {
    crate::power::publish_awake_at(&run.join("awake.json"), reason, output)
}

fn write_ready(run: &Path) -> io::Result<()> {
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let stat = fs::read_to_string("/proc/self/stat")?;
    let ticks: u64 = stat
        .rsplit_once(") ")
        .and_then(|(_, fields)| fields.split_whitespace().nth(19))
        .and_then(|ticks| ticks.parse().ok())
        .ok_or_else(|| io::Error::other("invalid process start"))?;
    let ready = json!({"schema":1,"boot_id":boot.trim(),"pid":std::process::id(),
        "start_ticks":ticks,"first_frame":true,"monotonic_s":crate::native::monotonic_seconds()});
    reborn_core::atomic_write(
        &run.join("application-ready.json"),
        &serde_json::to_vec(&ready)?,
    )
}

/// The platform's folder.
const RUN: &str = "/run/y2";
/// Before the first picture is reported again; twice as long each time, up to `LONGEST`.
const PAUSE: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(10);

fn longer(pause: Duration) -> Duration {
    (pause * 2).min(LONGEST)
}

/// What the platform has not been told yet: of the awake reasons only the latest.
#[derive(Default)]
struct Untold {
    ready: bool,
    awake: Option<(AwakeReason, String)>,
}

#[derive(Default)]
struct News {
    untold: Mutex<Untold>,
    more: Condvar,
}

impl News {
    /// Held for a moment only, never over a request.
    fn untold(&self) -> MutexGuard<'_, Untold> {
        self.untold.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Hands news to the thread that sends it.
struct Teller {
    news: Arc<News>,
}

/// None if the thread could not be started: the player then writes the files at once.
fn teller() -> Option<&'static Teller> {
    static TELLER: OnceLock<Option<Teller>> = OnceLock::new();
    TELLER
        .get_or_init(|| Teller::start(request::SOCKET.into(), RUN.into()).ok())
        .as_ref()
}

impl Teller {
    fn start(socket: String, run: PathBuf) -> io::Result<Teller> {
        let news = Arc::<News>::default();
        let own = news.clone();
        thread::Builder::new()
            .name("platform-tell".into())
            .spawn(move || work(&own, &socket, &run))?;
        Ok(Teller { news })
    }

    fn ready(&self) -> io::Result<()> {
        self.news.untold().ready = true;
        self.news.more.notify_one();
        Ok(())
    }

    fn awake(&self, reason: AwakeReason, output: &str) -> io::Result<()> {
        self.news.untold().awake = Some((reason, output.into()));
        self.news.more.notify_one();
        Ok(())
    }
}

/// Send what there is, and sleep without an end when there is nothing.
fn work(news: &News, socket: &str, run: &Path) {
    // When the first picture is reported (again), and how long to wait after that.
    let mut report: Option<(Instant, Duration)> = None;
    loop {
        let mut untold = news.untold();
        if std::mem::take(&mut untold.ready) {
            report = Some((Instant::now(), PAUSE));
        }
        let left = report.map(|(at, _)| at.saturating_duration_since(Instant::now()));
        if let Some((_, pause)) = report.filter(|_| left == Some(Duration::ZERO)) {
            drop(untold);
            let told = match tell(socket, &Request::Ready) {
                Told::Taken => true,
                Told::Refused => false,
                Told::Unheard => write_ready(run).is_ok(),
            };
            report = (!told).then(|| (Instant::now() + pause, longer(pause)));
        } else if let Some((reason, output)) = untold.awake.take() {
            drop(untold);
            let request =
                Output::try_from(output.clone()).map(|output| Request::Awake { reason, output });
            if !request.is_ok_and(|request| matches!(tell(socket, &request), Told::Taken)) {
                let _ = write_awake(run, reason, &output);
            }
        } else if let Some(left) = left {
            let waited = news.more.wait_timeout(untold, left);
            drop(waited.unwrap_or_else(PoisonError::into_inner));
        } else {
            let waited = news.more.wait(untold);
            drop(waited.unwrap_or_else(PoisonError::into_inner));
        }
    }
}

enum Told {
    Taken,
    /// `not_yet` for one: worth asking again.
    Refused,
    /// No connection, or no answer over it.
    Unheard,
}

fn tell(socket: &str, request: &Request) -> Told {
    let answer = client::connect(socket).map(|client| client::exchange(client, request));
    match answer {
        Some(Ok((answer, _))) if answer.failure.is_none() => Told::Taken,
        Some(Ok(_)) => Told::Refused,
        Some(Err(_)) | None => Told::Unheard,
    }
}

/// The platform left an owner maintenance operation unfinished; Reborn must
/// not touch user data until it completes.
pub fn maintenance_pending() -> bool {
    Path::new("/data/system/platform/maintenance-pending").exists()
}

/// Tell the early splash which startup milestone was reached. Best effort: it
/// only writes when the splash's runtime directory exists, never creates it and
/// never fails startup. The splash maps the name to its bar and status line.
pub fn boot_milestone(name: &str) {
    write_milestone(Path::new("/run/reborn-splash"), name);
}

fn write_milestone(directory: &Path, name: &str) {
    if directory.is_dir() {
        let _ = fs::write(directory.join("phase"), format!("{name}\n"));
    }
}

/// Whether the boot screen still holds the display for Reborn's first frame.
pub fn boot_screen_is_up() -> bool {
    Path::new("/run/reborn-splash/control.sock").exists()
}

/// Bounded early-splash evidence from this boot, if the splash recorded any.
pub fn splash_evidence() -> Option<Vec<u8>> {
    fs::read("/run/reborn-splash/events.jsonl")
        .ok()
        .filter(|b| b.len() <= 8192)
}

#[cfg(test)]
#[path = "contract_request_tests.rs"]
mod request_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn milestones_reach_only_an_existing_splash_directory() {
        let root = std::env::temp_dir().join(format!("reborn-milestone-{}", std::process::id()));
        write_milestone(&root, "graphics_ready");
        assert!(!root.exists(), "never creates the splash directory");
        fs::create_dir_all(&root).unwrap();
        write_milestone(&root, "graphics_ready");
        write_milestone(&root, "audio_ready");
        assert_eq!(fs::read(root.join("phase")).unwrap(), b"audio_ready\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_qualification_stays_false_and_future_schema_is_rejected() {
        let caps = parse(br#"{"schema":"org.y2linux.capabilities/v1","capabilities":{"audio":{"implemented":true,"enabled":true}}}"#).unwrap();
        assert!(caps.capabilities["audio"].implemented);
        assert!(!caps.capabilities["audio"].qualified);
        assert!(!caps.capabilities["audio"].experimental);
        assert!(!caps.capabilities.contains_key("usb_host"));
        assert!(parse(br#"{"schema":"v2","capabilities":{}}"#).is_err());
        assert!(parse(&vec![b' '; 65537]).is_err());
    }
}
