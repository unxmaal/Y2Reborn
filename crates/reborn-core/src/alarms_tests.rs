use super::*;
use crate::clock::{civil, zone, Local};

fn at(rule: &Rule, text: (i32, u8, u8, u8, u8)) -> i64 {
    let (year, month, day, hour, minute) = text;
    let t = Local {
        year,
        month,
        day,
        hour,
        minute,
    };
    rule.first_at(&t)
}
fn new_york() -> Rule {
    zone("America/New_York").unwrap()
}
fn one(alarm: Alarm, now: i64) -> Alarms {
    let mut alarms = Alarms::default();
    alarms.put(None, alarm, now).unwrap();
    alarms
}
/// A look at `now` by a player that ran all the time.
fn look(alarms: &mut Alarms, rule: &Rule, now: i64) -> Option<Found> {
    alarms.look(rule, now, now)
}

#[test]
fn once_is_the_next_time_the_clock_shows_it() {
    let ny = new_york();
    let evening = at(&ny, (2026, 12, 29, 22, 0));
    let next = Alarm::new(7, 0).next(&ny, evening).unwrap();
    assert_eq!(next, at(&ny, (2026, 12, 30, 7, 0)));
    assert_eq!(next - evening, 9 * 3600);
    let later = Alarm::new(23, 0).next(&ny, evening).unwrap();
    assert_eq!(later, at(&ny, (2026, 12, 29, 23, 0)));
    // The very minute has passed.
    assert_eq!(Alarm::new(22, 0).next(&ny, evening), Some(evening + 86_400));
}

#[test]
fn weekdays_pass_over_the_weekend() {
    let ny = new_york();
    // 2027-01-01 is a Friday.
    let friday = at(&ny, (2027, 1, 1, 8, 0));
    let next = |days| {
        Alarm {
            days,
            ..Alarm::new(7, 0)
        }
        .next(&ny, friday)
    };
    assert_eq!(next(WEEKDAYS), Some(at(&ny, (2027, 1, 4, 7, 0))));
    assert_eq!(next(WEEKEND), Some(at(&ny, (2027, 1, 2, 7, 0))));
    // Fridays only, just after it rang: a week later.
    assert_eq!(next(1 << 5), Some(at(&ny, (2027, 1, 8, 7, 0))));
}

#[test]
fn a_skipped_hour_rings_at_its_end_and_a_doubled_one_once() {
    let ny = new_york();
    let before = at(&ny, (2027, 3, 13, 12, 0));
    let next = Alarm::new(2, 30).next(&ny, before).unwrap();
    assert_eq!((ny.local(next).hour, ny.local(next).minute), (3, 0));
    assert_eq!(ny.local(next - 1).hour, 1);
    let morning = Alarm::new(7, 0).next(&ny, before).unwrap();
    assert_eq!(
        morning - before,
        18 * 3600,
        "an hour less than on other days"
    );
    let before = at(&ny, (2027, 11, 6, 12, 0));
    let half = Alarm {
        days: EVERY_DAY,
        ..Alarm::new(1, 30)
    };
    let first = half.next(&ny, before).unwrap();
    assert_eq!(first, at(&ny, (2027, 11, 7, 1, 30)));
    assert_eq!(first - before, (13 * 60 + 30) * 60);
    let second = half.next(&ny, first).unwrap();
    assert_eq!(ny.local(second).day, 8, "not again an hour later");
}

#[test]
fn a_zone_without_changeovers_and_a_southern_one() {
    let phoenix = zone("America/Phoenix").unwrap();
    let night = at(&phoenix, (2027, 3, 13, 22, 0));
    let next = Alarm::new(7, 0).next(&phoenix, night).unwrap();
    assert_eq!(next - night, 9 * 3600);
    let sydney = zone("Australia/Sydney").unwrap();
    let before = at(&sydney, (2026, 10, 3, 12, 0));
    let next = Alarm::new(2, 30).next(&sydney, before).unwrap();
    assert_eq!((sydney.local(next).day, sydney.local(next).hour), (4, 3));
}

/// Every zone, every hour of a year: the clock then shows the time, or the hour was skipped.
#[test]
fn first_at_agrees_with_the_clock_everywhere() {
    for (name, rule) in clock::zones() {
        for hour in 0..366 * 24 {
            let t = civil(1_798_700_400 + hour * 3600);
            let found = rule.first_at(&t);
            let shown = rule.local(found);
            let earlier = rule.local(found - 3600);
            assert_ne!(earlier, t, "{name}: an earlier one");
            if shown != t {
                let gap = shown.seconds() - rule.local(found - 1).seconds();
                assert!(gap > 60, "{name} {t:?} -> {shown:?}");
            }
        }
    }
}

