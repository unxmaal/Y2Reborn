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
const ALLOWED: [(&str, &str, &str); 14] = [
    (
        "app/reborn/src/playback/gauntlet_tests.rs",
        "\"/proc/",
        "test-only count of how often the playback threads wake",
    ),
    (
        "crates/y2p-contract/src/programs.rs",
        "\"/run/y2",
        "the contract names the listening copy's place for both sides; only reborn-platform hands it on",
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
        if name.starts_with("crates/reborn-platform/")
            // Names the platform's places and does no I/O.
            || name.starts_with("crates/y2p-contract/")
            || name.starts_with("app/reborn/tests/")
        {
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
                && !name.starts_with("crates/reborn-control")
                // The skin store's one download path: plain HTTPS through curl, nothing of the Y2.
                && name != "crates/reborn-store/src/fetch.rs";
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

/// Who opens a write to the card: each in a thread of its own, as the platform can take seconds and
/// the others wait for it. Nobody does on the main thread.
const CARD_WRITERS: [(&str, usize); 5] = [
    ("app/reborn/src/files.rs", 1),
    ("app/reborn/src/playlists.rs", 1),
    ("app/reborn/src/runtime/skin_store.rs", 1),
    ("crates/reborn-platform/src/sd_window.rs", 1),
    ("crates/reborn-platform/src/share/mod.rs", 1),
];

/// An end asked for by hand closes the card under every other writer: `SdWrite` counts them, by
/// the function they ask with. So it is always handed on by its name: a call, a closure around it
/// or another name for it would be counted apart.
#[test]
fn only_the_counted_guard_opens_and_ends_the_cards_window() {
    let mut files = vec![];
    for dir in ["app/reborn/src", "crates"] {
        sources(&root().join(dir), &mut files);
    }
    assert!(files.len() > 100);
    let (mut odd, mut writers, mut handed) = (vec![], vec![], 0);
    for path in &files {
        let name = relative(path);
        let text = fs::read_to_string(path).unwrap();
        let code = scan(&production(&text)).2;
        let opens = code.matches("SdWrite::open(").count();
        if opens > 0 {
            writers.push((name.clone(), opens));
        }
        let at_home = name == "crates/reborn-platform/src/client.rs";
        if at_home {
            assert!(
                text.contains("#[inline(never)]\npub fn sd_write_window("),
                "a copy in each crate would have an address of its own"
            );
        } else if name.starts_with("app/") || name.starts_with("crates/reborn-platform/src/share") {
            odd.extend(code.contains("MediaWrite").then(|| name.clone()));
        }
        for line in code
            .lines()
            .filter(|l| !at_home && !l.trim().starts_with("use "))
        {
            for (at, word) in line.match_indices("sd_write_window") {
                handed += 1;
                if !line[at + word.len()..].starts_with([',', ')']) {
                    odd.push(format!("{name}: {line}"));
                }
            }
        }
    }
    writers.sort();
    let known = CARD_WRITERS.map(|(name, opens)| (name.to_owned(), opens));
    assert_eq!(writers, known, "is the new one off the main thread?");
    assert!(handed >= 6 && odd.is_empty(), "{handed} {odd:?}");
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
const HARDWARE_LEFT: [(&str, &str, usize); 12] = [
    ("crates/reborn-audio/native/audio.c", "hp output level", 3),
    ("crates/reborn-audio/native/audio.c", "pcm nonoversample", 1),
    ("crates/reborn-audio/native/audio.c", "y2audio", 7),
    ("crates/reborn-graphics/native/graphics.c", "mediatek", 1),
    ("crates/reborn-platform/src/client.rs", "11230000", 1),
    ("crates/reborn-platform/src/client.rs", "11240000", 1),
    ("crates/reborn-platform/src/input.rs", "apt32", 1),
    ("crates/reborn-platform/src/input.rs", "mt6", 1),
    ("crates/reborn-platform/src/input.rs", "mtk", 1),
    ("crates/reborn-platform/src/input.rs", "y2 navigation", 1),
    ("crates/reborn-platform/src/storage.rs", "11240000", 2),
    ("crates/reborn-platform/src/workload.rs", "y2-workload", 1),
];

/// The string literals of Rust or C code, without comments.
fn literals(code: &str) -> Vec<String> {
    scan(code).0
}

/// The string literals outside comments, the code without its `//` comments, and the code
/// without any comment or literal.
fn scan(code: &str) -> (Vec<String>, String, String) {
    let mut out = vec![];
    let mut kept = String::new();
    let mut bare = String::new();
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
        let mut chars = here.chars().skip(1);
        let (letter, quote) = (chars.next(), chars.next());
        let mut hidden = true;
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
        } else if let Some(text) = here.strip_prefix('"') {
            let mut escaped = false;
            let stop = text
                .find(|c| {
                    let closes = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    closes
                })
                .unwrap_or(text.len());
            out.push(text[..stop].to_owned());
            (stop + 2).min(here.len())
        } else if here.starts_with('\'') && quote == Some('\'') {
            2 + letter.map_or(0, char::len_utf8)
        } else {
            hidden = false;
            1
        };
        bare.push_str(before);
        bare.push_str(if hidden { " " } else { &here[..skip] });
        kept.push_str(before);
        if !here.starts_with("//") {
            kept.push_str(&here[..skip]);
        }
        rest = &here[skip..];
    }
    kept.push_str(rest);
    bare.push_str(rest);
    (out, kept, bare)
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

/// The code without its inline test modules (each ends at the first `}` that starts a line).
fn production(code: &str) -> String {
    let mut kept = String::new();
    let mut rest = code;
    while let Some(at) = rest.find("\n#[cfg(test)]\nmod ") {
        let (before, module) = rest.split_at(at);
        kept.push_str(before);
        let head = module.lines().nth(2).unwrap_or("");
        let end = if head.ends_with('{') { "\n}" } else { ";" };
        rest = module.find(end).map_or("", |n| &module[n + end.len()..]);
    }
    kept + rest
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
        for hardware in literals(&production(&text))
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
    let code = "a\n#[cfg(test)]\nmod x;\nb\n#[cfg(test)]\nmod t {\n    c\n}\nd";
    assert_eq!(production(code), "a\nb\nd");
}

/// The sound side, under `app/reborn/src`; `/**` takes every file in the folder.
const SOUND_SIDE: [&str; 13] = [
    "playback.rs",
    "playback/**",
    "meter.rs",
    "volume.rs",
    "outputs.rs",
    "books.rs",
    "sleep_timer.rs",
    "runtime/transport.rs",
    "runtime/audio.rs",
    "runtime/guest.rs",
    "runtime/progress.rs",
    "runtime/effects/sound.rs",
    "runtime/effects/queue.rs",
];
/// What ties code to the screen.
const SCREEN_NAMES: [&str; 10] = [
    ".ui.",
    ".graphics",
    ".thumbs",
    ".art_owner",
    ".art_held",
    ".art=",
    ".radio_art",
    ".resume_art",
    "reborn_ui",
    "reborn_graphics",
];
/// Screen names still on the sound side: (file, name, how often). Only ever lower or remove a line.
const SCREEN_LEFT: [(&str, &str, usize); 0] = [];

/// How often each screen name occurs in production code, however the formatter split it.
fn screen_names(code: &str) -> Vec<(&'static str, usize)> {
    let code: String = scan(&production(code)).1.split_whitespace().collect();
    SCREEN_NAMES
        .into_iter()
        .map(|name| (name, code.matches(name).count()))
        .filter(|(_, count)| *count > 0)
        .collect()
}

#[test]
fn the_sound_side_does_not_gain_screen_code() {
    let src = root().join("app/reborn/src");
    let mut files = vec![];
    for entry in SOUND_SIDE {
        if let Some(folder) = entry.strip_suffix("/**") {
            assert!(src.join(folder).is_dir(), "{entry}: no such folder");
            sources(&src.join(folder), &mut files);
        } else {
            files.push(src.join(entry));
        }
    }
    let mut left = std::collections::BTreeMap::<(String, String), usize>::new();
    for file in files {
        let name = relative(&file);
        if name.ends_with("tests.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (screen, count) in screen_names(&text) {
            left.insert((name.clone(), screen.to_owned()), count);
        }
    }
    let allowed: std::collections::BTreeMap<_, _> = SCREEN_LEFT
        .iter()
        .map(|(file, name, count)| ((file.to_string(), name.to_string()), *count))
        .collect();
    assert_eq!(allowed.len(), SCREEN_LEFT.len(), "a line is there twice");
    let mut wrong = vec![];
    for (key, count) in &left {
        let limit = allowed.get(key).copied().unwrap_or(0);
        if *count > limit {
            wrong.push(format!(
                "{key:?}: {count}, allowed {limit}: keep the screen out of the sound side"
            ));
        }
    }
    for (key, limit) in &allowed {
        let count = left.get(key).copied().unwrap_or(0);
        if count < *limit {
            wrong.push(format!(
                "{key:?}: only {count} left, allowed {limit}: lower SCREEN_LEFT"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_screen_count_reads_code_and_not_comments() {
    let code = r#"
        // self.ui.flash("a comment") and reborn_ui
        fn f(&mut self) {
            self.ui
                .flash("x"); // self.graphics
            g("http://x", self.thumbs);
        }
    "#;
    assert_eq!(screen_names(code), [(".ui.", 1), (".thumbs", 1)]);
}

#[test]
fn the_sound_code_names_no_drawing_crate() {
    let src = root().join("app/reborn/src");
    let mut files = vec![
        src.join("playback.rs"),
        src.join("meter.rs"),
        src.join("volume.rs"),
    ];
    sources(&src.join("playback"), &mut files);
    let mut wrong = vec![];
    for file in files {
        let name = relative(&file);
        if name.ends_with("tests.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (screen, _) in screen_names(&text) {
            if screen.starts_with("reborn_") {
                wrong.push(format!("{name} names {screen}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn no_sound_code_flashes() {
    let src = root().join("app/reborn/src");
    let mut wrong = vec![];
    for file in [
        "runtime/transport.rs",
        "runtime/audio.rs",
        "runtime/guest.rs",
        "books.rs",
        "sleep_timer.rs",
        "runtime/sleep.rs",
        "runtime/effects/sound.rs",
        "runtime/effects/queue.rs",
    ] {
        let text = fs::read_to_string(src.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let code: String = scan(&production(&text)).1.split_whitespace().collect();
        for call in [".flash(", ".show_volume("] {
            if code.contains(call) {
                wrong.push(format!("{file} holds {call}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The sound side's own steps that `Runtime` forwards to.
const FORWARDED: [&str; 11] = [
    "sink_volume",
    "wired_sink",
    "speaker_route",
    "hold_limit",
    "release_hold_with",
    "end_lost_wait",
    "drop_waiting_play",
    "sleep_fade_near",
    "book_rewind",
    "music_active",
    "progress_tick",
];
/// Those only the sound side calls.
const NOT_FORWARDED: [&str; 5] = [
    "keep_held_volume",
    "absolute_volume_peer",
    "click_spec",
    "end_sleep_fade",
    "marks",
];

/// The production code of every file under `app/reborn/src`, without comments and literals.
fn app_code() -> Vec<(String, String)> {
    let mut files = vec![];
    sources(&root().join("app/reborn/src"), &mut files);
    files
        .into_iter()
        .map(|file| (relative(&file), file))
        .filter(|(name, _)| !name.ends_with("tests.rs") && !name.contains("/tests/"))
        .map(|(name, file)| {
            let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, scan(&production(&text)).2)
        })
        .collect()
}

/// Where the bracket that `code` starts with closes.
fn closing(code: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    code.char_indices().find_map(|(at, c)| {
        depth += i32::from(c == open) - i32::from(c == close);
        (depth == 0).then_some(at)
    })
}

/// The type an `impl` header (what follows `impl`) is for, without path and generics.
fn self_type(header: &str) -> String {
    let mut depth = 0;
    let mut plain = String::new();
    for c in header.replace("->", "").chars() {
        depth += i32::from(c == '<') - i32::from(c == '>');
        if depth == 0 && c != '>' {
            plain.push(c);
        }
    }
    let words = plain.split_whitespace().take_while(|word| *word != "where");
    let last = words.last().unwrap_or("");
    last.rsplit("::").next().unwrap_or("").to_owned()
}

/// The `impl` blocks for `name` in bare code, each from `impl` to its closing brace.
fn impls<'a>(code: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = vec![];
    for (at, word) in code.match_indices("impl") {
        let before = code[..at].trim_end();
        let item = before.is_empty()
            || before.ends_with(['{', '}', ';', ']'])
            || before.ends_with("unsafe");
        let after = &code[at + word.len()..];
        if !item || !after.starts_with(|c: char| c == '<' || c.is_whitespace()) {
            continue;
        }
        let Some(open) = after.find('{') else {
            continue;
        };
        if self_type(&after[..open]) == name {
            let end = closing(&after[open..], '{', '}').expect("an impl block that ends");
            out.push(&code[at..=at + word.len() + open + end]);
        }
    }
    out
}

/// Name and body of each function of an `impl` block.
fn functions(block: &str) -> Vec<(String, &str)> {
    let mut out = vec![];
    let mut rest = block.split_once('{').map_or("", |(_, inside)| inside);
    while let Some(open) = rest.find('{') {
        let end = open + closing(&rest[open..], '{', '}').expect("a body that ends");
        if let Some((_, signature)) = rest[..open].rsplit_once("fn ") {
            let name = signature
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            out.push((name, &rest[open + 1..end]));
        }
        rest = &rest[end + 1..];
    }
    out
}

/// The body is one call of `self.listening.NAME(..)` and nothing else.
fn forwards(body: &str, name: &str) -> bool {
    let body: String = body.split_whitespace().collect();
    let body = body.strip_suffix(';').unwrap_or(&body);
    let call = format!("self.listening.{name}");
    body.strip_prefix(&call).is_some_and(|arguments| {
        arguments.starts_with('(')
            && !arguments.contains([';', '{'])
            && closing(arguments, '(', ')') == Some(arguments.len() - 1)
    })
}

#[test]
fn sound_steps_belong_to_listening() {
    let code = app_code();
    let bodies = |of: &str| -> Vec<(String, &str)> {
        let blocks = code.iter().flat_map(|(_, code)| impls(code, of));
        blocks.flat_map(functions).collect()
    };
    let (listening, runtime) = (bodies("Listening"), bodies("Runtime"));
    let mut wrong = vec![];
    for name in FORWARDED.iter().chain(&NOT_FORWARDED) {
        if !listening.iter().any(|(found, _)| found == name) {
            wrong.push(format!("{name}: not in an impl Listening"));
        }
    }
    for name in FORWARDED {
        let found: Vec<_> = runtime.iter().filter(|(found, _)| found == name).collect();
        if !matches!(found[..], [(_, body)] if forwards(body, name)) {
            wrong.push(format!(
                "{name}: Runtime needs one method that is only self.listening.{name}(..)"
            ));
        }
    }
    for name in NOT_FORWARDED {
        if runtime.iter().any(|(found, _)| found == name) {
            wrong.push(format!("{name}: must not be a method of Runtime"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn listening_knows_no_screen() {
    let mut wrong = vec![];
    for (file, code) in app_code() {
        let checked = if file == "app/reborn/src/runtime/listening.rs" {
            vec![code.as_str()]
        } else {
            impls(&code, "Listening")
        };
        for text in checked {
            let mut words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
            if words.any(|word| word == "Runtime") {
                wrong.push(format!("{file}: Listening names Runtime"));
            }
            for (screen, _) in screen_names(text) {
                wrong.push(format!("{file}: Listening names {screen}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
