//! Architecture guard: Y2-specific platform access lives behind
//! `reborn-platform`. New direct sysfs/procfs/device paths, Y2Linux runtime
//! files or subprocesses anywhere else fail this test until they are either
//! moved behind the platform client or explicitly justified below.
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Literal prefixes that address the platform rather than the application.
const PLATFORM_LITERALS: [&str; 9] = [
    "\"/sys/",
    "\"/proc/",
    "\"/dev/",
    "\"/run/y2",
    "\"/etc/y2linux",
    "\"/usr/sbin/y2",
    "\"/usr/bin/y2",
    "\"/data/system",
    "\"/run/wpa_supplicant",
];

/// Justified exceptions outside the platform crate: (file, literal, reason).
const ALLOWED: [(&str, &str, &str); 13] = [
    (
        "app/reborn/src/playback/gauntlet_tests.rs",
        "\"/proc/",
        "test-only count of how often the playback threads wake",
    ),
    (
        "app/reborn/src/artwork.rs",
        "\"/proc/",
        "test-only descriptor inventory verifies cached art cannot block SD eject",
    ),
    (
        "crates/reborn-observability/src/lib.rs",
        "\"/proc/",
        "standard Linux process/memory/kernel identity in diagnostic snapshots",
    ),
    (
        "crates/reborn-observability/src/lib.rs",
        "\"/sys/",
        "standard cpufreq/DRM inventory in diagnostic snapshots",
    ),
    (
        "crates/reborn-observability/src/lib.rs",
        "\"/dev/",
        "test-only invalid log directories",
    ),
    (
        "crates/reborn-library/src/lib.rs",
        "\"/proc/",
        "standard mountinfo identity and pinned directory handles for scanning",
    ),
    (
        "crates/reborn-media/src/confine.rs",
        "\"/proc/",
        "a tag helper's own descriptors, closed before it reads a file",
    ),
    (
        "crates/reborn-library/src/tag_helper.rs",
        "\"/proc/",
        "this program's own file, to start it as a helper, and its pinned directory handle",
    ),
    (
        "crates/reborn-library/src/lib.rs",
        "\"/dev/",
        "test fixtures for SD mount identity",
    ),
    (
        "crates/reborn-media/src/native.rs",
        "\"/dev/",
        "test-only invalid decoder input",
    ),
    (
        "app/reborn/src/runtime/idle.rs",
        "\"/proc/",
        "own process status in the control-socket snapshot",
    ),
    (
        "crates/reborn-library/src/benchmark.rs",
        "\"/proc/",
        "own process memory in explicit library benchmark results",
    ),
    (
        "app/reborn/src/bin/reborn-bench.rs",
        "\"/proc/",
        "host benchmark tool, never installed as UI",
    ),
];

/// Crates whose code must stay free of I/O: product state and presentation.
const PURE_CRATES: [&str; 2] = ["crates/reborn-ui/src", "crates/reborn-core/src"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    sources_of(dir, &["rs"], out);
}