#[test]
fn it_rings_once_and_a_single_one_turns_itself_off() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let mut alarms = one(Alarm::new(7, 0), seven - 60);
    assert_eq!(look(&mut alarms, &ny, seven - 1), None);
    assert_eq!(alarms.next(&ny, seven - 1), Some((0, seven)));
    assert_eq!(
        look(&mut alarms, &ny, seven),
        Some(Found::Ring {
            alarm: 0,
            at: seven
        })
    );
    assert_eq!(look(&mut alarms, &ny, seven + 1), None);
    assert!(!alarms.list()[0].on);
    assert_eq!(alarms.next(&ny, seven + 1), None);
}

#[test]
fn after_a_start_five_minutes_late_still_rings_and_more_is_told() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let every = Alarm {
        days: EVERY_DAY,
        ..Alarm::new(7, 0)
    };
    let mut alarms = one(every.clone(), seven - 3600);
    assert_eq!(
        alarms.look(&ny, seven + 300, 20),
        Some(Found::Ring {
            alarm: 0,
            at: seven
        })
    );
    let mut alarms = one(every, seven - 3600);
    // Off for three days: only the last one is told.
    let last = seven + 2 * 86_400;
    assert_eq!(
        alarms.look(&ny, last + 301, 20),
        Some(Found::Missed { at: last })
    );
    assert_eq!(alarms.missed(), Some(last));
    alarms.read_missed();
    assert_eq!(alarms.missed(), None);
    assert!(alarms.list()[0].on);
}

#[test]
fn a_clock_that_is_set_rings_nothing_and_a_correction_loses_nothing() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let every = Alarm {
        days: EVERY_DAY,
        ..Alarm::new(7, 0)
    };
    let mut alarms = one(every, seven - 3600);
    alarms.look(&ny, seven - 3600, 100);
    // Set two hours ahead, over the alarm.
    assert_eq!(alarms.look(&ny, seven + 3600, 101), None);
    assert_eq!(alarms.next(&ny, seven + 3600), Some((0, seven + 86_400)));
    // Set back: today's is due again.
    assert_eq!(alarms.look(&ny, seven - 600, 102), None);
    assert_eq!(alarms.next(&ny, seven - 600), Some((0, seven)));
    alarms.look(&ny, seven - 10, 692);
    // A correction by half a minute, over the alarm and then back.
    let rings = alarms.look(&ny, seven + 20, 693);
    assert_eq!(
        rings,
        Some(Found::Ring {
            alarm: 0,
            at: seven
        })
    );
    assert_eq!(alarms.look(&ny, seven - 9, 694), None);
    assert_eq!(alarms.look(&ny, seven + 1, 704), None, "not twice");
}

#[test]
fn a_snooze_keeps_its_nine_minutes_when_the_clock_is_set() {
    let rule = zone("UTC").unwrap();
    for jump in [300, 7200, -7200] {
        let mut alarms = Alarms::default();
        alarms.put(None, Alarm::new(7, 0), 0);
        let seven = 7 * 3600;
        assert_eq!(alarms.look(&rule, seven - 1, 0), None);
        assert!(alarms.look(&rule, seven, 1).is_some());
        assert!(alarms.snooze(0, seven));
        assert_eq!(alarms.look(&rule, seven + 60 + jump, 61), None);
        let until = seven + SNOOZE_S + jump;
        assert_eq!(alarms.snoozed_until(), Some(until));
        assert_eq!(alarms.look(&rule, until - 1, SNOOZE_S), None);
        let rings = Some(Found::Ring {
            alarm: 0,
            at: until,
        });
        assert_eq!(alarms.look(&rule, until, SNOOZE_S + 1), rings);
        // While it rings again it is no longer snoozed, whatever the clock does.
        assert_eq!(alarms.look(&rule, until + 1 - jump, SNOOZE_S + 2), None);
        assert_eq!(alarms.snoozed_until(), None);
    }
}

#[test]
fn asleep_the_clock_goes_on_and_the_alarm_is_found_after_it() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let mut alarms = one(Alarm::new(7, 0), seven - 30_000);
    look(&mut alarms, &ny, seven - 30_000);
    assert!(matches!(
        look(&mut alarms, &ny, seven + 2),
        Some(Found::Ring { .. })
    ));
}

