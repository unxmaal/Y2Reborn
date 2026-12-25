use super::*;
use crate::{text::Face, theme::WIDTH};
use reborn_core::{
    platform::{LastSleep, PowerHistory},
    Action, AppModel, Effect, Screen,
};

fn full() -> Ui {
    let night = PowerRun {
        asleep: 27_000,
        screen_on: 0,
        dark_playing: 59,
        dark_idle: 900,
        held_by: Some("headset_pause".into()),
        last_sleep: Some(LastSleep {
            asleep: 26_940,
            awake: 95,
            tenths_ma: Some(21),
        }),
    };
    Ui {
        kept_awake_by: Some("playing"),
        power_history: Some(PowerHistory {
            current: Some(PowerRun {
                last_sleep: None,
                dark_idle: 59,
                ..night.clone()
            }),
            previous: Some(night),
        }),
        ..Default::default()
    }
}

fn texts(ui: &Ui) -> Vec<(String, String)> {
    let rows = page(ui).rows.into_iter();
    rows.map(|r| (r.label, r.secondary)).collect()
}

#[test]
fn it_tells_the_reason_the_last_sleep_and_both_starts() {
    let rows = texts(&full());
    let rows: Vec<(&str, &str)> = rows.iter().map(|(l, v)| (&**l, &**v)).collect();
    assert_eq!(
        rows,
        [
            ("Keeps It Awake", "Music"),
            // This start has not slept yet: the night before it.
            ("Last Sleep", "7 h 29 min"),
            ("Awake in Between", "1 min"),
            ("Drain Asleep", "2.1 mA"),
            ("Asleep", "7 h 30 min"),
            ("Screen On", "None"),
            ("Music, Screen Off", "Under 1 min"),
            // Under a minute names no culprit.
            ("Awake for Nothing", "Under 1 min"),
            ("Before: Asleep", "7 h 30 min"),
            ("Before: Screen On", "None"),
            ("Before: Music", "Under 1 min"),
            ("Before: For Nothing", "15 min"),
            ("Before: Because Of", "Paused headphones"),
        ]
    );
}

#[test]
fn without_a_record_it_says_when_there_will_be_one() {
    let rows = texts(&Ui::default());
    let values: Vec<&str> = rows.iter().map(|(_, v)| &**v).collect();
    assert_eq!(values, ["Nothing", "After 10 minutes"]);
}

#[test]
fn battery_opens_it_and_back_returns() {
    let (mut ui, mut m) = (full(), AppModel::default());
    m.screen = Screen::Battery;
    let rows = ui.rows(&m, &[]);
    m.navigation.focus = rows.iter().position(|r| r.key == "sleep_record").unwrap();
    assert_eq!(ui.action(&mut m, &[], Action::Select), Effect::None);
    assert_eq!((m.screen, &*m.navigation.filter), (Screen::Battery, SLEEP));
    assert_eq!(crate::screens::screen_title(&m), "Battery › Sleep");
    ui.action(&mut m, &[], Action::Back);
    assert_eq!((m.screen, &*m.navigation.filter), (Screen::Battery, ""));
}

#[test]
fn every_row_has_its_line_and_room() {
    let ui = full();
    let mut m = AppModel {
        screen: Screen::Battery,
        ..Default::default()
    };
    m.navigation.filter = SLEEP.into();
    let mut rows = ui.rows(&m, &[]);
    rows.extend(page(&Ui::default()).rows);
    for row in &rows {
        assert!(
            crate::settings_help::hint(&row.key).is_some(),
            "{}",
            row.label
        );
        let wide = crate::text::width(Face::R15, &row.label)
            + crate::text::width(Face::R13, &row.secondary);
        assert!(wide < WIDTH - 80., "{} {}", row.label, row.secondary);
    }
}
