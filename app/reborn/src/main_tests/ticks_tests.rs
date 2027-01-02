use std::{fs, path::Path};

/// A source file as compiled: without comments and without its test module.
fn production(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
    let text = fs::read_to_string(path).unwrap_or_default();
    let code = text.split("#[cfg(test)]\nmod ").next().unwrap_or("");
    code.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The braces' content of the function, empty if it is not there.
fn body<'a>(code: &'a str, name: &str) -> &'a str {
    let Some(at) = code.find(&format!("fn {name}(")) else {
        return "";
    };
    let Some(open) = code[at..].find('{').map(|n| at + n + 1) else {
        return "";
    };
    let mut depth = 1;
    for (n, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &code[open..open + n];
        }
    }
    ""
}

#[test]
fn the_ticks_run_in_the_old_order() {
    let code = production("runtime/ticks.rs");
    let body = body(&code, "background_ticks");
    assert!(!body.is_empty(), "runtime/ticks.rs has no background_ticks");
    let calls: Vec<&str> = body
        .split("self.")
        .skip(1)
        .filter_map(|rest| rest.split_once('(').map(|(name, _)| name))
        .collect();
    assert_eq!(
        calls,
        [
            "receive_chapters",
            "deletions_tick",
            "sleep_timer_tick",
            "clocks_tick",
            "podcasts_tick",
            "sound_tick",
            "buttons_trial_tick",
            "power_tick",
            "photos_tick",
            "video_tick",
            "tell_restored",
        ]
    );
}

#[test]
fn the_film_code_does_not_run_the_sound() {
    let code = production("video.rs");
    assert!(!code.is_empty(), "video.rs is not there");
    for name in ["sound_tick", "sleep_timer_tick"] {
        assert!(!code.contains(name), "video.rs names {name}");
    }
}
