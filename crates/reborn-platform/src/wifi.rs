#![forbid(unsafe_code)]
use crate::client::OldWays;
use reborn_core::{
    atomic_write,
    platform::{NetworkSecurity, UnsupportedSecurity},
    RadioScan,
};
use reborn_observability::{HealthState, Level, Observer};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::FileTypeExt,
        net::{UnixDatagram, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use y2p_contract::{
    network::Published,
    wifi::{Answer, Event, Name, Password, Request},
};
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Network {
    pub ssid: String,
    pub signal: i32,
    pub security: String,
    pub saved_id: Option<u32>,
}
impl Network {
    /// The connector supports open and WPA-PSK networks. Enterprise, WEP and
    /// SAE-only networks must never be accidentally treated as open networks.
    pub fn password_required(&self) -> Option<bool> {
        if self.security.contains("PSK") {
            Some(true)
        } else if self.harmless_flags() {
            Some(false)
        } else {
            None
        }
    }
    /// None of its flags speaks of encryption or a login; one nobody knows might.
    fn harmless_flags(&self) -> bool {
        let known = |f: &str| matches!(f, "[ESS" | "[UTF-8" | "[WPS") || f.starts_with("[WPS-");
        match self.security.strip_suffix(']') {
            Some(flags) => flags.split(']').all(known),
            None => self.security.is_empty(),
        }
    }
    /// Why the player cannot join this network, when it cannot (`password_required` is None).
    /// The supplicant is built without WPA3, so a WPA3-only network's key type is empty
    /// (`[WPA2--CCMP]`), often with the router's `[SAE-H2E]`; Enhanced Open looks the same.
    pub fn security(&self) -> NetworkSecurity {
        match (self.password_required(), self.unsupported()) {
            (Some(false), _) => NetworkSecurity::Open,
            (_, Some(why)) => NetworkSecurity::Unsupported(why),
            _ => NetworkSecurity::Password,
        }
    }
    pub fn unsupported(&self) -> Option<UnsupportedSecurity> {
        if self.password_required().is_some() {
            return None;
        }
        let s = self.security.as_str();
        Some(if s.contains("EAP") {
            UnsupportedSecurity::Login
        } else if s.contains("WEP") {
            UnsupportedSecurity::Wep
        } else if ["SAE", "OWE", "[WPA2--", "[RSN--"]
            .iter()
            .any(|k| s.contains(k))
        {
            UnsupportedSecurity::Wpa3
        } else {
            UnsupportedSecurity::Other
        })
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub available: bool,
    pub enabled: bool,
    pub state: String,
    #[serde(default)]
    pub readiness: String,
    #[serde(default)]
    pub readiness_reason: Option<String>,
    pub ssid: String,
    #[serde(default)]
    pub association_id: Option<String>,
    pub ip: String,
    pub networks: Vec<Network>,
    pub saved: Vec<Network>,
    pub error: Option<String>,
    #[serde(default)]
    pub scan: RadioScan,
    /// The owner's last join (a typed password or a saved network) and how it
    /// ended; kept until the next one.
    #[serde(default)]
    pub join: Option<Join>,
    /// The saved network whose password failed (the platform's record).
    #[serde(default)]
    pub failed_network_id: Option<u32>,
    /// The last scan of [`Command::Hear`]. Its addresses go into no status answer, log or report.
    #[serde(skip)]
    pub heard: Option<Arc<Hearing>>,
    /// What became of the last [`Command::ForgetAll`].
    #[serde(skip)]
    pub forgot: Option<Forgot>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forgot {
    /// Grows with each request.
    pub run: u64,
    /// The supplicant has none left and saved that.
    pub all: bool,
}
/// One scan for an app: each access point by itself, with nothing older than the scan.
#[derive(Debug)]
pub struct Hearing {
    /// Grows with each scan.
    pub run: u64,
    pub found: Result<Vec<Heard>, String>,
}
/// An access point. An empty name: it hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct Heard {
    pub address: String,
    pub name: String,
    pub dbm: i32,
    pub mhz: u32,
}
impl std::fmt::Debug for Heard {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Heard({} dBm, {} MHz)", self.dbm, self.mhz)
    }
}
/// A join is tried before it is saved (Y2Reborn #20: a wrong password was
/// saved at once, the list said "Saved" and nothing ever said why).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Join {
    pub attempt: u64,
    pub ssid: String,
    pub outcome: JoinOutcome,
    /// It connected, but the network will be gone after a restart.
    #[serde(default)]
    pub unsaved: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JoinOutcome {
    Checking,
    Joined,
    WrongPassword,
    NotFound,
    Failed,
}
pub enum Command {
    Power(bool),
    /// On for a search of an app, or off after it: the listener's choice stays as it is saved.
    Wake(bool),
    /// One scan for an app ([`Status::heard`]), or no more of them. It switches nothing on and is
    /// not on the Wi-Fi page; the listener's scan and join go before it.
    Hear(bool),
    Scan,
    /// `hidden`: a network that is not broadcast, found by probing for its name.
    Connect {
        ssid: String,
        password: String,
        hidden: bool,
    },
    Saved(u32),
    Forget(u32),
    /// Every saved network, also those the list leaves out ([`Status::forgot`]).
    ForgetAll,
    Disconnect,
    Refresh,
    Stop,
}
pub struct Wifi {
    pub commands: SyncSender<Command>,
    pub events: Receiver<Status>,
}
/// The way to the supplicant.
enum Control {
    /// The platform's fixed list.
    Platform(Platform),
    /// The supplicant's own socket, where the platform has no list.
    Direct(Direct),
}
struct Platform {
    socket: String,
    /// None once it ended: the next request opens another.
    lines: RefCell<Option<Lines>>,
}
struct Lines {
    stream: UnixStream,
    /// Received and not read yet.
    rest: Vec<u8>,
}
struct Direct {
    socket: UnixDatagram,
    path: PathBuf,
    attached: bool,
}
static SEQ: AtomicU64 = AtomicU64::new(1);
#[derive(Clone)]
struct Paths {
    old_ways: OldWays,
    /// Where the platform takes requests for the supplicant.
    socket: PathBuf,
    controls: PathBuf,
    clients: PathBuf,
    rfkill: PathBuf,
    preference: PathBuf,
}
impl Default for Paths {
    fn default() -> Self {
        Self {
            old_ways: OldWays::settled(),
            socket: y2p_contract::wifi::SOCKET.into(),
            controls: "/run/wpa_supplicant".into(),
            clients: "/run/reborn".into(),
            rfkill: "/sys/class/rfkill".into(),
            preference: "/data/network/enabled".into(),
        }
    }
}
impl Paths {
    fn interface(&self) -> Option<PathBuf> {
        fs::read_dir(&self.controls)
            .ok()?
            .filter_map(Result::ok)
            .find(|e| e.file_name() != "global" && e.file_type().is_ok_and(|t| t.is_socket()))
            .map(|e| e.path())
    }
    // Read actual runtime power, including temporary diagnostic activation.
    fn power(&self) -> Option<bool> {
        fs::read_dir(&self.rfkill)
            .ok()?
            .filter_map(Result::ok)
            .find_map(|e| {
                (fs::read_to_string(e.path().join("type")).ok()?.trim() == "wlan").then(|| {
                    fs::read_to_string(e.path().join("soft")).is_ok_and(|s| s.trim() == "0")
                        && fs::read_to_string(e.path().join("hard")).is_ok_and(|s| s.trim() == "0")
                })
            })
    }
    fn radio(&self, on: bool, persist: bool) -> Result<(), String> {
        // The radio daemon owns the switch (and the wake order with Bluetooth); this player
        // switches it only when the daemon does not run.
        if self.rfkill == std::path::Path::new("/sys/class/rfkill") {
            use y2p_contract::radiod::{Message, Request};
            match crate::radiod::ask(&Request::WifiPower { on, persist }) {
                Ok(Message::Reply(reply)) if reply.ok => return Ok(()),
                Ok(Message::Reply(reply)) => {
                    return Err(reply.reason.unwrap_or_else(|| "refused".into()))
                }
                Ok(Message::State(_)) | Err(_) => {}
            }
        }
        if self.old_ways == OldWays::Closed {
            return Err(NO_RADIO_SERVICE.into());
        }
        let mut found = false;
        for e in fs::read_dir(&self.rfkill)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
        {
            if fs::read_to_string(e.path().join("type")).is_ok_and(|s| s.trim() == "wlan") {
                fs::write(e.path().join("soft"), if on { "0" } else { "1" })
                    .map_err(|e| e.to_string())?;
                found = true;
            }
        }
        if !found {
            return Err("Wi-Fi radio unavailable".into());
        }
        if persist {
            atomic_write(&self.preference, if on { b"1\n" } else { b"0\n" })
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    /// Wi-Fi off and on once, as the owner's switch does it; the owner's choice stays as it is.
    fn restart(&self) -> Result<(), String> {
        let real = self.rfkill == Path::new("/sys/class/rfkill");
        if real {
            use y2p_contract::radiod::{Message, Request};
            match crate::radiod::ask_within(&Request::WifiRestart, Duration::from_secs(8)) {
                Ok(Message::Reply(reply)) if reply.ok => return Ok(()),
                Ok(Message::Reply(reply)) => {
                    return Err(reply.reason.unwrap_or_else(|| "refused".into()))
                }
                Ok(Message::State(_)) | Err(_) => {}
            }
        }
        if self.old_ways == OldWays::Closed {
            return Err(NO_RADIO_SERVICE.into());
        }
        // Without the radio daemon: a block undone before the driver took wlan0 away is no restart.
        self.radio(false, false)?;
        let gone = Instant::now() + Duration::from_secs(3);
        while real && Path::new("/sys/class/net/wlan0").exists() && Instant::now() < gone {
            thread::sleep(Duration::from_millis(100));
        }
        self.radio(true, false)
    }
}
/// The switch is the radio daemon's, and it did not take the request.
pub const NO_RADIO_SERVICE: &str = "Wi-Fi radio service unavailable";
const NOT_READY: &str = "Wi-Fi interface is not ready";
const REJECTED: &str = "wpa_supplicant rejected operation";
const NOT_SAVED: &str = "This network is no longer saved";
/// How long that is said.
const TOLD: Duration = Duration::from_secs(20);
const UNREACHABLE: &str = "wpa_supplicant is not reachable";
const BUSY: &str = "Wi-Fi service is busy";
/// The request may have been done.
const LOST: &str = "Wi-Fi service did not answer";
/// Nobody was asked, and the supplicant's own sockets are root's.
const ABSENT: &str = "Wi-Fi service is not running";
const SCAN_AGAIN: Duration = Duration::from_secs(2);
/// How long the platform may take: one request may be two commands of 2 s.
const PATIENCE: Duration = Duration::from_secs(6);
/// Longer than any line of the platform.
const LONGEST: usize = 1024 * 1024;

/// Whether the interface, the supplicant or the service is only not there yet.
fn is_restarting(error: &str) -> bool {
    [NOT_READY, UNREACHABLE, BUSY, LOST, ABSENT].contains(&error)
}

impl Control {
    fn open() -> Result<Self, String> {
        Self::at(&Paths::default())
    }
    fn at(paths: &Paths) -> Result<Self, String> {
        Self::platform(paths).map_or_else(|| Self::direct(paths), Ok)
    }
    /// None without the platform's socket, or when nobody listened there for 3 s.
    fn platform(paths: &Paths) -> Option<Self> {
        let socket = paths.socket.to_str().filter(|_| paths.socket.exists())?;
        let lines = Lines::connect(socket)?;
        Some(Self::Platform(Platform {
            socket: socket.to_owned(),
            lines: RefCell::new(Some(lines)),
        }))
    }
    fn direct(paths: &Paths) -> Result<Self, String> {
        if paths.old_ways == OldWays::Closed {
            return Err(ABSENT.into());
        }
        let remote = paths.interface().ok_or(NOT_READY)?;
        Self::connect_to(&remote, &paths.clients)
    }
    fn connect_to(remote: &Path, clients: &Path) -> Result<Self, String> {
        let path = clients.join(format!(
            "wpa-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let socket = UnixDatagram::bind(&path).map_err(|e| e.to_string())?;
        // Own the pathname before any fallible setup so failures also unlink it.
        let c = Direct {
            socket,
            path,
            attached: false,
        };
        c.socket
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        c.socket.connect(remote).map_err(|e| e.to_string())?;
        Ok(Self::Direct(c))
    }
    /// A connection for events only, on which nothing more is asked.
    fn watch(paths: &Paths) -> Result<Self, String> {
        let mut control = Self::at(paths)?;
        control.request(&Request::Watch)?;
        match &mut control {
            Self::Platform(platform) => match platform.lines.get_mut() {
                Some(lines) => lines.stream.set_nonblocking(true),
                None => return Err(LOST.into()),
            },
            Self::Direct(direct) => {
                direct.attached = true;
                direct.socket.set_nonblocking(true)
            }
        }
        .map_err(|e| e.to_string())?;
        Ok(control)
    }
    fn request(&self, request: &Request) -> Result<String, String> {
        match self {
            Self::Platform(platform) => platform.request(request),
            Self::Direct(direct) => direct.request(request),
        }
    }
    /// The next event of a watch, if there is one. An error is its end.
    fn event(&mut self) -> io::Result<Option<String>> {
        let text = match self {
            Self::Platform(platform) => match platform.lines.get_mut() {
                Some(lines) => lines.event()?,
                None => return Err(io::ErrorKind::UnexpectedEof.into()),
            },
            Self::Direct(direct) => direct.event()?,
        };
        Ok(text.map(|text| {
            let event = text.split_once('>').map_or(&*text, |(_, event)| event);
            event.trim().to_owned()
        }))
    }
}
impl Platform {
    fn request(&self, request: &Request) -> Result<String, String> {
        let mut lines = self.lines.borrow_mut();
        // The platform closes one on which nothing was asked for 10 s.
        if !lines.as_mut().is_some_and(Lines::is_open) {
            *lines = Lines::connect(&self.socket);
        }
        let answer = lines.as_mut().and_then(|lines| lines.ask(request));
        // It also closes one on which the supplicant did not answer.
        if !answer.as_ref().is_some_and(|answer| answer.ok) {
            *lines = None;
        }
        let answer = answer.ok_or(LOST)?;
        if answer.ok {
            return Ok(without_end(&answer.text.unwrap_or_default()));
        }
        // Never in its own words, which may have the password in them.
        Err(match answer.reason.as_deref() {
            Some("no_interface") => NOT_READY,
            Some("unavailable") => UNREACHABLE,
            Some("busy") => BUSY,
            Some("timeout") => "wpa_supplicant did not answer in time",
            Some("too_many_networks") => "too many saved networks",
            Some("invalid_request") => "invalid control request",
            _ => REJECTED,
        }
        .into())
    }
}
impl Lines {
    fn connect(socket: &str) -> Option<Self> {
        let stream = crate::client::connect(socket)?;
        let rest = Vec::new();
        Some(Self { stream, rest })
    }
    fn is_open(&mut self) -> bool {
        self.stream.set_nonblocking(true).is_ok()
            && matches!(self.receive(), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
            && self.stream.set_nonblocking(false).is_ok()
    }
    /// None without an answer that can be read.
    fn ask(&mut self, request: &Request) -> Option<Answer> {
        let end = Instant::now() + PATIENCE;
        let mut line = serde_json::to_vec(request).ok()?;
        line.push(b'\n');
        // One that is turned away may be so before it has written: the answer says it.
        let _ = self.stream.write_all(&line);
        loop {
            if let Some(line) = self.next() {
                return serde_json::from_slice(&line).ok();
            }
            let left = end.saturating_duration_since(Instant::now());
            self.stream.set_read_timeout(Some(left)).ok()?;
            match self.receive().map_err(|e| e.kind()) {
                Ok(()) | Err(io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => {}
                Err(_) => return None,
            }
        }
    }
    fn event(&mut self) -> io::Result<Option<String>> {
        loop {
            if let Some(line) = self.next() {
                let event = serde_json::from_slice::<Event>(&line);
                return Ok(Some(event.map_or_else(|_| String::new(), |e| e.event)));
            }
            match self.receive() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) if e.kind() != io::ErrorKind::Interrupted => return Err(e),
                _ => {}
            }
        }
    }
    fn next(&mut self) -> Option<Vec<u8>> {
        let end = self.rest.iter().position(|b| *b == b'\n')?;
        let rest = self.rest.split_off(end + 1);
        Some(std::mem::replace(&mut self.rest, rest))
    }
    fn receive(&mut self) -> io::Result<()> {
        let mut part = [0; 16 * 1024];
        let n = self.stream.read(&mut part)?;
        if n == 0 || self.rest.len() > LONGEST {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.rest.extend_from_slice(&part[..n]);
        Ok(())
    }
}
impl Direct {
    fn request(&self, request: &Request) -> Result<String, String> {
        // Saving is allowed first only when it was refused.
        if *request == Request::Save {
            if let Ok(text) = self.send("SAVE_CONFIG", request.limit()) {
                return Ok(text);
            }
        }
        let mut text = String::new();
        for command in request.commands() {
            text = self.send(&command, request.limit())?;
        }
        Ok(text)
    }
    fn send(&self, command: &str, limit: Duration) -> Result<String, String> {
        self.socket
            .set_read_timeout(Some(limit))
            .map_err(|e| e.to_string())?;
        self.socket
            .send(command.as_bytes())
            .map_err(|e| e.to_string())?;
        let mut buf = [0; 32768];
        let n = self.socket.recv(&mut buf).map_err(|e| e.to_string())?;
        let s = without_end(&String::from_utf8_lossy(&buf[..n]));
        if s.starts_with("FAIL") {
            return Err(REJECTED.into());
        }
        Ok(s)
    }
    fn event(&self) -> io::Result<Option<String>> {
        let mut bytes = [0; 4096];
        match self.socket.recv(&mut bytes) {
            Ok(n) => Ok(Some(String::from_utf8_lossy(&bytes[..n]).into_owned())),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}
fn without_end(answer: &str) -> String {
    answer.trim_end_matches(['\n', '\r']).to_owned()
}
impl Drop for Direct {
    fn drop(&mut self) {
        if self.attached {
            let _ = self.socket.send(b"DETACH");
        }
        let _ = fs::remove_file(&self.path);
    }
}
/// wpa_supplicant reads a `"..."` value literally up to its LAST quote and
/// knows no escapes, so a password is sent as it is. Escaping it stored `\`
/// and `"` doubled and such a password could never connect.
fn quote(s: &str) -> Result<String, String> {
    if s.len() > 128 || s.chars().any(|c| c.is_control()) {
        return Err("invalid text length or control character".into());
    }
    Ok(format!("\"{s}\""))
}
/// A network name goes as hex: every byte, quotes included, survives
/// SET_NETWORK and SAVE_CONFIG unchanged.
fn hex_ssid(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}
/// A network name as `SCAN_RESULTS`, `STATUS` and `LIST_NETWORKS` print it:
/// wpa_supplicant 2.x runs it through `printf_encode`, so `Café` arrives as
/// `Caf\xc3\xa9` and `"` and `\` are escaped. This is the real name again.
/// A hidden network has an empty name or only NUL bytes (`\x00\x00`): `None`.
fn ssid_text(encoded: &str) -> Option<String> {
    let raw = encoded.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] != b'\\' {
            out.push(raw[i]);
            i += 1;
            continue;
        }
        let hex = |at: usize| {
            raw.get(at..at + 2)
                .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        };
        let (byte, used) = match raw.get(i + 1) {
            Some(b'x') => match hex(i + 2) {
                Some(b) => (b, 4),
                None => (b'\\', 1),
            },
            Some(b'n') => (b'\n', 2),
            Some(b'r') => (b'\r', 2),
            Some(b't') => (b'\t', 2),
            Some(b'e') => (0x1b, 2),
            Some(&c @ (b'\\' | b'"')) => (c, 2),
            _ => (b'\\', 1),
        };
        out.push(byte);
        i += used;
    }
    if out.iter().all(|&b| b == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}
pub fn enabled() -> bool {
    Paths::default().power().unwrap_or(false)
}

/// Whether the supplicant control interface exists (diagnostic probe).
pub fn service_available() -> bool {
    service_answers(&Paths::default())
}
fn service_answers(paths: &Paths) -> bool {
    match Control::platform(paths) {
        Some(platform) => platform.request(&Request::Ping).is_ok(),
        None => paths.old_ways == OldWays::Open && paths.controls.join("global").exists(),
    }
}

/// It has an address in a network that leads nowhere else: a router without internet names no gateway.
pub fn without_gateway(s: &Status) -> bool {
    s.readiness == "Authenticated"
        && s.readiness_reason.as_deref() == Some("no_default_route")
        && !s.ip.is_empty()
}

/// The user-facing problem, if the current Wi-Fi observation has one.
/// Supplicant and readiness vocabulary never leaves this crate.
pub fn problem(s: &Status) -> Option<reborn_core::platform::WifiProblem> {
    use reborn_core::platform::WifiProblem;
    let reason = s
        .readiness_reason
        .as_deref()
        .or(s.error.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    // A join being checked says its own outcome; a failed network that is no
    // longer saved (a removed join, a forgotten network) is not a problem.
    if s.join
        .as_ref()
        .is_some_and(|j| j.outcome == JoinOutcome::Checking)
        || s.failed_network_id
            .is_some_and(|id| !s.saved.iter().any(|n| n.saved_id == Some(id)))
    {
        return None;
    }
    if s.error.as_deref() == Some(NOT_SAVED) {
        return Some(WifiProblem::NotSaved);
    }
    // Refused some time ago; the connection works.
    if s.readiness == "Online" {
        return None;
    }
    if without_gateway(s) {
        return Some(WifiProblem::NoGateway);
    }
    let dns = reason.contains("dns");
    if s.readiness == "Authenticated" && dns {
        return Some(WifiProblem::NoInternetNames);
    }
    // A search or the switch that failed says so itself, and no connection did.
    let told = matches!(&s.scan, RadioScan::Failed { message } if s.error.as_ref() == Some(message))
        || s.error.as_deref() == Some(NO_RADIO_SERVICE);
    if s.readiness != "Failed" && (s.error.is_none() || told) {
        return None;
    }
    // Only the platform's password verdict or our own password check names
    // the password. Any `auth` (F52) also caught `not_authenticated`, the
    // platform's plain "not connected", and showed "wrong password" after
    // every wake that did not reconnect at once.
    Some(
        if matches!(reason.as_str(), "wrong_credentials" | "wrong_key")
            || reason.contains("password")
        {
            WifiProblem::WrongPassword
        } else if reason.contains("dhcp") || reason.contains("address") {
            WifiProblem::NoAddress
        } else if dns {
            WifiProblem::NoInternetNames
        } else if reason.contains("not_found")
            || reason.contains("no_network")
            || reason == "ap_unavailable"
        {
            WifiProblem::NetworkNotFound
        } else {
            WifiProblem::Other
        },
    )
}
pub fn radio(on: bool, persist: bool) -> Result<(), String> {
    Paths::default().radio(on, persist)
}
/// A new network block for a join, not selected and not saved yet.
fn add_network(c: &Control, ssid: &str, password: &str, hidden: bool) -> Result<u32, String> {
    if ssid.is_empty()
        || ssid.len() > 32
        || (!password.is_empty() && !(8..=63).contains(&password.len()))
    {
        return Err("WPA2 requires SSID 1..32 bytes and password 8..63 bytes".into());
    }
    let name = Name::try_from(ssid.as_bytes().to_vec())?;
    // Its text for a control character, before `Password` says it otherwise.
    quote(password)?;
    let set = match password {
        "" => None,
        _ => Some(Password::try_from(password.to_owned())?),
    };
    let id = c
        .request(&Request::AddNetwork)?
        .parse::<u32>()
        .map_err(|_| "invalid network id")?;
    let result = (|| {
        c.request(&Request::SetName { id, name })?;
        // A hidden network answers only a probe that names it (Y2Reborn #61).
        if hidden {
            c.request(&Request::SetHidden { id })?;
        }
        c.request(&match set {
            Some(password) => Request::SetPassword { id, password },
            None => Request::SetOpen { id },
        })?;
        Ok(id)
    })();
    if result.is_err() {
        let _ = c.request(&Request::Remove { id });
    }
    result
}

/// How long a join may take before it counts as failed. A wrong password is
/// known after one 4-way handshake (≈10 s on the Y2, owner's player 8.27).
const JOIN_SECONDS: u64 = 30;

/// How long a join waits for the supplicant to come back after its Wi-Fi restart.
const RESTART_SECONDS: u64 = 20;

/// What the same join needs once more after a Wi-Fi restart.
struct Retry {
    password: Option<String>,
    saved: bool,
    hidden: bool,
}

/// One join being checked: the supplicant's events say whether it connected,
/// the password was wrong or the network is not in range.
struct PendingJoin {
    attempt: u64,
    ssid: String,
    id: u32,
    /// A new block (a typed password): removed again unless it connected.
    added: bool,
    deadline: Instant,
    monitor: Control,
    auth_failures: u32,
    not_found: u32,
    status_at: Instant,
    /// The supplicant's own handshake timeout came before the disconnect.
    timed_out: bool,
    /// The last disconnect was ours (a sleep's radio off, another join), not
    /// the access point's or a timeout.
    interrupted: bool,
    /// Set until the one Wi-Fi restart of this join was tried.
    retry: Option<Retry>,
    /// Waiting (until then) for the supplicant after that restart.
    restarting: Option<Instant>,
    /// The block was cleaned up before the restart: nothing left to remove.
    cleaned: bool,
}

/// `id=7` in a supplicant event (`[id=7 id_str=]`, `id=7 ssid=…`).
fn event_network(event: &str) -> Option<u32> {
    let at = event.find(" id=").or_else(|| event.find("[id="))? + 4;
    event[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// A GET_NETWORK ssid answer (`"name"` or hex) as the hex `hex_ssid` sends.
fn ssid_hex(value: &str) -> String {
    match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(name) => hex_ssid(name),
        None => value.to_ascii_lowercase(),
    }
}

impl PendingJoin {
    fn start(
        paths: &Paths,
        attempt: u64,
        ssid: &str,
        password: Option<&str>,
        saved: Option<u32>,
        hidden: bool,
    ) -> Result<Self, String> {
        let c = Control::at(paths)?;
        // Attach before selecting: no event of this join may be missed.
        let monitor = Control::watch(paths)?;
        let (id, added) = match saved {
            Some(id) => (id, false),
            None => (add_network(&c, ssid, password.unwrap_or(""), hidden)?, true),
        };
        if let Err(e) = c.request(&Request::Select { id }) {
            if added {
                let _ = c.request(&Request::Remove { id });
            }
            return Err(e);
        }
        let now = Instant::now();
        Ok(Self {
            attempt,
            ssid: ssid.to_owned(),
            id,
            added,
            deadline: now + Duration::from_secs(JOIN_SECONDS),
            monitor,
            auth_failures: 0,
            not_found: 0,
            status_at: now,
            timed_out: false,
            interrupted: false,
            retry: Some(Retry {
                password: password.map(str::to_owned),
                saved: saved.is_some(),
                hidden,
            }),
            restarting: None,
            cleaned: false,
        })
    }

    /// The outcome once there is one. A join that finds nothing restarts Wi-Fi once and is tried
    /// again (Y2Linux #83: after Wi-Fi came on, its scans missed the network for 34 s; the
    /// owner's off and on found it in 3 s).
    fn step(&mut self, paths: &Paths, now: Instant) -> Option<JoinOutcome> {
        if let Some(until) = self.restarting {
            return self.rejoin(paths, now, until);
        }
        let outcome = self.listen(paths, now)?;
        if outcome != JoinOutcome::NotFound || self.retry.is_none() {
            return Some(outcome);
        }
        let cleaned = self.finish(paths, outcome);
        self.cleaned = cleaned.is_ok();
        if cleaned.and_then(|()| paths.restart()).is_err() {
            return Some(outcome);
        }
        self.restarting = Some(Instant::now() + Duration::from_secs(RESTART_SECONDS));
        None
    }

    /// After the restart: the same join once the supplicant answers again, else not found.
    fn rejoin(&mut self, paths: &Paths, now: Instant, until: Instant) -> Option<JoinOutcome> {
        if now >= until {
            return Some(JoinOutcome::NotFound);
        }
        let retry = self.retry.as_ref()?;
        let saved = match retry.saved {
            true => Some(saved_network(&Control::at(paths).ok()?, &self.ssid)?),
            false => None,
        };
        let password = retry.password.as_deref();
        let next = Self::start(
            paths,
            self.attempt,
            &self.ssid,
            password,
            saved,
            retry.hidden,
        );
        let mut next = next.ok()?;
        next.retry = None;
        *self = next;
        None
    }

    /// Whether the network is really not there (Y2Linux #83, F79): the supplicant is not
    /// associating with anything and its latest scan does not list the name. A network that a
    /// scan saw only failed to answer in time (radio busy, e.g. Bluetooth paging after a wake);
    /// "not found" restarted Wi-Fi then and cut the association that was about to succeed.
    fn absent(&self, paths: &Paths) -> bool {
        let Ok(c) = Control::at(paths) else {
            return true;
        };
        let joining = c.request(&Request::Status).is_ok_and(|text| {
            text.lines().any(|l| {
                matches!(
                    l.strip_prefix("wpa_state="),
                    Some(
                        "AUTHENTICATING"
                            | "ASSOCIATING"
                            | "ASSOCIATED"
                            | "4WAY_HANDSHAKE"
                            | "GROUP_HANDSHAKE"
                    )
                )
            })
        });
        let seen = || {
            c.request(&Request::ScanResults)
                .and_then(|text| networks(&text))
                .is_ok_and(|found| found.iter().any(|n| n.ssid == self.ssid))
        };
        !joining && !seen()
    }

    /// The supplicant's own verdict on this join, once there is one.
    fn listen(&mut self, paths: &Paths, now: Instant) -> Option<JoinOutcome> {
        for _ in 0..32 {
            // After its end the supplicant's own state decides (below).
            let Ok(Some(event)) = self.monitor.event() else {
                break;
            };
            let ours = event_network(&event) == Some(self.id);
            if event.starts_with("CTRL-EVENT-CONNECTED") && ours {
                return Some(JoinOutcome::Joined);
            }
            // wpa_supplicant says WRONG_KEY for any handshake that ended
            // early, also one cut short on this side (F52). Its timeout (a
            // wrong password on the Y2 ends so, ≈10 s) disconnects locally too.
            if event.starts_with("Authentication with ") && event.ends_with("timed out.") {
                self.timed_out = true;
            } else if event.starts_with("CTRL-EVENT-DISCONNECTED") {
                self.interrupted = event.contains("locally_generated=1") && !self.timed_out;
                self.timed_out = false;
            }
            if event.starts_with("CTRL-EVENT-SSID-TEMP-DISABLED") && ours {
                let interrupted = std::mem::take(&mut self.interrupted);
                if event.contains("reason=WRONG_KEY") {
                    if !interrupted {
                        return Some(JoinOutcome::WrongPassword);
                    }
                    continue;
                }
                self.auth_failures += 1;
            } else if event.starts_with("CTRL-EVENT-AUTH-REJECT") {
                self.auth_failures += 1;
            } else if event.starts_with("CTRL-EVENT-NETWORK-NOT-FOUND") {
                self.not_found += 1;
            }
            if self.auth_failures >= 2 {
                return Some(JoinOutcome::Failed);
            }
            if self.not_found >= 3 && self.absent(paths) {
                return Some(JoinOutcome::NotFound);
            }
        }
        // A missed event: the supplicant's own state, once a second.
        if now.duration_since(self.status_at) >= Duration::from_secs(1) {
            self.status_at = now;
            if let Ok(text) = Control::at(paths).and_then(|c| c.request(&Request::Status)) {
                let field = |k: &str| {
                    text.lines()
                        .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                        .map(str::to_owned)
                };
                if field("wpa_state").as_deref() == Some("COMPLETED")
                    && field("id").and_then(|v| v.parse().ok()) == Some(self.id)
                {
                    return Some(JoinOutcome::Joined);
                }
            }
        }
        if now >= self.deadline {
            return Some(
                if self.not_found > 0 && self.auth_failures == 0 && self.absent(paths) {
                    JoinOutcome::NotFound
                } else {
                    JoinOutcome::Failed
                },
            );
        }
        None
    }

    /// Keep a network that connected (and drop older blocks of the same name);
    /// remove one that did not. Every other saved network is enabled again
    /// (SELECT_NETWORK disabled them, and the old flow saved them disabled).
    fn finish(&self, paths: &Paths, outcome: JoinOutcome) -> Result<(), String> {
        if self.cleaned {
            return Ok(());
        }
        let c = Control::at(paths)?;
        if outcome == JoinOutcome::Joined {
            if self.added {
                let name = hex_ssid(&self.ssid);
                let list = c.request(&Request::ListNetworks)?;
                for other in list
                    .lines()
                    .skip(1)
                    .filter_map(|l| l.split('\t').next()?.parse::<u32>().ok())
                    .filter(|other| *other != self.id)
                {
                    if c.request(&Request::NetworkName { id: other })
                        .is_ok_and(|v| ssid_hex(&v) == name)
                    {
                        c.request(&Request::Remove { id: other })?;
                    }
                }
            }
            c.request(&Request::EnableAll)?;
            save(&c)?;
        } else {
            if self.added {
                c.request(&Request::Remove { id: self.id })?;
            }
            c.request(&Request::EnableAll)?;
        }
        Ok(())
    }
}
/// Write the networks to the settings file. A file that was empty at the start does not allow it
/// (`update_config` is off then), so a refusal is tried once more with it on.
fn save(c: &Control) -> Result<(), String> {
    c.request(&Request::Save)
        .map(|_| ())
        .map_err(|e| format!("Couldn't save the Wi-Fi networks: {e}"))
}
/// The numbers of all saved networks.
fn saved_ids(c: &Control) -> Result<Vec<u32>, String> {
    let list = c.request(&Request::ListNetworks)?;
    let mut lines = list.lines();
    if !lines.next().is_some_and(|l| l.starts_with("network id")) {
        return Err("Invalid Wi-Fi network list".into());
    }
    lines
        .map(|l| l.split('\t').next().unwrap_or("").parse())
        .collect::<Result<_, _>>()
        .map_err(|_| "Invalid Wi-Fi network list".into())
}
fn forget_all(c: &Control) -> Result<(), String> {
    // One answer may not hold them all; the same one again means that they stay.
    let mut before = vec![];
    for _ in 0..16 {
        let ids = saved_ids(c)?;
        if ids == before {
            break;
        }
        for &id in &ids {
            c.request(&Request::Remove { id })?;
        }
        before = ids;
    }
    // Also with none left: the last time it may not have been saved.
    save(c)?;
    match saved_ids(c)?.len() {
        0 => Ok(()),
        left => Err(format!("{left} Wi-Fi networks are still saved")),
    }
}
/// The saved network of this name (its number may change when the supplicant starts again).
fn saved_network(c: &Control, ssid: &str) -> Option<u32> {
    let name = hex_ssid(ssid);
    c.request(&Request::ListNetworks)
        .ok()?
        .lines()
        .skip(1)
        .filter_map(|l| l.split('\t').next()?.parse::<u32>().ok())
        .find(|&id| {
            c.request(&Request::NetworkName { id })
                .is_ok_and(|v| ssid_hex(&v) == name)
        })
}
fn networks(text: &str) -> Result<Vec<Network>, String> {
    if !text.starts_with("bssid / frequency / signal level / flags / ssid") {
        return Err("Invalid Wi-Fi scan response".into());
    }
    let mut out: Vec<Network> = text
        .lines()
        .skip(1)
        .take(256)
        .filter_map(|line| {
            let p = line.splitn(5, '\t').collect::<Vec<_>>();
            if p.len() != 5 {
                return None;
            }
            Some(Network {
                ssid: ssid_text(p[4])?,
                signal: p[2].parse().ok()?,
                security: p[3].into(),
                saved_id: None,
            })
        })
        .collect();
    out.sort_by(|a, b| b.signal.cmp(&a.signal).then(a.ssid.cmp(&b.ssid)));
    let mut seen = std::collections::HashSet::new();
    out.retain(|n| seen.insert((n.ssid.clone(), n.security.clone())));
    Ok(out)
}
fn heard(text: &str) -> Result<Vec<Heard>, String> {
    if !text.starts_with("bssid / frequency / signal level / flags / ssid") {
        return Err("Invalid Wi-Fi scan response".into());
    }
    let point = |line: &str| {
        let mut p = line.splitn(5, '\t');
        let (address, mhz, dbm) = (p.next()?, p.next()?, p.next()?);
        Some(Heard {
            address: address.into(),
            mhz: mhz.parse().ok()?,
            dbm: dbm.parse().ok()?,
            name: p.nth(1).and_then(ssid_text).unwrap_or_default(),
        })
    };
    Ok(text.lines().skip(1).take(256).filter_map(point).collect())
}
fn status() -> Status {
    status_at(&Paths::default())
}
fn status_at(paths: &Paths) -> Status {
    status_with_inventory(paths, None, true)
}
/// The networks of `known` are taken over as long as nothing changed, unless asked `fresh`.
fn status_with_inventory(paths: &Paths, known: Option<&Status>, fresh: bool) -> Status {
    let mut s = Status {
        enabled: paths.power().unwrap_or(false),
        ..Default::default()
    };
    let platform = Control::platform(paths);
    let service = match &platform {
        Some(platform) => platform.request(&Request::Ping),
        None if paths.old_ways == OldWays::Closed => Err(ABSENT.into()),
        None => Control::connect_to(&paths.controls.join("global"), &paths.clients)
            .and_then(|c| c.request(&Request::Ping)),
    }
    .is_ok_and(|s| s == "PONG");
    let unavailable = |s: Status, why: &str| Status {
        available: false,
        state: "unavailable".into(),
        error: Some(why.into()),
        ..s
    };
    if !service {
        return unavailable(s, "Wi-Fi service unavailable");
    }
    if paths.power().is_none() {
        return unavailable(s, "Wi-Fi radio unavailable");
    }
    s.available = true;
    if !s.enabled {
        s.state = "OFF".into();
        return s;
    }
    match platform.map_or_else(|| Control::direct(paths), Ok) {
        Err(e) if e == NOT_READY => {
            s.state = "STARTING".into();
        }
        Err(e) => {
            s.state = "ERROR".into();
            s.error = Some(e);
        }
        Ok(c) => match c.request(&Request::Status) {
            Err(e) if e == NOT_READY => s.state = "STARTING".into(),
            // Nobody looked at the network.
            Err(e) if [BUSY, LOST].contains(&&*e) => {
                return unavailable(s, "Wi-Fi service unavailable");
            }
            Err(e) => {
                s.state = "ERROR".into();
                s.error = Some(e);
            }
            Ok(text) => {
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        match k {
                            "wpa_state" => s.state = v.into(),
                            "ssid" => s.ssid = ssid_text(v).unwrap_or_default(),
                            "bssid" => s.association_id = Some(v.into()),
                            "ip_address" => s.ip = v.into(),
                            _ => {}
                        }
                    }
                }
                // Discovery is explicit. Reading the same scan/saved inventory
                // every status tick adds control traffic without finding new APs.
                // Refresh on user operations, association changes and every 30 s.
                if let Some(old) = known.filter(|old| {
                    !fresh
                        && old.state == s.state
                        && old.ssid == s.ssid
                        && old.association_id == s.association_id
                }) {
                    s.networks = old.networks.clone();
                    s.saved = old.saved.clone();
                } else {
                    // One that is not answered stays as it was.
                    if let Some(known) = known {
                        s.networks = known.networks.clone();
                        s.saved = known.saved.clone();
                    }
                    if let Ok(found) = c.request(&Request::ScanResults).and_then(|s| networks(&s)) {
                        s.networks = found;
                    }
                    if let Ok(text) = c.request(&Request::ListNetworks) {
                        s.saved = text
                            .lines()
                            .skip(1)
                            .take(128)
                            .filter_map(|l| {
                                let p = l.split('\t').collect::<Vec<_>>();
                                Some(Network {
                                    saved_id: Some(p.first()?.parse().ok()?),
                                    ssid: ssid_text(p.get(1)?)?,
                                    ..Default::default()
                                })
                            })
                            .collect();
                    }
                }
            }
        },
    }
    if paths.controls == Path::new("/run/wpa_supplicant")
        && Path::new("/etc/y2linux/platform-contract").exists()
    {
        let record = fs::read("/run/y2/network.json")
            .ok()
            .filter(|b| b.len() <= 65536)
            .and_then(|b| serde_json::from_slice::<Published>(&b).ok());
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        let observed = record.and_then(|r| {
            let state =
                network_readiness(&r, boot.trim(), crate::native::monotonic_seconds()?, &s)?;
            Some((
                state,
                r.failed_network_id.and_then(|v| u32::try_from(v).ok()),
            ))
        });
        if let Some(((state, reason), failed)) = observed {
            s.readiness = state;
            s.readiness_reason = reason;
            s.failed_network_id = failed;
        } else {
            // No usable record: the supplicant's own state decides (an empty
            // readiness). "Unavailable" showed a working, associated player
            // as not connected while the platform record was late.
            s.readiness = String::new();
            s.readiness_reason = Some("platform_readiness_stale".into());
        }
    }
    s
}

const RECORD_S: f64 = 15.0;
const ONLINE_RECORD_S: f64 = 45.0;

fn network_readiness(
    record: &Published,
    boot: &str,
    now: f64,
    live: &Status,
) -> Option<(String, Option<String>)> {
    let age = record.age(now)?;
    if record.schema != Some(1)
        || !record.is_this_boot(Some(boot))
        || !(0.0..ONLINE_RECORD_S).contains(&age)
    {
        return None;
    }
    let state = record.state.as_deref()?;
    // With the screen dark the platform writes every 10 s and one pass can
    // take several seconds more (Beta 4 measured 12 s ages). An Online claim
    // is checked against the live association and address below, so it may
    // be older; any other state must be recent.
    if state != "Online" && age >= RECORD_S {
        return None;
    }
    if ![
        "Off",
        "Starting",
        "Scanning",
        "Associating",
        "Authenticated",
        "AcquiringIP",
        "Online",
        "Failed",
    ]
    .contains(&state)
    {
        return None;
    }
    if state == "Online"
        && (live.state != "COMPLETED"
            || live.association_id != record.association_id
            || live.association_id.is_none()
            || live.ip.is_empty()
            || !record.has_address(&live.ip))
    {
        return None;
    }
    Some((state.to_owned(), record.reason.clone()))
}
struct Scan {
    id: u64,
    deadline: Instant,
    monitor: Option<Control>,
    /// The watch ended once and the scan was asked for again.
    again: bool,
    /// When to ask again after a refusal: the supplicant scans by itself or joins.
    refused: Option<Instant>,
    /// Results older than the scan are left out.
    afresh: bool,
}
impl Scan {
    fn ask(&mut self, paths: &Paths, now: Instant) -> Result<(), String> {
        self.refused = None;
        let scan = match self.afresh {
            true => Request::ScanAfresh,
            false => Request::Scan,
        };
        match Control::at(paths)?.request(&scan) {
            Err(e) if e == REJECTED => self.refused = Some(now + SCAN_AGAIN),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        Ok(())
    }
    fn new(id: u64, now: Instant) -> Self {
        Self {
            id,
            deadline: now + Duration::from_secs(15),
            monitor: None,
            again: false,
            refused: None,
            afresh: false,
        }
    }
    fn step(&mut self, paths: &Paths, state: &mut Status, now: Instant) -> Result<(), String> {
        let begun = self.monitor.is_some();
        if let Some(results) = self.results(paths, now)? {
            state.networks = networks(&results)?;
            state.scan = RadioScan::Complete {
                found: state.networks.len(),
            };
        } else if !begun && self.monitor.is_some() {
            state.scan = RadioScan::Scanning;
        }
        Ok(())
    }
    /// The supplicant's results, once the scan is through.
    fn results(&mut self, paths: &Paths, now: Instant) -> Result<Option<String>, String> {
        if now >= self.deadline {
            return Err(if self.refused.is_some() {
                "Wi-Fi is busy; try again"
            } else if self.monitor.is_some() {
                "Wi-Fi scan timed out"
            } else {
                "Wi-Fi startup timed out"
            }
            .into());
        }
        if !paths.power().unwrap_or(false) {
            return Err("Wi-Fi was turned off".into());
        }
        if self.monitor.is_none() {
            // Monitor events on a separate socket: replies and unsolicited events
            // must never be mistaken for each other. Attach before starting scan.
            let begun = Control::watch(paths).and_then(|monitor| {
                self.ask(paths, now)?;
                Ok(monitor)
            });
            let monitor = match begun {
                Err(e) if is_restarting(&e) => return Ok(None),
                begun => begun?,
            };
            self.monitor = Some(monitor);
            self.deadline = now + Duration::from_secs(15);
            return Ok(None);
        }
        for _ in 0..32 {
            let event = match self.monitor.as_mut().map(Control::event) {
                Some(Ok(Some(event))) => event,
                // The service or the supplicant started again: its scan is gone too.
                Some(Err(_)) if !self.again => {
                    self.again = true;
                    self.monitor = None;
                    break;
                }
                _ => break,
            };
            if event.starts_with("CTRL-EVENT-SCAN-FAILED") {
                if self.refused.is_some() {
                    continue;
                }
                return Err("Wi-Fi scan failed; try again".into());
            }
            if event == "CTRL-EVENT-SCAN-RESULTS" {
                return Control::at(paths)?.request(&Request::ScanResults).map(Some);
            }
        }
        if self.monitor.is_some() && self.refused.is_some_and(|at| now >= at) {
            match self.ask(paths, now) {
                Err(e) if is_restarting(&e) => self.refused = Some(now + SCAN_AGAIN),
                asked => asked?,
            }
        }
        Ok(None)
    }
}
impl Wifi {
    pub fn spawn(log: Observer) -> io::Result<Self> {
        let (tx, rx) = sync_channel(8);
        let (et, er) = sync_channel(2);
        thread::Builder::new()
            .name("wifi".into())
            .spawn(move || run(log, rx, et, Paths::default()))?;
        Ok(Self {
            commands: tx,
            events: er,
        })
    }
}
// Control socket failures are missing observations, not radio link events.
// Keep the last known association for counters only; the UI still receives the
// current ERROR/STARTING state and must not present stale connectivity as live.
fn association_transition(previous: &mut Option<bool>, state: &str) -> (bool, bool) {
    let connected = match state {
        "COMPLETED" => true,
        "OFF" | "DISCONNECTED" | "INACTIVE" | "INTERFACE_DISABLED" => false,
        _ => return (false, false),
    };
    let connects = connected && *previous != Some(true);
    let disconnects = !connected && *previous == Some(true);
    *previous = Some(connected);
    (connects, disconnects)
}

/// The radio is off and nobody asked for anything for a while: only a switch outside this worker
/// could change that, and those send `Refresh`.
fn poll_interval(state: &str, since_command: Duration) -> Duration {
    if state == "OFF" && since_command >= Duration::from_secs(60) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(3)
    }
}

/// A saved network is refused only when it is no longer there.
fn gone(error: String) -> String {
    match error == REJECTED {
        true => NOT_SAVED.to_owned(),
        false => error,
    }
}

fn run(log: Observer, rx: Receiver<Command>, et: SyncSender<Status>, paths: Paths) {
    let mut current = Status::default();
    let mut scan: Option<Scan> = None;
    let mut hearing: Option<Scan> = None;
    let mut hearings = 0;
    let mut last = String::new();
    let mut last_association = None;
    let mut operation_error = None;
    let mut refresh = Instant::now() - Duration::from_secs(4);
    let mut inventory_refresh = refresh;
    let mut publish = true;
    let mut join: Option<PendingJoin> = None;
    let mut attempts = 0u64;
    let mut forgettings = 0;
    let mut commanded = Instant::now();
    loop {
        let wait = if scan.is_some() || hearing.is_some() || join.is_some() || publish {
            Duration::from_millis(200)
        } else {
            poll_interval(&current.state, commanded.elapsed())
        };
        let command = match rx.recv_timeout(wait) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(c) => {
                commanded = Instant::now();
                c
            }
            Err(RecvTimeoutError::Timeout) => Command::Refresh,
        };
        let id = log.correlation();
        let explicit = !matches!(command, Command::Refresh | Command::Hear(_));
        if explicit {
            hearing = None;
        }
        let scanning = matches!(command, Command::Scan);
        let duplicate_scan = scanning && scan.is_some();
        if explicit && !duplicate_scan {
            operation_error = None;
            current.error = None;
        }
        // Any other owner command ends a join still being checked (its block
        // is removed again unless it connected).
        if explicit && !matches!(command, Command::Scan) {
            if let Some(pending) = join.take() {
                let _ = pending.finish(&paths, JoinOutcome::Failed);
                current.join = None;
            }
        }
        let result = match command {
            Command::Stop | Command::Refresh => Ok(()),
            Command::Hear(true) => {
                let free = scan.is_none() && join.is_none() && hearing.is_none();
                if free && paths.power().unwrap_or(false) {
                    let mut job = Scan::new(id, Instant::now());
                    job.afresh = true;
                    hearing = Some(job);
                }
                Ok(())
            }
            Command::Hear(false) => {
                (hearing, current.heard) = (None, None);
                Ok(())
            }
            Command::Power(on) | Command::Wake(on) => {
                let chosen = matches!(command, Command::Power(_));
                if !on || scan.is_none() {
                    scan = None;
                    current.scan = RadioScan::Idle;
                }
                log.emit(
                    Level::Info,
                    "wifi",
                    "radio_power",
                    "Wi-Fi radio requested",
                    Some(id),
                    json!({"enabled":on,"for_a_search":!chosen}),
                );
                paths.radio(on, chosen)
            }
            Command::Scan if duplicate_scan => Ok(()),
            Command::Scan => {
                current.scan = RadioScan::Starting;
                let _ = et.try_send(current.clone());
                log.emit(
                    Level::Info,
                    "wifi",
                    "scan_start",
                    "Wi-Fi scan requested",
                    Some(id),
                    json!({"enable_if_off":true}),
                );
                scan = Some(Scan::new(id, Instant::now()));
                paths.radio(true, true)
            }
            Command::Connect {
                ssid,
                password,
                hidden,
            } => {
                log.emit(
                    Level::Info,
                    "wifi",
                    "connect",
                    "Wi-Fi connection requested",
                    Some(id),
                    json!({"ssid":ssid}),
                );
                attempts += 1;
                PendingJoin::start(&paths, attempts, &ssid, Some(&password), None, hidden).map(
                    |pending| {
                        current.join = Some(Join {
                            attempt: pending.attempt,
                            ssid: ssid.clone(),
                            outcome: JoinOutcome::Checking,
                            unsaved: false,
                        });
                        join = Some(pending);
                    },
                )
            }
            Command::Disconnect => {
                Control::at(&paths).and_then(|c| c.request(&Request::Disconnect).map(|_| ()))
            }
            Command::Saved(network) => {
                let ssid = current
                    .saved
                    .iter()
                    .find(|n| n.saved_id == Some(network))
                    .map(|n| n.ssid.clone())
                    .unwrap_or_default();
                attempts += 1;
                let started =
                    PendingJoin::start(&paths, attempts, &ssid, None, Some(network), false);
                started.map_err(gone).map(|pending| {
                    current.join = Some(Join {
                        attempt: pending.attempt,
                        ssid,
                        outcome: JoinOutcome::Checking,
                        unsaved: false,
                    });
                    join = Some(pending);
                })
            }
            Command::Forget(id) => Control::at(&paths).and_then(|c| {
                c.request(&Request::Remove { id }).map_err(gone)?;
                save(&c)
            }),
            Command::ForgetAll => {
                let done = Control::at(&paths).and_then(|c| forget_all(&c));
                forgettings += 1;
                current.forgot = Some(Forgot {
                    run: forgettings,
                    all: done.is_ok(),
                });
                done
            }
        };
        if let Err(e) = result {
            log.add("wifi_errors", 1.);
            log.emit(
                Level::Warn,
                "wifi",
                "operation_failed",
                &e,
                Some(id),
                json!({"interface":"wpa_supplicant control","recovery_attempted":false}),
            );
            if scanning {
                current.scan = RadioScan::Failed { message: e.clone() };
                scan = None;
            }
            operation_error = Some(e);
        }
        if explicit || refresh.elapsed() >= Duration::from_secs(3) {
            let inventory_due = explicit || inventory_refresh.elapsed() >= Duration::from_secs(30);
            let mut s = status_with_inventory(&paths, Some(&current), inventory_due);
            if inventory_due {
                inventory_refresh = Instant::now();
            }
            s.scan = current.scan.clone();
            s.join = current.join.clone();
            s.heard = current.heard.take();
            s.forgot = current.forgot;
            current = s;
            refresh = Instant::now();
            publish = true;
        }
        if let Some(job) = hearing.as_mut() {
            let results = job.results(&paths, Instant::now());
            if let Some(results) = results.transpose() {
                hearings += 1;
                current.heard = Some(Arc::new(Hearing {
                    run: hearings,
                    found: results.and_then(|text| heard(&text)),
                }));
                (hearing, publish) = (None, true);
            }
        }
        if let Some(job) = scan.as_mut() {
            let previous = current.scan.clone();
            match job.step(&paths, &mut current, Instant::now()) {
                Ok(()) => {
                    if current.scan == RadioScan::Scanning && current.scan != previous {
                        log.emit(
                            Level::Info,
                            "wifi",
                            "scan_started",
                            "Wi-Fi discovery active",
                            Some(job.id),
                            json!({}),
                        );
                    }
                    if let RadioScan::Complete { found } = current.scan {
                        log.emit(
                            Level::Info,
                            "wifi",
                            "scan_complete",
                            "Wi-Fi scan completed",
                            Some(job.id),
                            json!({"count":found}),
                        );
                    }
                }
                Err(e) => {
                    log.add("wifi_errors", 1.);
                    log.emit(
                        Level::Warn,
                        "wifi",
                        "scan_failed",
                        &e,
                        Some(job.id),
                        json!({"recovery_attempted":false}),
                    );
                    current.scan = RadioScan::Failed { message: e.clone() };
                    operation_error = Some(e);
                }
            }
            publish |= current.scan != previous;
            if !current.scan.active() {
                scan = None;
            }
        }
        if let Some(pending) = join.as_mut() {
            if let Some(outcome) = pending.step(&paths, Instant::now()) {
                let finished = pending.finish(&paths, outcome);
                log.emit(
                    if outcome == JoinOutcome::Joined {
                        Level::Info
                    } else {
                        Level::Warn
                    },
                    "wifi",
                    "join_result",
                    "Wi-Fi join checked",
                    Some(id),
                    json!({"outcome":format!("{outcome:?}"),"new_network":pending.added,
                        "cleanup_error":finished.as_ref().err()}),
                );
                current.join = Some(Join {
                    attempt: pending.attempt,
                    ssid: pending.ssid.clone(),
                    outcome,
                    unsaved: outcome == JoinOutcome::Joined && finished.is_err(),
                });
                join = None;
                // The saved list changed: read it again at once.
                inventory_refresh = Instant::now() - Duration::from_secs(60);
                refresh = Instant::now() - Duration::from_secs(4);
                publish = true;
            }
        }
        if operation_error.as_deref() == Some(NOT_SAVED) && commanded.elapsed() > TOLD {
            operation_error = None;
        }
        if operation_error.is_some() {
            current.error = operation_error.clone();
        }
        if current.state != last {
            log.emit(
                Level::Info,
                "wifi",
                "state_changed",
                "Wi-Fi state changed",
                Some(id),
                json!({"state":current.state,"ip":current.ip}),
            );
            let (connected, disconnected) =
                association_transition(&mut last_association, &current.state);
            if connected {
                log.add("wifi_connects", 1.);
            } else if disconnected {
                log.add("wifi_disconnects", 1.);
            }
            last = current.state.clone();
        }
        log.health_set(
            "wifi",
            if !current.available {
                HealthState::Unavailable
            } else if current.error.is_some()
                || (current.state == "COMPLETED" && current.readiness != "Online")
            {
                HealthState::Degraded
            } else {
                HealthState::Ok
            },
            false,
            current.error.as_deref().unwrap_or(&current.state),
        );
        if publish {
            publish = et.try_send(current.clone()).is_err();
        }
    }
}
pub fn scan_test() -> Result<serde_json::Value, String> {
    let paths = Paths::default();
    let before = paths.power().unwrap_or(false);
    let result = (|| {
        paths.radio(true, false)?;
        let mut scan = Scan::new(0, Instant::now());
        let mut s = Status {
            scan: RadioScan::Starting,
            ..Default::default()
        };
        loop {
            scan.step(&paths, &mut s, Instant::now())?;
            if let RadioScan::Complete { found } = s.scan {
                return Ok(
                    json!({"passed":true,"count":found,"available":true,"completion":"supplicant_event"}),
                );
            }
            thread::sleep(Duration::from_millis(200));
        }
    })();
    if !before {
        paths.radio(false, false)?;
    }
    result
}
pub fn saved_test(id: u32) -> Result<serde_json::Value, String> {
    let c = Control::open()?;
    let saved = c.request(&Request::ListNetworks)?;
    if !saved
        .lines()
        .skip(1)
        .any(|l| l.split('\t').next().and_then(|s| s.parse::<u32>().ok()) == Some(id))
    {
        return Err("saved network id not configured".into());
    }
    c.request(&Request::Select { id })?;
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let s = status();
        if s.readiness == "Online" {
            return Ok(
                json!({"passed":true,"state":s.state,"readiness":s.readiness,"dhcp":true,"dns":true}),
            );
        }
        if Instant::now() > until {
            return Err("saved network usable IP/route/DNS deadline exceeded".into());
        }
        thread::sleep(Duration::from_millis(250));
    }
}
/// Owner diagnostic: the Wi-Fi page's join on saved network `id`, or (wrong)
/// a new entry with its name and a wrong password. Nothing is left behind by
/// the wrong one; the saved network's own entry is never changed.
pub fn join_test(id: u32, wrong: bool) -> Result<serde_json::Value, String> {
    let paths = Paths::default();
    let c = Control::at(&paths)?;
    let count = |c: &Control| -> Result<usize, String> {
        Ok(c.request(&Request::ListNetworks)?.lines().skip(1).count())
    };
    let before = count(&c)?;
    let raw = c.request(&Request::NetworkName { id })?;
    let ssid = match raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(name) => name.to_owned(),
        None => {
            let bytes = (0..raw.len() / 2)
                .map(|i| u8::from_str_radix(raw.get(i * 2..i * 2 + 2).unwrap_or(""), 16))
                .collect::<Result<Vec<u8>, _>>()
                .map_err(|_| "unreadable network name")?;
            String::from_utf8(bytes).map_err(|_| "network name is not text")?
        }
    };
    let mut join = if wrong {
        PendingJoin::start(
            &paths,
            0,
            &ssid,
            Some("y2-wrong-password-test"),
            None,
            false,
        )?
    } else {
        PendingJoin::start(&paths, 0, &ssid, None, Some(id), false)?
    };
    let started = Instant::now();
    let outcome = loop {
        if let Some(outcome) = join.step(&paths, Instant::now()) {
            break outcome;
        }
        thread::sleep(Duration::from_millis(200));
    };
    join.finish(&paths, outcome)?;
    Ok(json!({
        "passed": outcome == if wrong { JoinOutcome::WrongPassword } else { JoinOutcome::Joined },
        "outcome": format!("{outcome:?}"),
        "seconds": started.elapsed().as_secs_f32(),
        "networks_before": before,
        "networks_after": count(&Control::at(&paths)?)?,
    }))
}
#[cfg(test)]
#[path = "wifi_request_tests.rs"]
mod request_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_save_is_tried_with_saving_allowed_and_then_reported() {
        let fake = Supplicant::new(HEADER.into());
        let c = Control::at(&fake.paths).unwrap();
        fake.save.store(1, Ordering::Relaxed);
        save(&c).unwrap();
        let sent = fake.requests.lock().unwrap().clone();
        assert!(sent.ends_with(&[
            "SAVE_CONFIG".into(),
            "SET update_config 1".into(),
            "SAVE_CONFIG".into()
        ]));
        fake.save.store(2, Ordering::Relaxed);
        assert!(save(&c).is_err());
    }

    #[test]
    fn readiness_failures_become_user_problems() {
        use reborn_core::platform::WifiProblem;
        let mut s = Status {
            readiness: "Failed".into(),
            readiness_reason: Some("wrong_key".into()),
            ..Default::default()
        };
        assert_eq!(problem(&s), Some(WifiProblem::WrongPassword));
        s.readiness_reason = Some("dhcp_timeout".into());
        assert_eq!(problem(&s), Some(WifiProblem::NoAddress));
        s.readiness = "Authenticated".into();
        s.readiness_reason = Some("dns_unavailable".into());
        assert_eq!(problem(&s), Some(WifiProblem::NoInternetNames));
        s.readiness_reason = Some("no_default_route".into());
        assert_eq!(problem(&s), None, "no address yet");
        s.ip = "192.0.2.2".into();
        assert_eq!(problem(&s), Some(WifiProblem::NoGateway));
        s.readiness = "Online".into();
        s.readiness_reason = None;
        assert_eq!(problem(&s), None);
    }
    #[test]
    fn only_a_password_verdict_says_wrong_password() {
        // F52 (aa96e00a): `not_authenticated` is the platform's plain "not
        // connected"; any reason containing `auth` showed "wrong password".
        use reborn_core::platform::WifiProblem;
        let failed = |reason: &str| {
            problem(&Status {
                readiness: "Failed".into(),
                readiness_reason: Some(reason.into()),
                ..Default::default()
            })
        };
        for reason in ["wrong_credentials", "wrong_key"] {
            assert_eq!(failed(reason), Some(WifiProblem::WrongPassword), "{reason}");
        }
        for reason in [
            "not_authenticated",
            "authentication_timeout",
            "authentication_failed",
            "authentication_rejected",
            "supplicant_unavailable",
        ] {
            assert_eq!(failed(reason), Some(WifiProblem::Other), "{reason}");
        }
        assert_eq!(failed("ap_unavailable"), Some(WifiProblem::NetworkNotFound));
        assert_eq!(failed("dhcp_nak"), Some(WifiProblem::NoAddress));
        // Our own check of a typed password still names it.
        let typed = Status {
            error: Some("WPA2 requires SSID 1..32 bytes and password 8..63 bytes".into()),
            ..Default::default()
        };
        assert_eq!(problem(&typed), Some(WifiProblem::WrongPassword));
    }
    #[test]
    fn missing_control_samples_and_scans_do_not_invent_link_cycles() {
        let mut previous = None;
        assert_eq!(
            association_transition(&mut previous, "STARTING"),
            (false, false)
        );
        assert_eq!(
            association_transition(&mut previous, "COMPLETED"),
            (true, false)
        );
        for state in [
            "ERROR",
            "STARTING",
            "SCANNING",
            "GROUP_HANDSHAKE",
            "unknown",
        ] {
            assert_eq!(association_transition(&mut previous, state), (false, false));
            assert_eq!(
                association_transition(&mut previous, "COMPLETED"),
                (false, false)
            );
        }
        assert_eq!(
            association_transition(&mut previous, "DISCONNECTED"),
            (false, true)
        );
        assert_eq!(
            association_transition(&mut previous, "ERROR"),
            (false, false)
        );
        assert_eq!(
            association_transition(&mut previous, "ASSOCIATING"),
            (false, false)
        );
        assert_eq!(
            association_transition(&mut previous, "COMPLETED"),
            (true, false)
        );
        assert_eq!(association_transition(&mut previous, "OFF"), (false, true));
        assert_eq!(association_transition(&mut previous, "OFF"), (false, false));
    }

    fn read(value: &serde_json::Value) -> Published {
        Published::deserialize(value).unwrap()
    }

    #[test]
    fn platform_readiness_rejects_old_boot_and_stale_online_claims() {
        let value = json!({"schema":1,"boot_id":"one","monotonic_s":100.0,"state":"Online","reason":null,
                   "association_id":"peer-one","ip_addresses":["192.0.2.2"]});
        let live = Status {
            state: "COMPLETED".into(),
            association_id: Some("peer-one".into()),
            ip: "192.0.2.2".into(),
            ..Default::default()
        };
        assert_eq!(
            network_readiness(&read(&value), "one", 101.0, &live)
                .unwrap()
                .0,
            "Online"
        );
        assert!(network_readiness(&read(&value), "two", 101.0, &live).is_none());
        // A late Online record still matches the live association.
        assert!(network_readiness(&read(&value), "one", 116.0, &live).is_some());
        assert!(network_readiness(&read(&value), "one", 146.0, &live).is_none());
        assert!(network_readiness(&read(&value), "one", 99.0, &live).is_none());
        let mut acquiring = value.clone();
        acquiring["state"] = json!("AcquiringIP");
        assert!(network_readiness(&read(&acquiring), "one", 114.0, &live).is_some());
        assert!(network_readiness(&read(&acquiring), "one", 116.0, &live).is_none());
    }
    #[test]
    fn online_readiness_must_match_current_association_and_address() {
        let value = json!({"schema":1,"boot_id":"one","monotonic_s":100.0,"state":"Online",
                           "association_id":"peer-one","ip_addresses":["192.0.2.2"]});
        let mut live = Status {
            state: "COMPLETED".into(),
            association_id: Some("peer-two".into()),
            ip: "192.0.2.2".into(),
            ..Default::default()
        };
        assert!(network_readiness(&read(&value), "one", 101.0, &live).is_none());
        live.association_id = Some("peer-one".into());
        assert!(network_readiness(&read(&value), "one", 101.0, &live).is_some());
        live.ip = "192.0.2.3".into();
        assert!(network_readiness(&read(&value), "one", 101.0, &live).is_none());
        live.ip = "192.0.2.2".into();
        live.state = "ERROR".into();
        assert!(network_readiness(&read(&value), "one", 101.0, &live).is_none());
    }
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize},
        Arc, Mutex,
    };
    const HEADER: &str = "bssid / frequency / signal level / flags / ssid\n";
    struct Supplicant {
        root: PathBuf,
        paths: Paths,
        interface: UnixDatagram,
        monitor: Arc<Mutex<Option<PathBuf>>>,
        scans: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<String>>>,
        /// LIST_NETWORKS rows after the header (`id\tssid\tany\t`).
        saved: Arc<Mutex<String>>,
        /// SAVE_CONFIG: 0 works, 1 needs `update_config`, 2 never works.
        save: Arc<AtomicUsize>,
        /// REMOVE_NETWORK takes the network out of `saved`.
        removes: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        worker: Option<thread::JoinHandle<()>>,
    }
    impl Supplicant {
        fn new(results: String) -> Self {
            Self::with_status_delay(results, Duration::ZERO)
        }
        fn with_status_delay(results: String, status_delay: Duration) -> Self {
            let root = std::env::temp_dir().join(format!(
                "rb-wifi-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let paths = Paths {
                old_ways: OldWays::Open,
                socket: root.join("none"),
                controls: root.join("wpa"),
                clients: root.join("clients"),
                rfkill: root.join("rfkill"),
                preference: root.join("enabled"),
            };
            for d in [&paths.controls, &paths.clients, &paths.rfkill.join("radio")] {
                fs::create_dir_all(d).unwrap();
            }
            for (name, value) in [("type", "wlan\n"), ("soft", "1\n"), ("hard", "0\n")] {
                fs::write(paths.rfkill.join("radio").join(name), value).unwrap();
            }
            fs::write(&paths.preference, "0\n").unwrap();
            let global = UnixDatagram::bind(paths.controls.join("global")).unwrap();
            let interface = UnixDatagram::bind(paths.controls.join("test-radio")).unwrap();
            let iface = interface.try_clone().unwrap();
            global.set_nonblocking(true).unwrap();
            iface.set_nonblocking(true).unwrap();
            let monitor = Arc::new(Mutex::new(None));
            let m = monitor.clone();
            let scans = Arc::new(AtomicUsize::new(0));
            let count = scans.clone();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let observed_requests = requests.clone();
            let saved = Arc::new(Mutex::new(String::new()));
            let listed = saved.clone();
            let save = Arc::new(AtomicUsize::new(0));
            let saving = save.clone();
            let forgets = Arc::new(AtomicBool::new(false));
            let removes = forgets.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let ending = stop.clone();
            let worker = thread::spawn(move || {
                while !ending.load(Ordering::Relaxed) {
                    for socket in [&global, &iface] {
                        let mut buf = [0; 4096];
                        let Ok((n, from)) = socket.recv_from(&mut buf) else {
                            continue;
                        };
                        let from = from.as_pathname().unwrap();
                        let command = std::str::from_utf8(&buf[..n]).unwrap();
                        observed_requests.lock().unwrap().push(command.to_owned());
                        let response = match command {
                            "PING" => "PONG\n",
                            "ATTACH" => {
                                *m.lock().unwrap() = Some(from.to_path_buf());
                                "OK\n"
                            }
                            "DETACH" => {
                                // Per client, as the supplicant does.
                                let mut attached = m.lock().unwrap();
                                if attached.as_deref() == Some(from) {
                                    *attached = None;
                                }
                                "OK\n"
                            }
                            "SCAN" | "SCAN only_new=1" => {
                                count.fetch_add(1, Ordering::Relaxed);
                                "OK\n"
                            }
                            "STATUS" => {
                                thread::sleep(status_delay);
                                "wpa_state=DISCONNECTED\n"
                            }
                            "SCAN_RESULTS" => &results,
                            "LIST_NETWORKS" => &format!(
                                "network id / ssid / bssid / flags\n{}",
                                listed.lock().unwrap()
                            ),
                            "ADD_NETWORK" => "3\n",
                            c if removes.load(Ordering::Relaxed)
                                && c.starts_with("REMOVE_NETWORK ") =>
                            {
                                let gone = format!("{}\t", &c["REMOVE_NETWORK ".len()..]);
                                let mut saved = listed.lock().unwrap();
                                let left = saved.lines().filter(|l| !l.starts_with(&gone));
                                let left: String = left.map(|l| format!("{l}\n")).collect();
                                *saved = left;
                                "OK\n"
                            }
                            c if c.starts_with("GET_NETWORK ") && c.ends_with(" ssid") => {
                                let id = c.split(' ').nth(1).unwrap_or("");
                                &listed
                                    .lock()
                                    .unwrap()
                                    .lines()
                                    .find(|l| l.split('\t').next() == Some(id))
                                    .and_then(|l| l.split('\t').nth(1))
                                    .map_or("FAIL\n".to_owned(), |name| format!("\"{name}\"\n"))
                            }
                            "SET update_config 1" => {
                                let _ = saving.compare_exchange(
                                    1,
                                    0,
                                    Ordering::Relaxed,
                                    Ordering::Relaxed,
                                );
                                "OK\n"
                            }
                            "SAVE_CONFIG" if saving.load(Ordering::Relaxed) > 0 => "FAIL\n",
                            c if [
                                "SET_NETWORK ",
                                "SELECT_NETWORK ",
                                "REMOVE_NETWORK ",
                                "ENABLE_NETWORK ",
                            ]
                            .iter()
                            .any(|p| c.starts_with(p))
                                || c == "SAVE_CONFIG" =>
                            {
                                "OK\n"
                            }
                            _ => "FAIL\n",
                        };
                        let _ = socket.send_to(response.as_bytes(), from);
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            });
            Self {
                root,
                paths,
                interface,
                monitor,
                scans,
                requests,
                saved,
                save,
                removes: forgets,
                stop,
                worker: Some(worker),
            }
        }
        fn event(&self, text: &str) {
            self.interface
                .send_to(
                    text.as_bytes(),
                    self.monitor.lock().unwrap().as_ref().unwrap(),
                )
                .unwrap();
        }
    }
    impl Drop for Supplicant {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.worker.take().unwrap().join().unwrap();
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    fn wait_for(rx: &Receiver<Status>, test: impl Fn(&Status) -> bool) -> Status {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let s = rx
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap();
            if test(&s) {
                return s;
            }
        }
    }
    fn outcome(join: &mut PendingJoin, paths: &Paths) -> JoinOutcome {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(outcome) = join.step(paths, Instant::now()) {
                return outcome;
            }
            assert!(Instant::now() < until, "no join outcome");
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn a_hidden_network_is_probed_by_name() {
        // Y2Reborn #61: a network that is not broadcast never shows in a scan.
        let fake = Supplicant::new(HEADER.into());
        fake.paths.radio(true, false).unwrap();
        let probes = |fake: &Supplicant| {
            let sent = fake.requests.lock().unwrap().clone();
            sent.iter().any(|r| r == "SET_NETWORK 3 scan_ssid 1")
        };
        PendingJoin::start(&fake.paths, 1, "Attic", Some("password1"), None, true).unwrap();
        assert!(probes(&fake));
        fake.requests.lock().unwrap().clear();
        PendingJoin::start(&fake.paths, 2, "Home", Some("password1"), None, false).unwrap();
        assert!(!probes(&fake), "a visible network is not probed");
    }
    /// y2r-ski8.
    #[test]
    fn all_networks_are_forgotten_only_when_none_is_left_and_that_is_saved() {
        let fake = Supplicant::new(HEADER.into());
        fake.paths.radio(true, false).unwrap();
        let log = Observer::new(&fake.root.join("logs")).unwrap();
        let (tx, rx) = sync_channel(8);
        let (et, er) = sync_channel(2);
        let paths = fake.paths.clone();
        let worker = thread::spawn(move || run(log, rx, et, paths));
        // More than the page lists.
        let many: String = (0..200).map(|n| format!("{n}\tNet {n}\tany\t\n")).collect();
        *fake.saved.lock().unwrap() = many;
        for (run, removes, save, all) in [
            (1, false, 0, false),
            (2, true, 2, false),
            (3, true, 0, true),
        ] {
            fake.removes.store(removes, Ordering::Relaxed);
            fake.save.store(save, Ordering::Relaxed);
            tx.send(Command::ForgetAll).unwrap();
            let told = wait_for(&er, |s| s.forgot.is_some_and(|f| f.run == run));
            assert_eq!(told.forgot, Some(Forgot { run, all }));
        }
        assert_eq!(*fake.saved.lock().unwrap(), "");
        fs::remove_file(fake.paths.controls.join("test-radio")).unwrap();
        tx.send(Command::ForgetAll).unwrap();
        let told = wait_for(&er, |s| s.forgot.is_some_and(|f| f.run == 4));
        assert!(!told.forgot.unwrap().all, "nobody was there to ask");
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn a_join_is_saved_only_when_it_connects() {
        // Y2Reborn #20: one wrong letter, 15 tries; each try was saved at once,
        // the list said "Saved" and nothing ever said the password was wrong.
        let fake = Supplicant::new(HEADER.into());
        fake.paths.radio(true, false).unwrap();
        *fake.saved.lock().unwrap() = "0\tHome\tany\t\n".into();
        let sent = |fake: &Supplicant| fake.requests.lock().unwrap().clone();
        let mut join =
            PendingJoin::start(&fake.paths, 1, "Home", Some("wrongpassword"), None, false).unwrap();
        assert_eq!((join.id, join.added), (3, true));
        let order = sent(&fake);
        let at = |c: &str| order.iter().position(|r| r.starts_with(c)).unwrap();
        assert!(
            at("ATTACH") < at("SELECT_NETWORK 3") && at("ADD_NETWORK") < at("SELECT_NETWORK 3")
        );
        // Another network's failure is not ours.
        fake.event("<3>CTRL-EVENT-SSID-TEMP-DISABLED id=13 ssid=\"Other\" auth_failures=1 reason=WRONG_KEY");
        fake.event("<3>CTRL-EVENT-SSID-TEMP-DISABLED id=3 ssid=\"Home\" auth_failures=1 duration=10 reason=WRONG_KEY");
        assert_eq!(outcome(&mut join, &fake.paths), JoinOutcome::WrongPassword);
        fake.requests.lock().unwrap().clear();
        join.finish(&fake.paths, JoinOutcome::WrongPassword)
            .unwrap();
        assert_eq!(sent(&fake), ["REMOVE_NETWORK 3", "ENABLE_NETWORK all"]);
        // The right password: kept, the older entry of the same name goes, and
        // the other saved networks are enabled again before saving.
        *fake.saved.lock().unwrap() =
            "0\tHome\tany\t\n1\tCafe\tany\t\n3\tHome\tany\t[CURRENT]\n".into();
        let mut join =
            PendingJoin::start(&fake.paths, 2, "Home", Some("rightpassword"), None, false).unwrap();
        fake.event(
            "<3>CTRL-EVENT-CONNECTED - Connection to aa:bb:cc:dd:ee:ff completed [id=3 id_str=]",
        );
        assert_eq!(outcome(&mut join, &fake.paths), JoinOutcome::Joined);
        fake.requests.lock().unwrap().clear();
        join.finish(&fake.paths, JoinOutcome::Joined).unwrap();
        let done = sent(&fake);
        assert!(done.contains(&"REMOVE_NETWORK 0".to_owned()));
        assert!(!done
            .iter()
            .any(|r| r == "REMOVE_NETWORK 1" || r == "REMOVE_NETWORK 3"));
        let at = |c: &str| done.iter().position(|r| r == c).unwrap();
        assert!(at("ENABLE_NETWORK all") < at("SAVE_CONFIG"));
        // F52: a handshake cut short on this side (a sleep's radio off, another
        // join) is not a password verdict; the supplicant's timeout is.
        let mut join =
            PendingJoin::start(&fake.paths, 5, "Home", Some("rightpassword"), None, false).unwrap();
        fake.event(
            "<3>CTRL-EVENT-DISCONNECTED bssid=aa:bb:cc:dd:ee:ff reason=3 locally_generated=1",
        );
        fake.event(
            "<3>CTRL-EVENT-SSID-TEMP-DISABLED id=3 ssid=\"Home\" auth_failures=1 reason=WRONG_KEY",
        );
        fake.event(
            "<3>CTRL-EVENT-CONNECTED - Connection to aa:bb:cc:dd:ee:ff completed [id=3 id_str=]",
        );
        assert_eq!(outcome(&mut join, &fake.paths), JoinOutcome::Joined);
        let mut join =
            PendingJoin::start(&fake.paths, 6, "Home", Some("wrongpassword"), None, false).unwrap();
        fake.event("<3>Authentication with aa:bb:cc:dd:ee:ff timed out.");
        fake.event(
            "<3>CTRL-EVENT-DISCONNECTED bssid=aa:bb:cc:dd:ee:ff reason=3 locally_generated=1",
        );
        fake.event(
            "<3>CTRL-EVENT-SSID-TEMP-DISABLED id=3 ssid=\"Home\" auth_failures=1 reason=WRONG_KEY",
        );
        assert_eq!(outcome(&mut join, &fake.paths), JoinOutcome::WrongPassword);
        // A saved network is selected, never removed when it fails.
        let mut join = PendingJoin::start(&fake.paths, 4, "Home", None, Some(0), false).unwrap();
        assert!(!join.added);
        fake.event("<3>CTRL-EVENT-SSID-TEMP-DISABLED id=0 ssid=\"Home\" reason=WRONG_KEY");
        assert_eq!(outcome(&mut join, &fake.paths), JoinOutcome::WrongPassword);
        fake.requests.lock().unwrap().clear();
        join.finish(&fake.paths, JoinOutcome::WrongPassword)
            .unwrap();
        assert_eq!(sent(&fake), ["ENABLE_NETWORK all"]);
        assert_eq!(
            event_network("CTRL-EVENT-CONNECTED - Connection to x completed [id=17 id_str=]"),
            Some(17)
        );
        assert_eq!(ssid_hex("\"Ab\""), "4162");
    }
    #[test]
    fn a_network_the_scan_sees_is_never_not_found_and_never_restarts_wifi() {
        // Y2Linux #83 (F79): the scan listed the network, yet three NETWORK-NOT-FOUND events
        // made the join restart Wi-Fi and cut off the association that was under way.
        let fake = Supplicant::new(format!(
            "{HEADER}a\t2437\t-57\t[WPA2-PSK-CCMP][ESS]\tHome\n"
        ));
        fake.paths.radio(true, false).unwrap();
        *fake.saved.lock().unwrap() = "1\tHome\tany\t\n".into();
        let mut join = PendingJoin::start(&fake.paths, 5, "Home", None, Some(1), false).unwrap();
        for _ in 0..5 {
            fake.event("<3>CTRL-EVENT-NETWORK-NOT-FOUND");
        }
        thread::sleep(Duration::from_millis(50));
        assert_eq!(join.step(&fake.paths, Instant::now()), None, "still trying");
        assert!(
            join.retry.is_some() && join.restarting.is_none(),
            "no restart"
        );
        // At its deadline it failed; it was not "not found", so nothing restarts.
        let late = join.deadline + Duration::from_secs(1);
        assert_eq!(join.step(&fake.paths, late), Some(JoinOutcome::Failed));
    }
    #[test]
    fn a_join_that_finds_nothing_restarts_wifi_once_and_tries_again() {
        // Y2Linux #83: after Wi-Fi came on, its scans missed the network for 34 s; the owner's
        // off and on found it in 3 s.
        let fake = Supplicant::new(HEADER.into());
        fake.paths.radio(true, false).unwrap();
        *fake.saved.lock().unwrap() = "0\tCafe\tany\t\n1\tHome\tany\t\n".into();
        let sent = |fake: &Supplicant| fake.requests.lock().unwrap().clone();
        let not_found = |join: &mut PendingJoin| {
            for _ in 0..3 {
                fake.event("<3>CTRL-EVENT-NETWORK-NOT-FOUND");
            }
            outcome(join, &fake.paths)
        };
        // A typed password: the block goes before the restart and is added again after it.
        let mut join =
            PendingJoin::start(&fake.paths, 3, "Home", Some("rightpassword"), None, false).unwrap();
        fake.requests.lock().unwrap().clear();
        let until = Instant::now() + Duration::from_secs(5);
        while join.retry.is_some() {
            fake.event("<3>CTRL-EVENT-NETWORK-NOT-FOUND");
            assert_eq!(join.step(&fake.paths, Instant::now()), None);
            assert!(Instant::now() < until, "no restart");
            thread::sleep(Duration::from_millis(10));
        }
        let order = sent(&fake);
        let at = |c: &str| order.iter().position(|r| r.starts_with(c)).unwrap();
        assert!(
            at("REMOVE_NETWORK 3") < at("ADD_NETWORK") && at("ADD_NETWORK") < at("SELECT_NETWORK")
        );
        assert!(
            fake.paths.power().unwrap(),
            "Wi-Fi is on again after the restart"
        );
        // The second "not found" is the answer; its block is removed once.
        assert_eq!(not_found(&mut join), JoinOutcome::NotFound);
        fake.requests.lock().unwrap().clear();
        join.finish(&fake.paths, JoinOutcome::NotFound).unwrap();
        assert_eq!(sent(&fake), ["REMOVE_NETWORK 3", "ENABLE_NETWORK all"]);
        // A saved network is found again by its name and selected, never removed.
        let mut join = PendingJoin::start(&fake.paths, 4, "Home", None, Some(1), false).unwrap();
        fake.requests.lock().unwrap().clear();
        while join.retry.is_some() {
            fake.event("<3>CTRL-EVENT-NETWORK-NOT-FOUND");
            assert_eq!(join.step(&fake.paths, Instant::now()), None);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(sent(&fake).contains(&"SELECT_NETWORK 1".to_owned()));
        assert!(!sent(&fake).iter().any(|r| r.starts_with("REMOVE_NETWORK")));
        fake.event(
            "<3>CTRL-EVENT-CONNECTED - Connection to aa:bb:cc:dd:ee:ff completed [id=1 id_str=]",
        );
        assert_eq!(outcome(&mut join, &fake.paths), JoinOutcome::Joined);
    }
    #[test]
    fn a_failed_network_that_is_no_longer_saved_is_not_a_problem() {
        let mut s = Status {
            readiness: "Failed".into(),
            readiness_reason: Some("wrong_credentials".into()),
            failed_network_id: Some(3),
            saved: vec![Network {
                ssid: "Home".into(),
                saved_id: Some(0),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(problem(&s), None);
        s.failed_network_id = Some(0);
        assert_eq!(
            problem(&s),
            Some(reborn_core::platform::WifiProblem::WrongPassword)
        );
        s.join = Some(Join {
            attempt: 1,
            ssid: "Home".into(),
            outcome: JoinOutcome::Checking,
            unsaved: false,
        });
        assert_eq!(problem(&s), None);
    }
    #[test]
    fn status_survives_measured_vendor_statistics_delay() {
        let fake = Supplicant::with_status_delay(HEADER.into(), Duration::from_millis(2100));
        fake.paths.radio(true, false).unwrap();
        let status = status_at(&fake.paths);
        assert_eq!(status.state, "DISCONNECTED");
        assert!(status.error.is_none());
    }
    #[test]
    fn status_refresh_reuses_inventory_and_keeps_live_association() {
        let fake = Supplicant::new(format!("{HEADER}a\t2412\t-50\t[ESS]\tHome\n"));
        fake.paths.radio(true, false).unwrap();
        let first = status_at(&fake.paths);
        assert_eq!(first.networks.len(), 1);
        fake.requests.lock().unwrap().clear();
        let next = status_with_inventory(&fake.paths, Some(&first), false);
        assert_eq!(next.state, "DISCONNECTED");
        assert_eq!(next.networks[0].ssid, "Home");
        assert_eq!(*fake.requests.lock().unwrap(), ["PING", "STATUS"]);
        // A known association change invalidates the cached discovery snapshot.
        let stale = Status {
            state: "COMPLETED".into(),
            ..first
        };
        fake.requests.lock().unwrap().clear();
        status_with_inventory(&fake.paths, Some(&stale), false);
        assert!(fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "SCAN_RESULTS"));
        assert!(fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "LIST_NETWORKS"));
        // Explicit operations and the bounded inventory tick request a fresh list.
        fake.requests.lock().unwrap().clear();
        status_at(&fake.paths);
        assert!(fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "LIST_NETWORKS"));
    }
    #[test]
    fn a_list_that_is_not_answered_stays_as_it_was() {
        let silent = Supplicant::new("FAIL\n".into());
        silent.paths.radio(true, false).unwrap();
        let home = Network {
            ssid: "Home".into(),
            ..Default::default()
        };
        let known = Status {
            state: "DISCONNECTED".into(),
            networks: vec![home],
            ..Default::default()
        };
        let next = status_with_inventory(&silent.paths, Some(&known), true);
        assert_eq!(next.networks.len(), 1);
    }
    #[test]
    fn a_radio_left_off_is_polled_slowly_until_someone_asks() {
        let s = Duration::from_secs;
        assert_eq!(poll_interval("OFF", s(59)), s(3));
        assert_eq!(poll_interval("OFF", s(60)), s(30));
        for on in ["COMPLETED", "DISCONNECTED", "SCANNING", "ERROR", ""] {
            assert_eq!(poll_interval(on, s(3600)), s(3), "{on}");
        }
    }
    #[test]
    fn disabled_radio_is_off_and_healthy_without_an_interface() {
        let fake = Supplicant::new(HEADER.into());
        fs::remove_file(fake.paths.controls.join("test-radio")).unwrap();
        let s = status_at(&fake.paths);
        assert!(s.available && !s.enabled && s.error.is_none());
        assert_eq!(s.state, "OFF");
        assert!(fs::read_dir(&fake.paths.clients).unwrap().next().is_none());
    }
    #[test]
    fn worker_scan_enables_radio_publishes_progress_and_keeps_results() {
        let fake = Supplicant::new(format!("{HEADER}a\t2412\t-70\t[WPA2]\tHome\nb\t2412\t-30\t[WPA2]\tHome\nc\t2412\t-45\t[ESS]\tGuest\n"));
        let log = Observer::new(&fake.root.join("logs")).unwrap();
        let observer = log.clone();
        let (tx, rx) = sync_channel(8);
        let (et, er) = sync_channel(2);
        let paths = fake.paths.clone();
        let worker = thread::spawn(move || run(observer, rx, et, paths));
        tx.send(Command::Scan).unwrap();
        wait_for(&er, |s| s.scan == RadioScan::Starting);
        wait_for(&er, |s| s.scan == RadioScan::Scanning);
        assert_eq!(fake.paths.power(), Some(true));
        assert_eq!(fs::read_to_string(&fake.paths.preference).unwrap(), "1\n");
        tx.send(Command::Scan).unwrap(); // does not restart an active scan
        fake.event("<3>CTRL-EVENT-SCAN-RESULTS");
        let done = wait_for(&er, |s| matches!(s.scan, RadioScan::Complete { .. }));
        assert_eq!(done.scan, RadioScan::Complete { found: 2 });
        assert_eq!(done.networks[0].ssid, "Home");
        assert_eq!(done.networks[0].signal, -30);
        assert_eq!(fake.scans.load(Ordering::Relaxed), 1);
        tx.send(Command::Refresh).unwrap();
        wait_for(&er, |s| s.scan == RadioScan::Complete { found: 2 });
        tx.send(Command::Power(false)).unwrap();
        let off = wait_for(&er, |s| s.state == "OFF");
        assert_eq!(off.scan, RadioScan::Idle);
        assert!(off.networks.is_empty() && off.error.is_none());
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        let events = log.events(100, Some("wifi"), None, None);
        let scans: Vec<_> = events
            .iter()
            .filter(|e| e.event.starts_with("scan_"))
            .collect();
        assert_eq!(scans.len(), 3);
        assert!(scans
            .iter()
            .all(|e| e.correlation_id == scans[0].correlation_id));
    }
    #[test]
    fn a_searchs_wake_leaves_the_listeners_choice_as_saved() {
        let fake = Supplicant::new(HEADER.into());
        let log = Observer::new(&fake.root.join("logs")).unwrap();
        let (tx, rx) = sync_channel(8);
        let (et, er) = sync_channel(2);
        let paths = fake.paths.clone();
        let worker = thread::spawn(move || run(log, rx, et, paths));
        let saved = || fs::read_to_string(&fake.paths.preference).unwrap();
        for (command, on, choice) in [
            (Command::Power(false), false, "0\n"),
            (Command::Wake(true), true, "0\n"),
            (Command::Wake(false), false, "0\n"),
            (Command::Power(true), true, "1\n"),
            (Command::Wake(false), false, "1\n"),
        ] {
            tx.send(command).unwrap();
            wait_for(&er, |s| s.enabled == on);
            assert_eq!((fake.paths.power(), &*saved()), (Some(on), choice));
        }
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn a_scan_for_an_app_lists_each_access_point_and_shows_nowhere() {
        let results = [
            "aa:aa\t2412\t-70\t[WPA2]\tHome\n",
            "bb:bb\t5180\t-30\t[WPA2]\tHome\n",
            "cc:cc\t2437\t-45\t[ESS]\t\n",
        ];
        let fake = Supplicant::new(format!("{HEADER}{}", results.concat()));
        let logs = fake.root.join("logs");
        let log = Observer::new(&logs).unwrap();
        let (tx, rx) = sync_channel(8);
        let (et, er) = sync_channel(2);
        let paths = fake.paths.clone();
        let worker = thread::spawn(move || run(log, rx, et, paths));
        // Off: it wakes nothing and scans nothing.
        tx.send(Command::Hear(true)).unwrap();
        tx.send(Command::Refresh).unwrap();
        wait_for(&er, |s| !s.enabled);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(fake.scans.load(Ordering::Relaxed), 0);
        assert_eq!(fake.paths.power(), Some(false));
        tx.send(Command::Wake(true)).unwrap();
        wait_for(&er, |s| s.enabled);
        for run in 1..=2 {
            tx.send(Command::Hear(true)).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while fake.scans.load(Ordering::Relaxed) < run && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            fake.event("<3>CTRL-EVENT-SCAN-RESULTS");
            let told = wait_for(&er, |s| {
                s.heard.as_ref().is_some_and(|h| h.run == run as u64)
            });
            assert_eq!(told.scan, RadioScan::Idle, "not on the Wi-Fi page");
            let line = serde_json::to_string(&told).unwrap() + &format!("{told:?}");
            assert!(
                !line.contains("bb:bb") && !line.contains("heard\":"),
                "{line}"
            );
            let found = told.heard.unwrap().found.clone().unwrap();
            let seen: Vec<_> = (found.iter())
                .map(|h| (&*h.address, &*h.name, h.dbm, h.mhz))
                .collect();
            assert_eq!(
                seen,
                [
                    ("aa:aa", "Home", -70, 2412),
                    ("bb:bb", "Home", -30, 5180),
                    ("cc:cc", "", -45, 2437)
                ]
            );
        }
        assert_eq!(fs::read_to_string(&fake.paths.preference).unwrap(), "0\n");
        let scans: Vec<_> = (fake.requests.lock().unwrap().iter())
            .filter(|r| r.starts_with("SCAN") && *r != "SCAN_RESULTS")
            .cloned()
            .collect();
        assert_eq!(scans, ["SCAN only_new=1"; 2], "nothing older");
        // The worker's own look at the radio keeps the list.
        let later = er.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(later.heard.is_some_and(|h| h.run == 2));
        // The listener's scan goes before it.
        tx.send(Command::Hear(true)).unwrap();
        tx.send(Command::Scan).unwrap();
        wait_for(&er, |s| s.scan == RadioScan::Scanning);
        fake.event("<3>CTRL-EVENT-SCAN-RESULTS");
        wait_for(&er, |s| {
            s.scan == RadioScan::Complete { found: 1 } || s.scan == RadioScan::Complete { found: 2 }
        });
        tx.send(Command::Hear(false)).unwrap();
        tx.send(Command::Refresh).unwrap();
        wait_for(&er, |s| s.heard.is_none());
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        for file in fs::read_dir(&logs).unwrap().flatten() {
            let text = fs::read_to_string(file.path()).unwrap_or_default();
            assert!(!text.contains("bb:bb"), "an address in a log");
        }
    }
    #[test]
    fn a_scan_for_an_app_leaves_a_join_alone() {
        let fake = Supplicant::new(HEADER.into());
        fake.paths.radio(true, false).unwrap();
        let log = Observer::new(&fake.root.join("logs")).unwrap();
        let (tx, rx) = sync_channel(8);
        let (et, er) = sync_channel(2);
        let paths = fake.paths.clone();
        let worker = thread::spawn(move || run(log, rx, et, paths));
        tx.send(Command::Connect {
            ssid: "Home".into(),
            password: "password1".into(),
            hidden: false,
        })
        .unwrap();
        let checking =
            |s: &Status| (s.join.as_ref()).is_some_and(|j| j.outcome == JoinOutcome::Checking);
        wait_for(&er, checking);
        tx.send(Command::Hear(true)).unwrap();
        thread::sleep(Duration::from_millis(600));
        while er.try_recv().is_ok() {}
        let later = er.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(checking(&later), "{:?}", later.join);
        assert_eq!(fake.scans.load(Ordering::Relaxed), 0);
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn empty_scan_completes_and_scan_timeout_is_bounded() {
        let fake = Supplicant::new(HEADER.into());
        fake.paths.radio(true, false).unwrap();
        let now = Instant::now();
        let mut scan = Scan::new(1, now);
        let mut s = Status {
            scan: RadioScan::Starting,
            ..Default::default()
        };
        scan.step(&fake.paths, &mut s, now).unwrap();
        fake.event("<3>CTRL-EVENT-SCAN-RESULTS");
        scan.step(&fake.paths, &mut s, now + Duration::from_secs(1))
            .unwrap();
        assert_eq!(s.scan, RadioScan::Complete { found: 0 });
        assert!(scan
            .step(&fake.paths, &mut s, now + Duration::from_secs(16))
            .unwrap_err()
            .contains("timed out"));
    }
    #[test]
    fn scan_waits_for_interface_then_times_out_without_false_success() {
        let fake = Supplicant::new(HEADER.into());
        fs::remove_file(fake.paths.controls.join("test-radio")).unwrap();
        fake.paths.radio(true, false).unwrap();
        let now = Instant::now();
        let mut scan = Scan::new(1, now);
        let mut s = Status {
            scan: RadioScan::Starting,
            ..Default::default()
        };
        scan.step(&fake.paths, &mut s, now).unwrap();
        assert_eq!(s.scan, RadioScan::Starting);
        assert_eq!(fake.scans.load(Ordering::Relaxed), 0);
        assert!(scan
            .step(&fake.paths, &mut s, now + Duration::from_secs(16))
            .unwrap_err()
            .contains("startup timed out"));
    }
    #[test]
    fn scan_failure_and_malformed_results_are_errors() {
        for (results, event, expected) in [
            (HEADER, "<3>CTRL-EVENT-SCAN-FAILED ret=-5", "scan failed"),
            ("garbage", "<3>CTRL-EVENT-SCAN-RESULTS", "Invalid Wi-Fi"),
        ] {
            let fake = Supplicant::new(results.into());
            fake.paths.radio(true, false).unwrap();
            let now = Instant::now();
            let mut scan = Scan::new(1, now);
            let mut s = Status {
                scan: RadioScan::Starting,
                ..Default::default()
            };
            scan.step(&fake.paths, &mut s, now).unwrap();
            fake.event(event);
            assert!(scan
                .step(&fake.paths, &mut s, now + Duration::from_secs(1))
                .unwrap_err()
                .contains(expected));
        }
    }
    #[test]
    fn failed_socket_setup_removes_client_path() {
        let fake = Supplicant::new(HEADER.into());
        assert!(Control::connect_to(&fake.root.join("missing"), &fake.paths.clients).is_err());
        assert!(fs::read_dir(&fake.paths.clients).unwrap().next().is_none());
    }
    #[test]
    fn password_encoding_cannot_inject_commands() {
        assert!(quote("x\nREMOVE_NETWORK all").is_err());
        assert!(quote("tab\there").is_err());
    }
    #[test]
    fn names_the_supplicant_prints_escaped_are_decoded() {
        // wpa_supplicant 2.12 prints these with printf_encode.
        assert_eq!(ssid_text("Home").as_deref(), Some("Home"));
        assert_eq!(ssid_text("Caf\\xc3\\xa9").as_deref(), Some("Café"));
        assert_eq!(ssid_text("a\\\"b\\\\c").as_deref(), Some("a\"b\\c"));
        assert_eq!(ssid_text("tab\\there").as_deref(), Some("tab\there"));
        assert_eq!(ssid_text("\\xe2\\x82\\xac5").as_deref(), Some("€5"));
        // A stray backslash or a bad hex escape stays as written.
        assert_eq!(ssid_text("a\\q").as_deref(), Some("a\\q"));
        assert_eq!(ssid_text("a\\x+f").as_deref(), Some("a\\x+f"));
        // Hidden networks have no name.
        assert_eq!(ssid_text(""), None);
        assert_eq!(ssid_text("\\x00\\x00\\x00"), None);
        // What the join sends back is the name the user saw.
        assert_eq!(
            hex_ssid(&ssid_text("Caf\\xc3\\xa9").unwrap()),
            hex_ssid("Café")
        );
    }
    #[test]
    fn scan_results_and_saved_networks_use_the_real_name() {
        let scan = format!(
            "{HEADER}aa:bb:cc:00:00:01\t2412\t-40\t[WPA2-PSK][ESS]\tCaf\\xc3\\xa9\n\
             aa:bb:cc:00:00:02\t2412\t-50\t[ESS]\t\\x00\\x00\\x00\n\
             aa:bb:cc:00:00:03\t2412\t-60\t[ESS]\t\n"
        );
        let found = networks(&scan).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ssid, "Café");
    }
    #[test]
    fn passwords_and_names_reach_the_supplicant_unchanged() {
        // wpa_config_parse_string: after the first quote, everything up to the
        // last quote, no escapes.
        fn supplicant_reads(value: &str) -> &str {
            let inner = value.strip_prefix('"').unwrap();
            &inner[..inner.rfind('"').unwrap()]
        }
        for password in [
            "plain-password",
            "a\"b\\c",
            "ends with quote\"",
            "\"\"\"\"\"\"\"\"",
            "back\\slash",
        ] {
            assert_eq!(supplicant_reads(&quote(password).unwrap()), password);
        }
        assert_eq!(hex_ssid("Café \"5G\""), "436166c3a92022354722");
        assert_eq!(hex_ssid("Zyxel_7941"), "5a7978656c5f37393431");
    }
}

#[cfg(test)]
mod ui_security_tests {
    use super::Network;
    #[test]
    fn only_supported_security_can_be_connected_from_the_wheel_ui() {
        use super::UnsupportedSecurity::{Login, Other, Wep, Wpa3};
        for (security, expected, why) in [
            ("[ESS]", Some(false), None),
            ("[WPA2-PSK-CCMP][ESS]", Some(true), None),
            // WPA2/WPA3 mixed: joined with its WPA2 password.
            ("[WPA2-PSK-CCMP][SAE-H2E][ESS][UTF-8]", Some(true), None),
            ("[WPA2-EAP-CCMP][ESS]", None, Some(Login)),
            ("[WEP][ESS]", None, Some(Wep)),
            ("[WPA3-SAE-CCMP][ESS]", None, Some(Wpa3)),
            // Y2Linux #91: WPA3 only as this supplicant (built without WPA3) prints it.
            ("[WPA2--CCMP][SAE-H2E][ESS]", None, Some(Wpa3)),
            ("[WPA2--CCMP][ESS]", None, Some(Wpa3)),
            ("[WPA2-?][ESS]", None, Some(Other)),
        ] {
            let network = Network {
                security: security.into(),
                ..Default::default()
            };
            assert_eq!(network.password_required(), expected, "{security}");
            assert_eq!(network.unsupported(), why, "{security}");
        }
    }
}
