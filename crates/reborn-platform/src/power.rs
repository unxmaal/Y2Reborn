#![forbid(unsafe_code)]
use crate::client::OldWays;
use reborn_core::platform::{BatteryState, ChargingState, LowBattery, ShutdownIntent};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use y2p_contract::power::{
    BatterySource, BatteryState as Level, Intent, IntentState, PowerRecord, ShutdownAction,
};
pub fn status() -> Value {
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
    let platform = fs::read("/run/y2/power.json")
        .ok()
        .filter(|b| b.len() <= 8192)
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| Some((PowerRecord::deserialize(&v).ok()?, v)))
        .filter(|(record, _)| {
            crate::native::monotonic_seconds()
                .is_some_and(|now| fresh_record(record, boot.trim(), now))
        });
    let mut supplies = vec![];
    for entry in fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
    {
        let mut item = json!({"name":entry.file_name().to_string_lossy()});
        for name in [
            "type",
            "status",
            "online",
            "present",
            "capacity",
            "voltage_now",
            "current_now",
            "temp",
        ] {
            // The safety owner already samples BAT0. A fresh same-boot value
            // avoids a redundant hardware ADC conversion for each UI poll.
            if name == "voltage_now" && item["type"].as_str() == Some("Battery") {
                if let Some(uv) = platform
                    .as_ref()
                    .and_then(|(record, _)| recorded_voltage(record))
                {
                    item[name] = json!(uv.to_string());
                    continue;
                }
            }
            if let Ok(v) = fs::read_to_string(entry.path().join(name)) {
                item[name] = json!(v.trim());
            }
        }
        supplies.push(item);
    }
    let platform = platform.map(|(_, value)| value);
    json!({"supplies":supplies,"backlight":backlight().map(|p|p.to_string_lossy().into_owned()),"platform":platform})
}
fn recorded_voltage(record: &PowerRecord) -> Option<u64> {
    record
        .battery
        .voltage_uv
        .and_then(|v| u64::try_from(v).ok())
        .filter(|v| *v > 0)
}
fn fresh_record(record: &PowerRecord, boot: &str, now: f64) -> bool {
    record.boot_id.as_deref() == Some(boot) && !boot.is_empty() && {
        let age = now - record.monotonic_ns as f64 / 1_000_000_000.;
        (0.0..5.0).contains(&age)
    }
}
/// The normal-user battery state: valid SOC, charging and low-battery level.
pub fn battery(status: &Value) -> BatteryState {
    let supply = status["supplies"].as_array().and_then(|supplies| {
        supplies
            .iter()
            .find(|s| s["type"].as_str() == Some("Battery"))
            .or_else(|| supplies.iter().find(|s| s["name"].as_str() == Some("BAT0")))
    });
    let status_text = supply.and_then(|s| s["status"].as_str());
    let cable = matches!(status_text, Some("Charging" | "Full" | "Not charging"));
    let charging = match status_text {
        Some("Charging") => ChargingState::Charging,
        Some("Full") => ChargingState::Full,
        Some("Discharging" | "Not charging") => ChargingState::OnBattery,
        _ => ChargingState::Unknown,
    };
    let record = PowerRecord::deserialize(&status["platform"]).ok();
    let level = match record.as_ref().map(|r| r.state) {
        Some(Level::Low) => LowBattery::Low,
        Some(Level::Critical) => LowBattery::Critical,
        Some(Level::ShutdownPending) => LowBattery::ShuttingDown,
        _ => LowBattery::Normal,
    };
    BatteryState {
        percent: record.as_ref().and_then(battery_percent),
        estimated: record.as_ref().is_some_and(|r| {
            matches!(
                r.battery.source,
                BatterySource::VoltageEstimate | BatterySource::Hybrid
            )
        }),
        charging,
        cable,
        level,
    }
}

