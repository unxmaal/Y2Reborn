//! The alarm pages: Date & Time's screen with filters of their own, as the timer's.
use crate::{date_time, pages::Page, time_zone, Alert, Item, RowKind, Ui};
use reborn_core::{
    alarms::{Alarm, Sound, MOST, WEEKDAYS, WEEKEND},
    clock::{self, Local},
    AlarmField, AppModel, Effect, Modal, NormalizedInput, PhysicalControl, Screen,
};
use std::path::Path;

pub const LIST: &str = "alarms";
const EVERY_DAY: u8 = 127;
/// As the week is read; a day's bit is its number from Sunday.
const WEEK: [(u8, &str); 7] = [
    (1, "Monday"),
    (2, "Tuesday"),
    (3, "Wednesday"),
    (4, "Thursday"),
    (5, "Friday"),
    (6, "Saturday"),
    (0, "Sunday"),
];
pub const PLUGGED: &str = "Headphones are plugged in: the alarm rings there.";
const NOT_OFF: &str = "It rings while the player is on or asleep, not when it is powered off.";
/// On the question before the player is switched off.
pub(crate) const LOST: &str =
    "An alarm is set. It does not ring when the player is off. Your queue and position are saved.";
const NO_CLOCK: &str = "The clock is not set, so no alarm rings. Set it by hand or with Wi-Fi.";
pub const UNSURE: &str = "The player could not set its wake-up. Asleep, it may not ring.";

pub(crate) fn page_of(filter: &str) -> Option<usize> {
    filter.strip_prefix("alarm:")?.parse().ok()
}
pub(crate) fn is_page(filter: &str) -> bool {
    filter == LIST || page_of(filter).is_some()
}
pub(crate) fn title(filter: &str) -> Option<&'static str> {
    match page_of(filter) {
        Some(_) => Some("Alarm"),
        None => (filter == LIST).then_some("Alarms"),
    }
}

/// "7:00 AM", as the status bar writes it.
pub fn time_label(m: &AppModel, hour: u8, minute: u8) -> String {
    let t = Local {
        hour,
        minute,
        ..clock::civil(0)
    };
    clock::clock_text(&t, date_time::twelve_hour(m))
}
pub fn moment_label(m: &AppModel, at: i64) -> String {
    let t = time_zone::rule(m).local(at);
    clock::clock_text(&t, date_time::twelve_hour(m))
}

/// Title, text and button of an alarm's alert.
pub(crate) fn alert_copy(alert: &Alert) -> Option<(&str, &'static str, &'static str)> {
    match alert {
        Alert::AlarmRings { time, last: false } => Some((
            time,
            "Any button: 9 more minutes. Hold Select: stop.",
            "Snooze",
        )),
        Alert::AlarmRings { time, last: true } => Some((
            time,
            "It was snoozed three times. Hold Select to stop it.",
            "Hold to Stop",
        )),
        Alert::AlarmMissed { time } => {
            Some((time, "This alarm was missed. Press any button.", "OK"))
        }
        _ => None,
    }
}

/// What an input means while an alarm rings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Nothing,
    Snooze,
    Stop,
}

