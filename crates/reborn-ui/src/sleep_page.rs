//! Battery > Sleep: what keeps the player awake, how it slept last and where the time went.
use crate::{pages::Page, Item, Ui};
use reborn_core::platform::PowerRun;

/// The Battery screen's filter for this page.
pub const SLEEP: &str = "sleep";

/// Why the player is awake, in words, for a reason as the power record names it.
fn reason(key: &str) -> &'static str {
    match key {
        "playing" => "Music",
        "busy" => "A task",
        "headset_pause" => "Paused headphones",
        "charger_hold" => "A cable",
        "timer" => "The timer",
        "recent_activity" => "Recent use",
        "retry_wait" => "A refused sleep",
        "requested" => "Going to sleep",
        "screen_on" => "The screen",
        _ => "Unknown",
    }
}

fn span(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) if seconds == 0 => "None".into(),
        (0, 0) => "Under 1 min".into(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn told(label: &str, value: impl Into<String>) -> Item {
    let value = value.into();
    Item::new(label, format!("value:{label}\u{1f}{value}")).with_secondary(value)
}

fn run(rows: &mut Vec<Item>, run: &PowerRun, labels: [&str; 5]) {
    let held = run.held_by.as_deref().filter(|_| run.dark_idle >= 60);
    let [asleep, screen, music, idle, by] = labels;
    rows.extend([
        told(asleep, span(run.asleep)),
        told(screen, span(run.screen_on)),
        told(music, span(run.dark_playing)),
        told(idle, span(run.dark_idle)),
    ]);
    rows.extend(held.map(|key| told(by, reason(key))));
}

pub(crate) fn page(ui: &Ui) -> Page {
    let mut rows = vec![told(
        "Keeps It Awake",
        ui.kept_awake_by.map_or("Nothing", reason),
    )];
    let history = ui.power_history.clone().unwrap_or_default();
    let last = [&history.current, &history.previous]
        .into_iter()
        .flatten()
        .find_map(|run| run.last_sleep.as_ref());
    if let Some(sleep) = last {
        rows.push(told("Last Sleep", span(sleep.asleep)));
        rows.push(told("Awake in Between", span(sleep.awake)));
        rows.push(told(
            "Drain Asleep",
            sleep.tenths_ma.map_or("After 3 hours".into(), |t| {
                format!("{}.{} mA", t / 10, t % 10)
            }),
        ));
    }
    if let Some(current) = &history.current {
        run(
            &mut rows,
            current,
            [
                "Asleep",
                "Screen On",
                "Music, Screen Off",
                "Awake for Nothing",
                "Mostly Because Of",
            ],
        );
    } else {
        rows.push(told("Since the Start", "After 10 minutes"));
    }
    if let Some(previous) = &history.previous {
        run(
            &mut rows,
            previous,
            [
                "Before: Asleep",
                "Before: Screen On",
                "Before: Music",
                "Before: For Nothing",
                "Before: Because Of",
            ],
        );
    }
    Page::rows(rows)
}

#[cfg(test)]
#[path = "sleep_page_tests.rs"]
mod tests;