fn sources_of(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources_of(&path, extensions, out);
        } else if path
            .extension()
            .is_some_and(|e| extensions.iter().any(|x| e == *x))
        {
            out.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(root())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn y2_specific_access_stays_behind_the_platform_client() {
    let mut files = vec![];
    sources(&root().join("crates"), &mut files);
    sources(&root().join("app"), &mut files);
    let mut violations = vec![];
    for file in files {
        let name = relative(&file);
        if name.starts_with("crates/reborn-platform/") || name.starts_with("app/reborn/tests/") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for (number, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for literal in PLATFORM_LITERALS {
                if code.contains(literal)
                    && !ALLOWED.iter().any(|(f, l, _)| *f == name && *l == literal)
                {
                    violations.push(format!("{name}:{}: {}", number + 1, line.trim()));
                }
            }
            let ui_or_app = !name.starts_with("crates/reborn-audio")
                && !name.starts_with("crates/reborn-media")
                && !name.starts_with("crates/reborn-library")
                && !name.starts_with("crates/reborn-graphics")
                && !name.starts_with("crates/reborn-observability")
                && !name.starts_with("crates/reborn-control");
            if ui_or_app && code.contains("Command::new") {
                violations.push(format!(
                    "{name}:{}: subprocess outside platform: {}",
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "move these behind reborn-platform or justify them in ALLOWED:\n{}",
        violations.join("\n")
    );
}

#[test]
fn ui_and_core_perform_no_platform_io() {
    for dir in PURE_CRATES {
        let mut files = vec![];
        sources(&root().join(dir), &mut files);
        for file in files {
            let name = relative(&file);
            if name.ends_with("/tests.rs") {
                // Host test modules (`#[cfg(test)] mod tests;`): may use temporary files and
                // read JSON fixtures such as the skin guide's examples.
                continue;
            }
            let full = fs::read_to_string(&file).unwrap();
            // Production code only; host test modules may use temporary files.
            let text = full.split("#[cfg(test)]").next().unwrap_or("");
            // reborn-core owns the session file (application state); the UI owns nothing.
            let banned: &[&str] = if name.starts_with("crates/reborn-core") {
                &[
                    "std::process",
                    "Command::new",
                    "UnixStream",
                    "serde_json::Value",
                ]
            } else {
                &[
                    "std::fs",
                    "std::process",
                    "Command::new",
                    "UnixStream",
                    "serde_json::Value",
                    "json!(",
                ]
            };
            for term in banned {
                assert!(
                    !text.contains(term),
                    "{name} uses {term}; presentation and product state receive typed models only"
                );
            }
        }
    }
}

/// Every subsystem the code logs under must be in the observer's allowlist:
/// `Observer::emit` silently drops unknown ones (radio, clock, platform,
/// Last.fm and scrobble events were lost that way until Beta 7.7.1).
#[test]
fn every_logged_subsystem_is_allowed() {
    let mut files = vec![];
    sources(&root().join("crates"), &mut files);
    sources(&root().join("app"), &mut files);
    let mut missing = vec![];
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        let mut rest = text.as_str();
        while let Some(at) = rest.find(".emit(") {
            rest = &rest[at + 6..];
            let call = rest.trim_start();
            let Some(after_level) = call.strip_prefix("Level::") else {
                continue;
            };
            let Some(comma) = after_level.find(',') else {
                continue;
            };
            let arg = after_level[comma + 1..].trim_start();
            let Some(name) = arg.strip_prefix('"').and_then(|a| a.split('"').next()) else {
                continue;
            };
            if !reborn_observability::SUBSYSTEMS.contains(&name) {
                missing.push(format!("{}: {name}", relative(&file)));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "add to SUBSYSTEMS or the events are dropped:\n{}",
        missing.join("\n")
    );
}

/// Starts of names only this hardware (or Y2Linux's drivers for it) has, lower case.
const HARDWARE_NAMES: [&str; 15] = [
    "mt6",
    "mtk",
    "mediatek",
    "cs43",
    "apt32",
    "-0030",
    "y2audio",
    "y2_hp",
    "y2 fm",
    "y2 headphone",
    "y2 navigation",
    "y2-workload",
    "hp output level",
    "pcm nonoversample",
    "regulator-haptic",
];
/// The one Rust file that may name the hardware freely.
const DEVICE: &str = "crates/reborn-platform/src/device.rs";
/// Names still outside `DEVICE`: (file, name, how often). Only ever lower or remove a line.
const HARDWARE_LEFT: [(&str, &str, usize); 22] = [
    ("crates/reborn-audio/native/audio.c", "hp output level", 3),
    ("crates/reborn-audio/native/audio.c", "pcm nonoversample", 1),
    ("crates/reborn-audio/native/audio.c", "y2audio", 7),
    ("crates/reborn-graphics/native/graphics.c", "mediatek", 1),
    ("crates/reborn-platform/src/client.rs", "11230000", 1),
    ("crates/reborn-platform/src/client.rs", "11240000", 1),
    ("crates/reborn-platform/src/fm.rs", "18070000", 1),
    ("crates/reborn-platform/src/fm.rs", "mediatek", 1),
    ("crates/reborn-platform/src/fm.rs", "mt6", 3),
    ("crates/reborn-platform/src/fm.rs", "y2 fm", 1),
    (
        "crates/reborn-platform/src/haptics.rs",
        "regulator-haptic",
        1,
    ),
    ("crates/reborn-platform/src/input.rs", "apt32", 1),
    ("crates/reborn-platform/src/input.rs", "mt6", 1),
    ("crates/reborn-platform/src/input.rs", "mtk", 1),
    ("crates/reborn-platform/src/input.rs", "y2 navigation", 1),
    ("crates/reborn-platform/src/jack.rs", "-0030", 1),
    ("crates/reborn-platform/src/jack.rs", "y2_hp", 1),
    ("crates/reborn-platform/src/jack.rs", "y2audio", 1),
    ("crates/reborn-platform/src/power.rs", "-0030", 1),
    ("crates/reborn-platform/src/power.rs", "y2_hp", 1),
    ("crates/reborn-platform/src/storage.rs", "11240000", 2),
    ("crates/reborn-platform/src/workload.rs", "y2-workload", 1),
];

/// The string literals of Rust or C code, without comments.
fn literals(code: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = code;
    while let Some(at) = rest.find(['"', '/', '\'', 'r']) {
        let (before, here) = rest.split_at(at);
        let end = |mark: &str, from: usize| {
            here[from..]
                .find(mark)
                .map_or(here.len(), |n| from + n + mark.len())
        };
        let hashes = here[1..].bytes().take_while(|b| *b == b'#').count();
        let word = before.ends_with(|c: char| c.is_alphanumeric() && c != 'b' || c == '_');
        let skip = if here.starts_with("//") {
            end("\n", 2)
        } else if here.starts_with("/*") {
            end("*/", 2)
        } else if here.starts_with("'\"'") {
            3
        } else if here.starts_with("'\\") {
            end("'", 3)
        } else if here.starts_with('r') && !word && here[1 + hashes..].starts_with('"') {
            let close = format!("\"{}", "#".repeat(hashes));
            let stop = end(&close, 2 + hashes);
            out.push(here[2 + hashes..stop].to_owned());
            stop
        } else if here.starts_with('"') {
            let mut escaped = false;
            let stop = here[1..]
                .find(|c| {
                    let closes = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    closes
                })
                .map_or(here.len(), |n| n + 2);
            out.push(here[1..stop].to_owned());
            stop
        } else {
            1
        };
        rest = &here[skip..];
    }
    out
}

/// The hardware names in one string: the listed ones where a word starts, and SoC register
/// addresses as sysfs shows them (`11240000.mmc`).
fn hardware_names(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let starts = |at: usize| !text[..at].ends_with(|c: char| c.is_alphanumeric());
    let mut found = vec![];
    for name in HARDWARE_NAMES {
        let hits = text
            .match_indices(name)
            .filter(|(at, _)| name.starts_with('-') || starts(*at));
        found.extend(hits.map(|_| name.to_owned()));
    }
    for (dot, _) in text.match_indices('.') {
        let Some(at) = dot.checked_sub(8).filter(|at| text.is_char_boundary(*at)) else {
            continue;
        };
        let address = &text[at..dot];
        if starts(at)
            && address.bytes().all(|b| b.is_ascii_hexdigit())
            && text[dot + 1..].starts_with(|c: char| c.is_ascii_alphabetic())
        {
            found.push(address.to_owned());
        }
    }
    found
}

/// Code before the file's inline test module.
fn production(code: &str) -> &str {
    let mut from = 0;
    while let Some(at) = code[from..].find("\n#[cfg(test)]\nmod ") {
        let module = &code[from + at + 14..];
        if module.lines().next().is_some_and(|l| l.ends_with('{')) {
            return &code[..from + at];
        }
        from += at + 14;
    }
    code
}

#[test]
fn hardware_is_named_in_the_device_description_only() {
    let mut files = vec![];
    for dir in ["crates", "app"] {
        sources_of(&root().join(dir), &["rs", "c", "h"], &mut files);
    }
    let mut left = std::collections::BTreeMap::<(String, String), usize>::new();
    for file in files {
        let name = relative(&file);
        if name == DEVICE
            || name.contains("/tests/")
            || name.contains("/main_tests/")
            || name.ends_with("tests.rs")
        {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for hardware in literals(production(&text))
            .iter()
            .flat_map(|l| hardware_names(l))
        {
            *left.entry((name.clone(), hardware)).or_default() += 1;
        }
    }
    let allowed: std::collections::BTreeMap<_, _> = HARDWARE_LEFT
        .iter()
        .map(|(file, name, count)| ((file.to_string(), name.to_string()), *count))
        .collect();
    assert_eq!(allowed.len(), HARDWARE_LEFT.len(), "a line is there twice");
    let mut wrong = vec![];
    for (key, count) in &left {
        let limit = allowed.get(key).copied().unwrap_or(0);
        if *count > limit {
            wrong.push(format!(
                "{key:?}: {count}, allowed {limit}: name it in {DEVICE}"
            ));
        }
    }
    for (key, limit) in &allowed {
        let count = left.get(key).copied().unwrap_or(0);
        if count < *limit {
            wrong.push(format!("{key:?}: only {count} left: lower HARDWARE_LEFT"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_hardware_check_reads_strings_and_not_comments() {
    let code = r##"
        // "mtk one"
        /* "mtk two" */
        let q = ('"', '\'', "http://x", "mt6582-\"keypad", r#"a "y2_hp" b"#);
        fn f<'a>(x: &'a str) { g("/11240000.mmc/", "1-0030", "comtk 20261224.5") }
    "##;
    let found: Vec<_> = literals(code)
        .iter()
        .flat_map(|l| hardware_names(l))
        .collect();
    assert_eq!(found, ["mt6", "y2_hp", "11240000", "-0030"]);
}