#[test]
fn three_snoozes_and_then_no_more() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let mut alarms = one(Alarm::new(7, 0), seven - 60);
    let mut now = seven;
    for _ in 0..MOST_SNOOZES {
        assert!(matches!(
            look(&mut alarms, &ny, now),
            Some(Found::Ring { alarm: 0, .. })
        ));
        assert!(alarms.snooze(0, now));
        assert_eq!(alarms.next(&ny, now), Some((0, now + SNOOZE_S)));
        assert_eq!(look(&mut alarms, &ny, now + SNOOZE_S - 1), None);
        now += SNOOZE_S;
    }
    assert!(matches!(
        look(&mut alarms, &ny, now),
        Some(Found::Ring { .. })
    ));
    assert_eq!(alarms.next(&ny, now), None, "nothing waits while it rings");
    assert!(!alarms.snooze(0, now));
    alarms.unanswered(now);
    assert_eq!((alarms.missed(), alarms.snoozed_until()), (Some(now), None));
}

#[test]
fn stopped_or_changed_it_does_not_come_back() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let mut alarms = one(Alarm::new(7, 0), seven - 60);
    look(&mut alarms, &ny, seven);
    alarms.snooze(0, seven);
    alarms.stop();
    assert_eq!(look(&mut alarms, &ny, seven + SNOOZE_S), None);
    let mut alarms = one(Alarm::new(7, 0), seven - 60);
    look(&mut alarms, &ny, seven);
    alarms.snooze(0, seven);
    let later = alarms.put(Some(0), Alarm::new(9, 0), seven + 5);
    assert_eq!(later, Some(0));
    assert_eq!(alarms.next(&ny, seven + 5), Some((0, seven + 2 * 3600)));
}

#[test]
fn two_at_once_are_one_ringing() {
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let mut alarms = one(Alarm::new(7, 0), seven - 60);
    alarms.put(None, Alarm::new(7, 0), seven - 60);
    assert!(matches!(
        look(&mut alarms, &ny, seven),
        Some(Found::Ring { .. })
    ));
    assert_eq!(look(&mut alarms, &ny, seven + 1), None);
    assert!(alarms.list().iter().all(|a| !a.on));
}

#[test]
fn no_more_than_five_and_only_real_times() {
    let mut alarms = Alarms::default();
    for minute in 0..MOST as u8 {
        assert!(alarms.put(None, Alarm::new(7, minute), 1).is_some());
    }
    assert_eq!(alarms.put(None, Alarm::new(8, 0), 1), None);
    assert_eq!(alarms.put(Some(0), Alarm::new(24, 0), 1), None);
    assert_eq!(alarms.put(Some(9), Alarm::new(8, 0), 1), None);
    alarms.remove(9, 1);
    assert_eq!(alarms.list().len(), MOST);
    alarms.remove(0, 1);
    assert_eq!(alarms.list()[0].minute, 1);
}

#[test]
fn the_file_keeps_all_and_a_bad_one_is_refused() {
    let folder = std::env::temp_dir().join(format!("alarms-{:?}", std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("alarms.json");
    let ny = new_york();
    let seven = at(&ny, (2026, 12, 30, 7, 0));
    let (path, title) = ("Music/a.mp3".to_owned(), "A".to_owned());
    let sound = Sound::Song { path, title };
    let mut alarms = one(
        Alarm {
            days: WEEKDAYS,
            sound,
            ..Alarm::new(7, 0)
        },
        seven - 60,
    );
    look(&mut alarms, &ny, seven);
    alarms.snooze(0, seven);
    alarms.save(&file).unwrap();
    assert!(!alarms.unsaved());
    let mut again = Alarms::load(&file).unwrap();
    assert_eq!(again.list(), alarms.list());
    // Started again during the snooze: it still rings.
    assert!(matches!(
        again.look(&ny, seven + SNOOZE_S, 9),
        Some(Found::Ring { .. })
    ));
    let bad = folder.join("bad.json");
    std::fs::write(&bad, r#"{"list":[{"hour":25,"minute":0}]}"#).unwrap();
    assert_eq!(Alarms::load(&bad), None);
    let short = folder.join("short.json");
    std::fs::write(&short, r#"{"list":[{"hour":6,"minute":5}]}"#).unwrap();
    assert!(!Alarms::load(&short).unwrap().list()[0].on);
    let _ = std::fs::remove_dir_all(&folder);
}