fn battery_percent(record: &PowerRecord) -> Option<u8> {
    // `stock_oam`: the stock open-circuit estimate the platform reports
    // since POWER-FINAL-29 (charging and resting); Reborn showed no level then.
    if record.battery.source == BatterySource::Unavailable {
        return None;
    }
    u8::try_from(record.battery.percent?)
        .ok()
        .filter(|p| *p <= 100)
}
fn backlight() -> Option<PathBuf> {
    fs::read_dir("/sys/class/backlight")
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.join("bl_power").exists())
}
pub fn blank(off: bool) -> Result<(), String> {
    let path = backlight().ok_or("backlight unavailable")?;
    fs::write(path.join("bl_power"), if off { "4\n" } else { "0\n" }).map_err(|e| e.to_string())
}

/// Whether the panel backlight accepts brightness levels.
pub fn brightness_available() -> bool {
    backlight().is_some_and(|p| {
        fs::read_to_string(p.join("max_brightness"))
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .is_some_and(|max| max >= 4)
    })
}

/// Set the backlight to `percent` of its maximum (bounded to 10–100 %).
pub fn set_brightness(percent: u8) -> Result<(), String> {
    let path = backlight().ok_or("backlight unavailable")?;
    let max = fs::read_to_string(path.join("max_brightness"))
        .map_err(|e| e.to_string())?
        .trim()
        .parse::<u32>()
        .map_err(|_| "invalid backlight range")?;
    fs::write(
        path.join("brightness"),
        format!("{}\n", brightness_value(max, percent)),
    )
    .map_err(|e| e.to_string())
}

/// Keep the headphone DAC powered (true) or let it power down two idle
/// minutes later (false), through the Y2Linux kernel's hold (Beta 8.23). The
/// stock firmware keeps the DAC and its crystal running while the screen is
/// on; a marginal crystal stops after enough power cycles (#52). Best effort:
/// Ok(false) on a player without one, nothing written.
pub fn dac_hold(on: bool) -> Result<bool, String> {
    dac_hold_at(&crate::hardware::path(crate::hardware::DAC_HOLD), on)
}
fn dac_hold_at(path: &Path, on: bool) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    fs::write(path, if on { "1\n" } else { "0\n" })
        .map(|()| true)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn brightness_value(max: u32, percent: u8) -> u32 {
    let percent = u32::from(percent.clamp(reborn_core::BRIGHTNESS_MIN, 100));
    (max * percent).div_ceil(100).clamp(1, max.max(1))
}

const POWER_SOCKET: &str = "/run/y2/power.sock";

/// The ways to turn the player off.
struct TurnOff<'a> {
    /// There where the platform does it.
    contract: &'a Path,
    socket: &'a Path,
    poweroff: &'a str,
    reboot: &'a str,
    old_ways: OldWays,
}

/// Request a platform power transition through the initramfs-provided command.
/// UI code never shells out directly; this is the platform service boundary.
pub fn request_shutdown(reboot: bool) -> Result<(), String> {
    TurnOff {
        contract: Path::new("/etc/y2linux/platform-contract"),
        socket: Path::new(POWER_SOCKET),
        poweroff: "/sbin/poweroff",
        reboot: "/sbin/reboot",
        old_ways: OldWays::settled(),
    }
    .request(reboot)
}

impl TurnOff<'_> {
    fn request(&self, reboot: bool) -> Result<(), String> {
        if self.contract.exists() {
            let action = if reboot { "reboot" } else { "poweroff" };
            let request = json!({"action":action,"reason":"user"});
            return platform_request(self.socket, request).map(|_| ());
        }
        if self.old_ways == OldWays::Closed {
            return Err("no power daemon on this player".into());
        }
        let program = if reboot { self.reboot } else { self.poweroff };
        let status = Command::new(program)
            .status()
            .map_err(|e| format!("{} unavailable: {}", program, e))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{} returned {}", program, status))
        }
    }
}

fn platform_request(socket: &Path, request: Value) -> Result<Value, String> {
    accepted(&exchange(
        socket,
        &request.to_string(),
        Duration::from_millis(500),
    )?)
}

/// What the daemon answered: its result, or its refusal.
fn accepted(response: &Value) -> Result<Value, String> {
    if response["ok"] != true {
        return Err(response["error"].to_string());
    }
    Ok(response["result"].clone())
}

