use super::*;
use crate::tests::{app, radios};
use crate::Action;

/// Tuesday 29 December 2026, 9:47:30 PM in New York.
const EVENING: i64 = 1_798_598_850;

fn at(filter: &str) -> (Ui, AppModel) {
    let (mut ui, mut m) = (radios(), app(Screen::DateTime));
    ui.clock_fixed = Some(EVENING);
    m.settings.time_zone = "America/New_York".into();
    m.alarms.clock_set = true;
    m.navigation.filter = filter.into();
    (ui, m)
}
fn with(alarms: &[Alarm]) -> (Ui, AppModel) {
    let (ui, mut m) = at(LIST);
    for alarm in alarms {
        m.alarms.put(None, alarm.clone(), EVENING).unwrap();
    }
    (ui, m)
}
fn labels(rows: &[Item]) -> Vec<&str> {
    rows.iter().map(|r| r.label.as_str()).collect()
}
fn press(ui: &mut Ui, m: &mut AppModel, label: &str) -> Effect {
    let rows = page(ui, m, &m.navigation.filter).rows;
    m.navigation.focus = rows.iter().position(|r| r.label == label).expect(label);
    ui.model_action(m, Action::Select)
}
fn pick(ui: &mut Ui, m: &mut AppModel, label: &str) -> Effect {
    let rows = ui.modal_rows_public(m, &[]);
    m.navigation.modal_focus = rows.iter().position(|r| r.label == label).expect(label);
    ui.model_action(m, Action::Select)
}

#[test]
fn a_new_one_is_off_until_its_time_is_chosen() {
    let (mut ui, mut m) = at(LIST);
    assert_eq!(labels(&page(&ui, &m, LIST).rows), ["New Alarm", "Vibrate"]);
    press(&mut ui, &mut m, "New Alarm");
    assert_eq!(m.navigation.modal, Some(Modal::Alarm(AlarmField::Hour)));
    ui.model_action(&mut m, Action::Back);
    assert!(!m.alarms.list()[0].on, "left without a time");
    press(&mut ui, &mut m, "Time");
    assert_eq!(m.navigation.modal_focus, 7);
    pick(&mut ui, &mut m, "6 AM");
    assert_eq!(m.navigation.modal, Some(Modal::Alarm(AlarmField::Minute)));
    assert_eq!(pick(&mut ui, &mut m, "05"), Effect::SaveSoon);
    let alarm = &m.alarms.list()[0];
    assert_eq!((alarm.hour, alarm.minute, alarm.on), (6, 5, true));
    assert_eq!(m.navigation.modal, None);
}

#[test]
fn the_page_and_the_chip_agree_on_the_next_one() {
    let (ui, m) = with(&[Alarm::new(23, 0), Alarm::new(7, 0)]);
    assert_eq!(
        next_label(&ui, &m).unwrap(),
        "Today 11:00 PM, in 1 h 13 min"
    );
    let (ui, m) = with(&[Alarm::new(7, 0)]);
    let shown = next_label(&ui, &m).unwrap();
    assert_eq!(shown, "Tomorrow 7:00 AM, in 9 h 13 min");
    let (_, chip) = m.alarms.next(&time_zone::rule(&m), EVENING).unwrap();
    assert!(shown.starts_with(&format!("Tomorrow {}", moment_label(&m, chip))));
    let sunday = Alarm {
        days: 1,
        ..Alarm::new(9, 30)
    };
    let (ui, m) = with(&[sunday]);
    assert!(next_label(&ui, &m).unwrap().starts_with("Sun 9:30 AM, in "));
}

#[test]
fn a_song_on_a_card_that_is_out_is_none_to_ring_with() {
    let (ui, mut m) = with(&[]);
    m.library.tracks[0].online = true;
    let path = m.library.tracks[0].path.to_string_lossy().into_owned();
    let title = "Song".into();
    let alarm = Alarm {
        sound: Sound::Song { path, title },
        ..Alarm::new(7, 0)
    };
    m.alarms.put(None, alarm, EVENING).unwrap();
    assert_eq!(ui.alarm_songs(&m, 0), [0]);
    m.library.tracks[0].online = false;
    assert!(ui.alarm_songs(&m, 0).is_empty());
}