impl Ui {
    /// Any button snoozes; Select does when it is let go, and stops the alarm once it is held.
    /// None: the input is not the alarm's.
    pub fn alarm_takes(&mut self, input: NormalizedInput) -> Option<Answer> {
        use NormalizedInput::*;
        const SELECT: PhysicalControl = PhysicalControl::Select;
        if !self.alarm_rings() {
            return None;
        }
        let taken = &mut self.clocks.swallowed;
        match input {
            Press(button) => {
                taken.retain(|b| *b != button);
                taken.push(button);
                let tap = button == SELECT;
                Some(if tap { Answer::Nothing } else { Answer::Snooze })
            }
            // Its release is swallowed after the alert is closed.
            LongPress(SELECT) if taken.contains(&SELECT) => Some(Answer::Stop),
            Release(SELECT) if taken.contains(&SELECT) => {
                taken.retain(|b| *b != SELECT);
                Some(Answer::Snooze)
            }
            LongPress(b) | Repeat(b) => taken.contains(&b).then_some(Answer::Nothing),
            Release(b) | Cancel(b) => {
                let ours = taken.contains(&b);
                taken.retain(|other| *other != b);
                ours.then_some(Answer::Nothing)
            }
            WheelClockwise(_) | WheelCounterClockwise(_) => Some(Answer::Nothing),
        }
    }
    /// The songs an alarm plays, those that are there now; none for the tone.
    pub fn alarm_songs(&self, m: &AppModel, alarm: usize) -> Vec<usize> {
        let tracks = &m.library.tracks;
        let mut songs = match m.alarms.list().get(alarm).map(|a| &a.sound) {
            Some(Sound::Song { path, .. }) => {
                let at = tracks.iter().position(|t| t.path == Path::new(path));
                at.into_iter().collect()
            }
            Some(Sound::Playlist { path, .. }) => {
                let list = self.playlists.get(Path::new(path));
                let songs = list.map(|p| self.resolved(tracks, p)).unwrap_or_default();
                songs.into_iter().flatten().collect()
            }
            _ => vec![],
        };
        songs.retain(|i| tracks.get(*i).is_some_and(|t| t.online));
        songs
    }
    pub fn alarm_rings(&self) -> bool {
        matches!(self.alert, Some(Alert::AlarmRings { .. }))
    }
}

fn days_label(days: u8) -> String {
    match days {
        0 => "Once".into(),
        EVERY_DAY => "Every Day".into(),
        WEEKDAYS => "Mon to Fri".into(),
        WEEKEND => "Weekend".into(),
        _ => {
            let on = WEEK.iter().filter(|(bit, _)| days & (1 << bit) != 0);
            on.map(|(_, name)| &name[..3]).collect::<Vec<_>>().join(" ")
        }
    }
}

fn sound_label(sound: &Sound) -> &str {
    match sound {
        Sound::Tone => "Tone",
        Sound::Song { title, .. } => title,
        Sound::Playlist { name, .. } => name,
    }
}

/// "Tomorrow 7:00 AM, in 9 h 12 min", from the function that arms the clock chip.
pub fn next_label(ui: &Ui, m: &AppModel) -> Option<String> {
    let now = time_zone::now(ui);
    let rule = time_zone::rule(m);
    let (_, at) = m.alarms.next(&rule, now)?;
    let day = |utc: i64| rule.local(utc).seconds().div_euclid(86_400);
    let word = match day(at) - day(now) {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        _ => clock::date_text(&rule.local(at), false)[..3].to_owned(),
    };
    let minutes = u64::try_from(at - now).unwrap_or(0).div_ceil(60);
    let left = crate::minutes_label(minutes);
    Some(format!("{word} {}, in {left}", moment_label(m, at)))
}

/// The row on Date & Time.
pub(crate) fn entry(ui: &Ui, m: &AppModel) -> Item {
    let next = m.alarms.next(&time_zone::rule(m), time_zone::now(ui));
    let next = next.filter(|_| m.smart.clock_set());
    let next = next.map(|(_, at)| moment_label(m, at));
    Item::new("Alarms", LIST)
        .with_secondary(next.unwrap_or_default())
        .with_kind(RowKind::Chevron)
}

pub(crate) fn page(ui: &Ui, m: &AppModel, filter: &str) -> Page {
    let mut page = match page_of(filter) {
        Some(at) => m.alarms.list().get(at).map_or_else(Page::default, |alarm| {
            Page::rows(vec![
                Item::new("On", "alarm_on").with_kind(RowKind::Toggle(alarm.on)),
                Item::new("Time", "alarm_time").with_secondary(time_label(
                    m,
                    alarm.hour,
                    alarm.minute,
                )),
                Item::new("Repeat", "alarm_days").with_secondary(days_label(alarm.days)),
                Item::new("Sound", "alarm_sound").with_secondary(sound_label(&alarm.sound)),
                Item::new("Delete Alarm", "alarm_delete"),
            ])
        }),
        None => list(m),
    };
    let next = next_label(ui, m).map(|next| format!("Next: {next}."));
    page.status = Some(match next {
        _ if !m.smart.clock_set() => NO_CLOCK.into(),
        Some(next) if ui.clocks.unsure => format!("{next} {UNSURE}"),
        Some(next) if ui.clocks.plugged => format!("{next} {PLUGGED}"),
        Some(next) => format!("{next} {NOT_OFF}"),
        None => NOT_OFF.into(),
    });
    page
}