/// One request line and its answer; an error is a daemon that did not answer.
fn exchange(socket: &Path, request: &str, patience: Duration) -> Result<Value, String> {
    let mut client = UnixStream::connect(socket).map_err(|e| e.to_string())?;
    client
        .set_read_timeout(Some(patience))
        .map_err(|e| e.to_string())?;
    client
        .set_write_timeout(Some(patience))
        .map_err(|e| e.to_string())?;
    writeln!(client, "{request}").map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    let mut byte = [0u8];
    while data.len() < 8192 {
        if client.read(&mut byte).map_err(|e| e.to_string())? == 0 {
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        data.push(byte[0]);
    }
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}

pub fn shutdown_intent() -> Option<ShutdownIntent> {
    let data = fs::read("/run/y2/shutdown.json").ok()?;
    if data.len() > 8192 {
        return None;
    }
    let value: Intent = serde_json::from_slice(&data).ok()?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    intent(&value, boot.trim())
}

fn intent(value: &Intent, boot: &str) -> Option<ShutdownIntent> {
    if value.schema != Some(1)
        || value.state != IntentState::ShutdownPending
        || !value.boot_id.is(Some(boot))
    {
        return None;
    }
    let id = &value.id;
    (id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')).then(|| {
        ShutdownIntent {
            id: id.clone(),
            restart: value.action == ShutdownAction::Reboot,
            low_battery: value.reason.as_deref() == Some("low_battery"),
        }
    })
}

/// Told until the daemon took it: it refuses the answer of a process that is gone.
pub fn acknowledge_shutdown(id: &str, ready: bool) -> Result<(), String> {
    acknowledge(
        Path::new(POWER_SOCKET),
        id,
        ready,
        Duration::from_secs(10),
        &|| shutdown_intent().is_some_and(|i| i.id == id),
    )
}

