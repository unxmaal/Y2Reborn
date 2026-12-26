//! Where the battery's time went: the platform's power record of this start and of the one before.
use reborn_core::platform::{LastSleep, PowerHistory, PowerRun};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path};
use y2p_contract::lenient::{self, BootId};

const PLATFORM: &str = "data/system/platform";
/// The platform's copies for the player, which cannot enter the other folder.
const COPIES: &str = "run/y2/history";
/// A shorter run of sleeps gives no drain worth telling (the platform's own check waits as long).
const DRAIN_AFTER_SECONDS: f64 = 3.0 * 3600.0;

#[derive(Deserialize, Default)]
#[serde(default)]
struct Record {
    boot_id: BootId,
    #[serde(deserialize_with = "lenient::or_default")]
    seconds: BTreeMap<String, f64>,
    #[serde(deserialize_with = "lenient::or_default")]
    awake_seconds: BTreeMap<String, f64>,
    #[serde(deserialize_with = "lenient::or_default")]
    sleep_runs: Vec<Sleeps>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Sleeps {
    asleep_seconds: f64,
    awake_seconds: f64,
    ma: f64,
    measured_seconds: f64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Boot {
    #[serde(deserialize_with = "lenient::text")]
    boot_id: Option<String>,
    #[serde(deserialize_with = "lenient::text")]
    previous_boot_id: Option<String>,
}

/// Three small files, read when Battery > Sleep opens. The platform writes them every ten minutes.
pub fn read() -> PowerHistory {
    read_under(Path::new("/"))
}

fn read_under(root: &Path) -> PowerHistory {
    // All from one folder: the ids in boot.json tell whose the other two are.
    let copies = root.join(COPIES);
    if copies.join("boot.json").exists() {
        read_at(&copies)
    } else {
        read_at(&root.join(PLATFORM))
    }
}

fn read_at(dir: &Path) -> PowerHistory {
    fn record<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    let boot: Boot = record(&dir.join("boot.json"));
    // Until this start's first write, energy.json is still the one before and the other file is
    // older: only the ids tell whose a record is.
    let records = ["energy.json", "energy.previous.json"].map(|n| record::<Record>(&dir.join(n)));
    let of = |id: Option<&str>| {
        let id = id?;
        records.iter().find(|r| r.boot_id.is(Some(id))).map(summary)
    };
    PowerHistory {
        current: of(boot.boot_id.as_deref()),
        previous: of(boot.previous_boot_id.as_deref()),
    }
}

fn summary(record: &Record) -> PowerRun {
    let seconds = |name: &str| record.seconds.get(name).map_or(0, |s| *s as u64);
    PowerRun {
        asleep: seconds("asleep"),
        screen_on: seconds("screen_on"),
        dark_playing: seconds("dark_playing"),
        dark_idle: seconds("dark_idle"),
        // Music is no puzzle: it has its own line.
        held_by: record
            .awake_seconds
            .iter()
            .filter(|(reason, s)| reason.as_str() != "playing" && **s >= 1.0)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(reason, _)| reason.clone()),
        last_sleep: record.sleep_runs.last().map(|run| LastSleep {
            asleep: run.asleep_seconds as u64,
            awake: run.awake_seconds as u64,
            tenths_ma: (run.measured_seconds >= DRAIN_AFTER_SECONDS)
                .then(|| (run.ma.max(0.0) * 10.0).round() as u32),
        }),
    }
}

#[cfg(test)]
#[path = "power_history_copy_tests.rs"]
mod copy_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn folder(name: &str, files: &[(&str, Value)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("power-history-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (file, value) in files {
            fs::write(dir.join(file), value.to_string()).unwrap();
        }
        dir
    }

    fn boot() -> Value {
        json!({"schema":1,"boot_id":"now","previous_boot_id":"before"})
    }

    fn slept(boot: &str, seconds: f64) -> Value {
        json!({"schema":1,"boot_id":boot,"seconds":{"asleep":seconds}})
    }

    #[test]
    fn a_record_belongs_to_the_start_its_id_names() {
        // Before this start's first write.
        let dir = folder(
            "early",
            &[
                ("boot.json", boot()),
                ("energy.json", slept("before", 7200.4)),
                ("energy.previous.json", slept("older", 99.0)),
            ],
        );
        let history = read_at(&dir);
        assert_eq!(history.current, None);
        assert_eq!(history.previous.unwrap().asleep, 7200);
        // After it.
        fs::write(dir.join("energy.json"), slept("now", 60.0).to_string()).unwrap();
        fs::write(
            dir.join("energy.previous.json"),
            slept("before", 7200.4).to_string(),
        )
        .unwrap();
        let history = read_at(&dir);
        assert_eq!(history.current.unwrap().asleep, 60);
        assert_eq!(history.previous.unwrap().asleep, 7200);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_broken_and_nameless_records_are_none() {
        let dir = folder("none", &[]);
        assert_eq!(read_at(&dir), PowerHistory::default());
        fs::write(dir.join("energy.json"), "{\"seconds\":{\"asleep\":5}}").unwrap();
        fs::write(dir.join("energy.previous.json"), "{\"boot_id\":\"bef").unwrap();
        assert_eq!(read_at(&dir), PowerHistory::default());
        fs::write(dir.join("boot.json"), boot().to_string()).unwrap();
        assert_eq!(read_at(&dir), PowerHistory::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_is_summed_up() {
        let mut record = json!({"boot_id":"now",
            "seconds":{"asleep":27000.9,"screen_on":600.0,"dark_playing":3600.0,"dark_idle":900.0},
            "awake_seconds":{"playing":3600.0,"headset_pause":700.0,"recent_activity":200.0},
            "sleep_runs":[{"asleep_seconds":10.0},
                {"asleep_seconds":27000.0,"awake_seconds":95.0,
                 "ma":2.14,"measured_seconds":26000.0}]});
        let read = |v: &Value| summary(&serde_json::from_value(v.clone()).unwrap());
        let sleep = |tenths_ma| {
            Some(LastSleep {
                asleep: 27000,
                awake: 95,
                tenths_ma,
            })
        };
        assert_eq!(
            read(&record),
            PowerRun {
                asleep: 27000,
                screen_on: 600,
                dark_playing: 3600,
                dark_idle: 900,
                held_by: Some("headset_pause".into()),
                last_sleep: sleep(Some(21)),
            }
        );
        // Too short to measure; a voltage that recovered is no gain.
        record["sleep_runs"][1]["measured_seconds"] = json!(10_000.0);
        assert_eq!(read(&record).last_sleep, sleep(None));
        record["sleep_runs"][1]["measured_seconds"] = json!(11_000.0);
        record["sleep_runs"][1]["ma"] = json!(-0.4);
        assert_eq!(read(&record).last_sleep, sleep(Some(0)));
        // Another version's shapes.
        record["seconds"] = json!([1, 2]);
        record["sleep_runs"] = json!("none");
        let other = read(&record);
        assert_eq!((other.asleep, other.last_sleep), (0, None));
    }
}