fn list(m: &AppModel) -> Page {
    let alarms = m.alarms.list().iter().enumerate();
    let mut rows: Vec<Item> = alarms
        .map(|(i, a)| {
            let days = match a.on {
                true => days_label(a.days),
                false => "Off".into(),
            };
            Item::new(time_label(m, a.hour, a.minute), format!("alarm:{i}"))
                .with_secondary(days)
                .with_kind(RowKind::Chevron)
        })
        .collect();
    if rows.len() < MOST {
        rows.push(Item::new("New Alarm", "alarm_new"));
    }
    let motor = RowKind::Toggle(!m.alarms.without_motor);
    rows.push(Item::new("Vibrate", "alarm_motor").with_kind(motor));
    Page::rows(rows)
}

fn shown(m: &AppModel) -> Option<(usize, Alarm)> {
    let at = page_of(&m.navigation.filter)?;
    Some((at, m.alarms.list().get(at)?.clone()))
}

fn keep(ui: &Ui, m: &mut AppModel, at: usize, alarm: Alarm) -> Option<Effect> {
    m.alarms.put(Some(at), alarm, time_zone::now(ui))?;
    Some(Effect::SaveSoon)
}

fn open(ui: &Ui, m: &mut AppModel, field: AlarmField) -> Option<Effect> {
    let focus = picker(ui, m, field).1;
    Ui::open_modal(m, Modal::Alarm(field));
    m.navigation.modal_focus = focus;
    Some(Effect::None)
}

/// Select on a row of either page.
pub(crate) fn select(ui: &mut Ui, m: &mut AppModel, key: &str) -> Option<Effect> {
    match key {
        "alarm_new" => {
            // Off until its time is chosen: Back there leaves nothing that rings.
            let new = Alarm {
                on: false,
                ..Alarm::new(7, 0)
            };
            let at = m.alarms.put(None, new, time_zone::now(ui))?;
            Ui::go(m, Screen::DateTime, format!("alarm:{at}"));
            open(ui, m, AlarmField::Hour)?;
            Some(Effect::SaveSoon)
        }
        "alarm_motor" => {
            m.alarms.set_motor(m.alarms.without_motor);
            Some(Effect::SaveSoon)
        }
        "alarm_on" => {
            let (at, mut alarm) = shown(m)?;
            alarm.on = !alarm.on;
            keep(ui, m, at, alarm)
        }
        "alarm_time" => open(ui, m, AlarmField::Hour),
        "alarm_days" => open(ui, m, AlarmField::Days),
        "alarm_sound" => open(ui, m, AlarmField::Sound),
        "alarm_delete" => {
            m.alarms.remove(shown(m)?.0, time_zone::now(ui));
            Ui::back(m);
            m.navigation.focus = 0;
            Some(Effect::SaveSoon)
        }
        _ if page_of(key).is_some() => {
            Ui::go(m, Screen::DateTime, key);
            Some(Effect::None)
        }
        _ => None,
    }
}

fn check(item: Item, on: bool) -> Item {
    let mark = if on { "On" } else { "" };
    item.with_secondary(mark).with_kind(RowKind::Check(on))
}