/// `wanted`: the shutdown still waits for this answer. Each try waits 3 s, so that `limit` stays
/// within the daemon's queue of four clients.
fn acknowledge(
    socket: &Path,
    id: &str,
    ready: bool,
    limit: Duration,
    wanted: &dyn Fn() -> bool,
) -> Result<(), String> {
    let end = Instant::now() + limit;
    let request =
        json!({"operation":"ack","id":id,"outcome":if ready {"Ready"} else {"Failed"}}).to_string();
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let error = match exchange(
            socket,
            &request,
            left.clamp(Duration::from_millis(100), Duration::from_secs(3)),
        ) {
            Ok(response) => return accepted(&response).map(|_| ()),
            Err(error) => error,
        };
        if Instant::now() + Duration::from_millis(100) >= end || !wanted() {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub use y2p_contract::sleep::AwakeReason;

/// Tell the platform's energy accounting why the player is awake and where it plays
/// (`/run/y2/awake.json`, Y2Linux power plan 2026-12, phase 1a), without waiting for it.
pub fn publish_awake(reason: AwakeReason, output: &str) -> std::io::Result<()> {
    crate::contract::tell_awake(reason, output)
}

/// The player's own way, replacing the file whole.
pub(crate) fn publish_awake_at(
    path: &Path,
    reason: AwakeReason,
    output: &str,
) -> std::io::Result<()> {
    let record = y2p_contract::sleep::Awake {
        reason: Some(reason),
        output: Some(output.into()),
    };
    let next = path.with_extension("json.next");
    fs::write(
        &next,
        serde_json::to_vec(&record).map_err(std::io::Error::other)?,
    )?;
    fs::rename(&next, path)
}

/// Leave the screen timeout (seconds, 0 for never) for the apps: the platform darkens their screen.
pub fn publish_screen_timeout(seconds: u32) -> std::io::Result<()> {
    publish_screen_timeout_at(Path::new(y2p_contract::programs::SCREEN_TIMEOUT), seconds)
}

fn publish_screen_timeout_at(path: &Path, seconds: u32) -> std::io::Result<()> {
    let next = path.with_extension("next");
    fs::write(&next, format!("{seconds}\n"))?;
    fs::rename(&next, path)
}

#[cfg(test)]
#[path = "power_request_tests.rs"]
mod request_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_screen_timeout_is_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("reborn-timeout-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("screen-timeout");
        publish_screen_timeout_at(&path, 300).unwrap();
        publish_screen_timeout_at(&path, 0).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "0\n");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn the_awake_record_is_replaced_whole_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("reborn-awake-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("awake.json");
        publish_awake_at(&path, AwakeReason::HeadsetPause, "bluetooth").unwrap();
        publish_awake_at(&path, AwakeReason::Playing, "wired").unwrap();
        let read: y2p_contract::sleep::Awake =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(read.reason, Some(AwakeReason::Playing));
        assert_eq!(read.output.as_deref(), Some("wired"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn voltage_reuse_requires_fresh_same_boot_valid_observation() {
        let record = |value: Value| PowerRecord::deserialize(&value).unwrap();
        let value = record(json!({"boot_id":"one","monotonic_ns":1_000_000_000u64,
                           "battery":{"voltage_uv":3_900_000}}));
        assert!(fresh_record(&value, "one", 2.0));
        assert!(!fresh_record(&value, "two", 2.0));
        assert!(!fresh_record(&value, "one", 6.0));
        assert!(!fresh_record(&value, "one", 0.0));
        assert_eq!(recorded_voltage(&value), Some(3_900_000));
        let voltage = |uv: i64| recorded_voltage(&record(json!({"battery":{"voltage_uv":uv}})));
        assert_eq!(voltage(0), None);
        assert_eq!(voltage(-1), None);
    }
    #[test]
    fn shutdown_intent_requires_current_boot_and_pending_state() {
        let mut value = json!({"schema":1,"state":"ShutdownPending","boot_id":"one",
            "id":"12345678-1234-1234-1234-123456789abc","action":"poweroff",
            "deadline_monotonic_ns":0,"client":null,"acknowledgement":null});
        let read = |value: &Value, boot: &str| intent(&Intent::deserialize(value).ok()?, boot);
        assert!(read(&value, "one").is_some_and(|i| !i.restart && !i.low_battery));
        assert!(read(&value, "two").is_none());
        value["action"] = json!("reboot");
        assert!(read(&value, "one").is_some_and(|i| i.restart));
        value["reason"] = json!("low_battery");
        assert!(read(&value, "one").is_some_and(|i| i.low_battery));
        value["state"] = json!("Failed");
        assert!(read(&value, "one").is_none());
    }

    #[test]
    fn battery_presents_valid_soc_charging_and_low_level_only() {
        let status = json!({"supplies":[{"name":"BAT0","type":"Battery","status":"Charging"}],
            "platform":{"state":"Low","battery":{"source":"voltage_estimate","percent":72}}});
        let b = battery(&status);
        assert_eq!(b.percent, Some(72));
        assert_eq!(b.charging, ChargingState::Charging);
        assert_eq!(b.level, LowBattery::Low);
        let oam = battery(&json!({"platform":{"battery":{"source":"stock_oam","percent":96}}}));
        assert_eq!(oam.percent, Some(96));
        let unknown = battery(&json!({"platform":{"battery":{"source":"guess","percent":72}}}));
        assert_eq!(unknown.percent, None);
        assert_eq!(unknown.charging, ChargingState::Unknown);
        assert!(b.cable && !unknown.cable);
        // A full battery held on its cable reads "Not charging": shown as on battery, still a cable.
        let held = |status: &str| {
            battery(&json!({"supplies":[{"name":"BAT0","type":"Battery","status":status}]}))
        };
        assert_eq!(held("Not charging").charging, ChargingState::OnBattery);
        assert!(held("Not charging").cable && held("Full").cable);
        assert!(!held("Discharging").cable);
    }

    #[test]
    fn dac_hold_writes_the_hold_and_is_quiet_without_one() {
        let root = std::env::temp_dir().join(format!("reborn-dac-hold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let hold = root.join("dac-hold");
        assert_eq!(dac_hold_at(&hold, true), Ok(false));
        assert!(!hold.exists(), "nothing written");
        fs::write(&hold, "0\n").unwrap();
        assert_eq!(dac_hold_at(&hold, true), Ok(true));
        assert_eq!(fs::read_to_string(&hold).unwrap(), "1\n");
        assert_eq!(dac_hold_at(&hold, false), Ok(true));
        assert_eq!(fs::read_to_string(&hold).unwrap(), "0\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn brightness_is_bounded_and_never_zero() {
        assert_eq!(brightness_value(255, 100), 255);
        assert_eq!(brightness_value(255, 0), 13);
        // The Y2's backlight: 5 % is its second-lowest of 32 levels.
        assert_eq!(brightness_value(32, 5), 2);
        assert_eq!(brightness_value(4, 20), 1);
        assert_eq!(brightness_value(1023, 60), 614);
    }
}

/// A real process-owned PM lock, not a stale PID or marker file.
pub fn sleep_owner_present() -> std::io::Result<bool> {
    sleep_owner_at(Path::new("/run/y2/suspend.lock"))
}
fn sleep_owner_at(path: &Path) -> std::io::Result<bool> {
    let lock = match fs::File::open(path) {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match lock.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Who may hold an audio output that refused to open as busy, if the kernel
/// says: the headphone PCM's owner, and the holders of the activity lease the
/// sink takes before it opens (the sleep helper keeps it exclusive until the
/// radios are back after a wake).
pub fn output_busy_holders() -> Value {
    let pcm = fs::read_to_string("/proc/asound/card0/pcm0p/sub0/status").ok();
    let lease = activity_lease_holders();
    json!({
        "pcm_owner_pid":pcm.as_deref().and_then(pcm_owner_pid),
        "activity_lease":lease
    })
}
/// `owner_pid` of an open substream's status; a closed one has none.
fn pcm_owner_pid(status: &str) -> Option<u32> {
    status.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "owner_pid").then(|| value.trim().parse().ok())?
    })
}
fn activity_lease_holders() -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = fs::metadata("/run/y2/activity.lock") else {
        return Vec::new();
    };
    let locks = fs::read_to_string("/proc/locks").unwrap_or_default();
    flock_holders(&locks, meta.dev(), meta.ino())
        .into_iter()
        .map(|pid| {
            let name = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            format!("{pid}/{}", name.trim())
        })
        .collect()
}
/// The PIDs holding a flock on one file in `/proc/locks` (device numbers in
/// hex, as the kernel prints them).
fn flock_holders(locks: &str, dev: u64, inode: u64) -> Vec<u32> {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
    let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
    locks
        .lines()
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            if fields.get(1) != Some(&"FLOCK") {
                return None;
            }
            let pid = fields.get(4)?.parse().ok()?;
            let mut id = fields.get(5)?.split(':');
            let same = u64::from_str_radix(id.next()?, 16).ok()? == major
                && u64::from_str_radix(id.next()?, 16).ok()? == minor
                && id.next()?.parse::<u64>().ok()? == inode;
            same.then_some(pid)
        })
        .take(8)
        .collect()
}

#[cfg(test)]
mod sleep_owner_tests {
    use super::*;
    #[test]
    fn sleep_owner_is_the_live_lock_not_a_leftover_file() {
        let path = std::env::temp_dir().join(format!("reborn-sleep-owner-{}", std::process::id()));
        let owner = fs::File::create(&path).unwrap();
        assert!(!sleep_owner_at(&path).unwrap());
        owner.lock().unwrap();
        // As a child that another test is just starting holds it.
        let _child = owner.try_clone().unwrap();
        assert!(sleep_owner_at(&path).unwrap());
        owner.unlock().unwrap();
        drop(owner);
        assert!(!sleep_owner_at(&path).unwrap());
        fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod busy_output_tests {
    use super::*;
    #[test]
    fn a_busy_output_names_its_holders_from_the_kernel() {
        let open = "state: RUNNING\nowner_pid   : 812\ntrigger_time: 1.0\n";
        assert_eq!(pcm_owner_pid(open), Some(812));
        assert_eq!(pcm_owner_pid("closed\n"), None);
        assert_eq!(pcm_owner_pid(""), None);
        // st_dev 0:0x17 (tmpfs /run), inode 4242.
        let locks = "1: FLOCK  ADVISORY  WRITE 977 00:17:4242 0 EOF\n\
                     2: FLOCK  ADVISORY  READ  501 00:17:9999 0 EOF\n\
                     3: POSIX  ADVISORY  WRITE 12 00:17:4242 0 EOF\n\
                     4: FLOCK  ADVISORY  READ  640 00:18:4242 0 EOF\n\
                     malformed\n";
        assert_eq!(flock_holders(locks, 0x17, 4242), [977]);
        assert!(flock_holders(locks, 0x17, 1).is_empty());
        assert!(flock_holders("", 0x17, 4242).is_empty());
        // Cheap and safe off the device (no /run/y2, no sound card).
        let holders = output_busy_holders();
        assert!(holders.get("activity_lease").is_some());
    }
}

#[cfg(test)]
mod acknowledgement_tests {
    use super::*;
    use std::{
        io::BufRead,
        os::unix::net::UnixListener,
        sync::atomic::{AtomicBool, Ordering},
        sync::Arc,
        thread,
    };

    /// A power daemon that is busy for `busy` before each client; each of `answers` is one client.
    fn daemon(
        name: &str,
        busy: Duration,
        answers: &'static [&'static str],
    ) -> (PathBuf, Arc<AtomicBool>) {
        let dir = std::env::temp_dir().join(format!("reborn-ack-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("power.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let taken = Arc::new(AtomicBool::new(false));
        let told = taken.clone();
        thread::spawn(move || {
            for answer in answers {
                thread::sleep(busy);
                let (mut client, _) = listener.accept().unwrap();
                let mut line = String::new();
                std::io::BufReader::new(&client)
                    .read_line(&mut line)
                    .unwrap();
                assert!(line.contains("\"ack\"") && line.contains("Ready"), "{line}");
                told.store(answer.contains("true"), Ordering::SeqCst);
                let _ = client.write_all(answer.as_bytes());
            }
        });
        (socket, taken)
    }

    #[test]
    fn a_daemon_busy_for_two_seconds_still_gets_the_answer_before_the_player_ends() {
        let (socket, taken) = daemon(
            "busy",
            Duration::from_secs(2),
            &["{\"ok\":true,\"result\":{}}\n"],
        );
        let answer = acknowledge(&socket, "an-id", true, Duration::from_secs(10), &|| true);
        // The daemon refuses the answer of a process that is gone, so it has to be taken by now.
        assert!(taken.load(Ordering::SeqCst), "{answer:?}");
        assert_eq!(answer, Ok(()));
    }

    #[test]
    fn an_answer_that_broke_off_is_said_again() {
        let (socket, _) = daemon(
            "broken",
            Duration::ZERO,
            &["", "{\"ok\":true,\"result\":{}}\n"],
        );
        assert_eq!(
            acknowledge(&socket, "an-id", true, Duration::from_secs(10), &|| true),
            Ok(())
        );
    }

    #[test]
    fn a_refusal_a_silent_daemon_and_a_shutdown_already_running_end_the_wait() {
        let (socket, _) = daemon(
            "refused",
            Duration::ZERO,
            &["{\"ok\":false,\"error\":\"stale_shutdown_ack\"}\n"],
        );
        let started = Instant::now();
        let refused = acknowledge(&socket, "an-id", true, Duration::from_secs(10), &|| true);
        assert!(refused.unwrap_err().contains("stale_shutdown_ack"));
        assert!(started.elapsed() < Duration::from_secs(2));

        let (socket, _) = daemon("silent", Duration::from_secs(60), &[""]);
        let started = Instant::now();
        assert!(acknowledge(&socket, "an-id", true, Duration::from_secs(1), &|| true).is_err());
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(900) && took < Duration::from_secs(3),
            "{took:?}"
        );

        let started = Instant::now();
        assert!(acknowledge(&socket, "an-id", true, Duration::from_secs(10), &|| false).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
