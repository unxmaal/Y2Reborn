//! The order of the phases in one pass of the main loop.
use std::{fs, path::Path};

/// Changing this list needs the integrator.
const PHASES: [&str; 18] = [
    "look",
    "workers",
    "usb_and_time_zone",
    "platform",
    "remote_and_shutdown",
    "ui_and_jack",
    "input",
    "playback_events",
    "scan_results",
    "query_results",
    "wifi_and_replies",
    "bluetooth",
    "transport_epoch",
    "control_requests",
    "observations",
    "periodic",
    "render",
    "wait",
];

/// `main_loop.rs` as compiled: without comments and without its tests.
fn main_loop() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main_loop.rs");
    let text = fs::read_to_string(path).unwrap();
    let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
    code.lines()
        .map(|line| line.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The content of a method of `MainLoop`, which ends where the formatter closes it; none if it
/// is not in this file, as `render`.
fn body<'a>(code: &'a str, name: &str) -> Option<&'a str> {
    let start = code.find(&format!("\n    fn {name}(&mut self, "))?;
    let end = code[start..].find("\n    }\n")?;
    Some(&code[start..start + end])
}

/// The phases `pass` calls: its own methods. What it asks of `rt` in between is not one.
fn called(code: &str) -> Vec<&str> {
    let calls = body(code, "pass").unwrap().split("self.").skip(1);
    calls
        .filter_map(|rest| rest.split_once('(').map(|(name, _)| name))
        .collect()
}

#[test]
fn a_pass_keeps_its_order() {
    assert_eq!(called(&main_loop()), PHASES);
}

#[test]
fn lost_headphones_are_looked_at_before_bluetooth() {
    let code = main_loop();
    let phases = called(&code);
    let at = |phase: &str| phases.iter().position(|p| *p == phase);
    let looks: Vec<_> = phases
        .iter()
        .filter(|phase| body(&code, phase).is_some_and(|b| b.contains("rt.lost_peer_tick()")))
        .collect();
    assert_eq!(looks.len(), 1, "{looks:?}");
    assert!(at(looks[0]) < at("bluetooth"), "{looks:?}");
}