/// A field's picker: its rows and the one to focus.
pub(crate) fn picker(ui: &Ui, m: &AppModel, field: AlarmField) -> (Vec<Item>, usize) {
    let Some((_, alarm)) = shown(m) else {
        return Default::default();
    };
    let row = |label: String, value: String| Item::new(label, format!("alarm_value:{value}"));
    match field {
        AlarmField::Hour => {
            let twelve = date_time::twelve_hour(m);
            let hours = (0..24).map(|n| row(date_time::hour_label(n, twelve), n.to_string()));
            (hours.collect(), usize::from(alarm.hour))
        }
        AlarmField::Minute => {
            let minutes = (0..60).map(|n| row(format!("{n:02}"), n.to_string()));
            (minutes.collect(), usize::from(alarm.minute))
        }
        AlarmField::Days => {
            let whole = [0, EVERY_DAY, WEEKDAYS, WEEKEND];
            let rows = whole
                .map(|days| check(row(days_label(days), days.to_string()), alarm.days == days));
            let single = WEEK.map(|(bit, name)| {
                let on = alarm.days & (1 << bit) != 0;
                check(row(name.into(), format!("day{bit}")), on)
            });
            let focus = whole.iter().position(|d| *d == alarm.days).unwrap_or(4);
            (rows.into_iter().chain(single).collect(), focus)
        }
        AlarmField::Sound => {
            let mut rows = vec![check(
                row("Tone".into(), "tone".into()),
                alarm.sound == Sound::Tone,
            )];
            if let Sound::Song { title, .. } = &alarm.sound {
                rows.push(check(row(title.clone(), "same".into()), true));
            }
            if let Some(song) = m.current() {
                rows.push(row(format!("Now: {}", song.title), "song".into()));
            }
            rows.extend(ui.playlists.lists.iter().map(|p| {
                let path = p.path.to_string_lossy().into_owned();
                let on = matches!(&alarm.sound, Sound::Playlist { path: own, .. } if *own == path);
                check(row(p.name.clone(), format!("list:{path}")), on)
            }));
            let on = |r: &Item| r.kind == RowKind::Check(true);
            let focus = rows.iter().position(on).unwrap_or(0);
            (rows, focus)
        }
    }
}

pub(crate) fn picker_copy(field: AlarmField) -> (String, String) {
    let (title, text) = match field {
        AlarmField::Hour => ("Hour", "Select keeps it; Back cancels."),
        AlarmField::Minute => ("Minute", "Select keeps it; Back cancels."),
        AlarmField::Days => ("Repeat", "Single days can be combined. Back when done."),
        AlarmField::Sound => ("Sound", "If it cannot play, the tone rings."),
    };
    (title.into(), text.into())
}

/// Select in a picker.
pub(crate) fn choose(ui: &mut Ui, m: &mut AppModel, field: AlarmField, key: &str) -> Effect {
    let Some((at, mut alarm)) = shown(m) else {
        Ui::close_modal(m);
        return Effect::None;
    };
    let value = key.strip_prefix("alarm_value:").unwrap_or_default();
    let number = value.parse::<u8>().ok();
    let mut then = None;
    match (field, number) {
        (AlarmField::Hour, Some(n)) => {
            alarm.hour = n;
            then = Some(AlarmField::Minute);
        }
        (AlarmField::Minute, Some(n)) => (alarm.minute, alarm.on) = (n, true),
        (AlarmField::Days, Some(n)) => alarm.days = n,
        (AlarmField::Days, None) => {
            if let Some(bit) = value.strip_prefix("day").and_then(|n| n.parse::<u8>().ok()) {
                alarm.days ^= 1 << bit.min(6);
                then = Some(AlarmField::Days);
            }
        }
        (AlarmField::Sound, None) => alarm.sound = sound(ui, m, value, alarm.sound),
        _ => {}
    }
    let focus = m.navigation.modal_focus;
    Ui::close_modal(m);
    let kept = keep(ui, m, at, alarm).unwrap_or(Effect::None);
    if let Some(next) = then {
        open(ui, m, next);
        if next == AlarmField::Days {
            m.navigation.modal_focus = focus;
        }
    }
    kept
}

fn sound(ui: &Ui, m: &AppModel, value: &str, before: Sound) -> Sound {
    match value {
        "tone" => Sound::Tone,
        "song" => m.current().map_or(before, |song| Sound::Song {
            path: song.path.to_string_lossy().into_owned(),
            title: song.title.clone(),
        }),
        _ => {
            let path = value.strip_prefix("list:");
            let list = ui.playlists.lists.iter();
            let list = list.map(|p| (p.path.to_string_lossy(), &p.name));
            let mut list = list.filter(|(p, _)| path == Some(p));
            list.next().map_or(before, |(path, name)| Sound::Playlist {
                path: path.into_owned(),
                name: name.clone(),
            })
        }
    }
}

#[cfg(test)]
#[path = "alarms_tests.rs"]
mod tests;