#[test]
fn the_page_says_when_none_can_ring() {
    let (mut ui, mut m) = with(&[Alarm::new(7, 0)]);
    let status = |ui: &Ui, m: &AppModel| page(ui, m, LIST).status.unwrap();
    assert!(status(&ui, &m).ends_with(NOT_OFF));
    ui.clocks.plugged = true;
    assert!(status(&ui, &m).ends_with(PLUGGED));
    ui.clocks.unsure = true;
    assert!(status(&ui, &m).ends_with(UNSURE));
    m.alarms.clock_set = false;
    assert_eq!(status(&ui, &m), NO_CLOCK);
    assert_eq!(entry(&ui, &m).secondary, "");
}

#[test]
fn power_off_says_that_an_alarm_would_be_lost() {
    let ask = Some(Modal::Confirm(reborn_core::ConfirmAction::PowerOff));
    let (ui, mut m) = with(&[Alarm::new(7, 0)]);
    m.navigation.modal = ask.clone();
    assert_eq!(ui.modal_copy(&m).1, LOST);
    let (ui, mut m) = with(&[Alarm {
        on: false,
        ..Alarm::new(7, 0)
    }]);
    m.navigation.modal = ask;
    assert_eq!(
        ui.modal_copy(&m).1,
        "The player will save your queue and playback position."
    );
}

#[test]
fn days_are_chosen_whole_or_one_by_one() {
    let (mut ui, mut m) = with(&[Alarm::new(7, 0)]);
    press(&mut ui, &mut m, "7:00 AM");
    press(&mut ui, &mut m, "Repeat");
    pick(&mut ui, &mut m, "Mon to Fri");
    assert_eq!(m.alarms.list()[0].days, WEEKDAYS);
    press(&mut ui, &mut m, "Repeat");
    pick(&mut ui, &mut m, "Friday");
    pick(&mut ui, &mut m, "Sunday");
    assert_eq!(m.navigation.modal, Some(Modal::Alarm(AlarmField::Days)));
    assert_eq!(days_label(m.alarms.list()[0].days), "Mon Tue Wed Thu Sun");
    let rows = ui.modal_rows_public(&m, &[]);
    let on: Vec<_> = rows.iter().filter(|r| r.secondary == "On").collect();
    assert_eq!((on.len(), on[4].label.as_str()), (5, "Sunday"));
}

#[test]
fn the_sound_is_the_tone_the_song_playing_or_a_playlist() {
    let (mut ui, mut m) = with(&[Alarm::new(7, 0)]);
    let song = m.current().unwrap().clone();
    press(&mut ui, &mut m, "7:00 AM");
    press(&mut ui, &mut m, "Sound");
    pick(&mut ui, &mut m, &format!("Now: {}", song.title));
    let Sound::Song { path, title } = &m.alarms.list()[0].sound else {
        panic!("no song");
    };
    assert_eq!(
        (path.as_str(), title),
        (song.path.to_str().unwrap(), &song.title)
    );
    // It stays to be seen and kept when another one plays.
    press(&mut ui, &mut m, "Sound");
    assert_eq!(m.navigation.modal_focus, 1);
    ui.model_action(&mut m, Action::Select);
    assert!(matches!(m.alarms.list()[0].sound, Sound::Song { .. }));
    press(&mut ui, &mut m, "Sound");
    pick(&mut ui, &mut m, "Tone");
    assert_eq!(m.alarms.list()[0].sound, Sound::Tone);
}

#[test]
fn off_deleted_and_no_more_than_five() {
    let all: Vec<_> = (0..MOST as u8).map(|n| Alarm::new(7, n)).collect();
    let (mut ui, mut m) = with(&all);
    assert_eq!(page(&ui, &m, LIST).rows.len(), 6);
    assert!(!labels(&page(&ui, &m, LIST).rows).contains(&"New Alarm"));
    press(&mut ui, &mut m, "7:03 AM");
    press(&mut ui, &mut m, "On");
    assert!(!m.alarms.list()[3].on);
    assert_eq!(press(&mut ui, &mut m, "Delete Alarm"), Effect::SaveSoon);
    assert_eq!(m.navigation.filter, LIST);
    assert_eq!(m.alarms.list().len(), 4);
    press(&mut ui, &mut m, "Vibrate");
    assert!(m.alarms.without_motor);
    press(&mut ui, &mut m, "Vibrate");
    assert!(!m.alarms.without_motor);
}
