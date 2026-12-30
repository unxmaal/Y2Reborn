//! The alarm clock (y2r-qnwh.14): only the time of day and the weekdays are kept. The moment is
//! worked out anew each time, so that a clock, a zone or a changeover that moves takes it along.
use crate::{
    clock::{self, Local, Rule},
    copies,
};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

pub const MOST: usize = 5;
pub const SNOOZE_S: i64 = 9 * 60;
/// So many snoozes in a row; the ringing after them ends by itself.
pub const MOST_SNOOZES: u8 = 3;
/// Found later than this, an alarm is only told.
pub const LATE_S: i64 = 5 * 60;
/// A clock that moves by more was set, not corrected.
const SET_S: i64 = 2 * 60;
const DAY_S: i64 = 86_400;
const EVERY_DAY: u8 = 0b111_1111;
/// Monday to Friday; bit 0 is Sunday.
pub const WEEKDAYS: u8 = 0b011_1110;
pub const WEEKEND: u8 = 0b100_0001;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    #[default]
    Tone,
    Song {
        path: String,
        title: String,
    },
    Playlist {
        path: String,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub hour: u8,
    pub minute: u8,
    /// Bit 0 is Sunday; none: once.
    #[serde(default)]
    pub days: u8,
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub sound: Sound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Snooze {
    until: i64,
    count: u8,
    alarm: usize,
}

/// What a look at the clock found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Ring { alarm: usize, at: i64 },
    Missed { at: i64 },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Alarms {
    #[serde(default)]
    list: Vec<Alarm>,
    /// Everything up to this moment has rung or was told.
    #[serde(default)]
    seen: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snooze: Option<Snooze>,
    /// Said until it is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    missed: Option<i64>,
    #[serde(default)]
    pub without_motor: bool,
    /// The player knows the time, by network, by its own chip or by hand.
    #[serde(skip)]
    pub clock_set: bool,
    #[serde(skip)]
    unsaved: bool,
    /// The clock and the time since the start at the last look.
    #[serde(skip)]
    looked: Option<(i64, i64)>,
}

impl Alarm {
    pub fn new(hour: u8, minute: u8) -> Self {
        Alarm {
            hour,
            minute,
            days: 0,
            on: true,
            sound: Sound::Tone,
        }
    }
    fn valid(&self) -> bool {
        self.hour < 24 && self.minute < 60 && self.days <= EVERY_DAY
    }
    /// The first moment after `after`; none while it is off.
    pub fn next(&self, rule: &Rule, after: i64) -> Option<i64> {
        if !self.on {
            return None;
        }
        let today = rule.local(after).seconds().div_euclid(DAY_S);
        (today..=today + 8)
            .filter(|day| self.days == 0 || self.days & (1 << (day + 4).rem_euclid(7)) != 0)
            .map(|day| {
                let time = Local {
                    hour: self.hour,
                    minute: self.minute,
                    ..clock::civil(day * DAY_S)
                };
                rule.first_at(&time)
            })
            .find(|at| *at > after)
    }
}

impl Alarms {
    pub fn load(path: &Path) -> Option<Self> {
        copies::load(path, Self::read)
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        let alarms: Self = serde_json::from_slice(bytes).ok()?;
        let fits = alarms.list.len() <= MOST && alarms.list.iter().all(Alarm::valid);
        fits.then_some(alarms)
    }
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        copies::save(path, &bytes, |b| Some(!Self::read(b)?.list.is_empty()))?;
        self.unsaved = false;
        Ok(())
    }
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }
    pub fn list(&self) -> &[Alarm] {
        &self.list
    }

    /// Adds one, or changes the one there; none when there is no room. Nothing before `now` rings.
    pub fn put(&mut self, at: Option<usize>, alarm: Alarm, now: i64) -> Option<usize> {
        let at = match at {
            Some(at) if at < self.list.len() && alarm.valid() => {
                self.list[at] = alarm;
                at
            }
            None if self.list.len() < MOST && alarm.valid() => {
                self.list.push(alarm);
                self.list.len() - 1
            }
            _ => return None,
        };
        self.forget_snooze_of(at);
        self.from_here(now);
        Some(at)
    }
    pub fn remove(&mut self, at: usize, now: i64) {
        if at < self.list.len() {
            self.list.remove(at);
            self.snooze = None;
            self.from_here(now);
        }
    }
    fn forget_snooze_of(&mut self, at: usize) {
        self.snooze = self.snooze.filter(|s| s.alarm != at);
    }
    /// The clock or the zone was set: what lies between was never due.
    pub fn from_here(&mut self, now: i64) {
        self.seen = now;
        self.unsaved = true;
    }

    /// The next to ring, a snoozed one included. The page and the clock chip both ask here.
    pub fn next(&self, rule: &Rule, now: i64) -> Option<(usize, i64)> {
        let from = self.seen.max(now);
        let times = self.list.iter().enumerate();
        let times = times.filter_map(|(i, alarm)| Some((i, alarm.next(rule, from)?)));
        let snoozed = self.waiting().map(|s| (s.alarm, s.until));
        times.chain(snoozed).min_by_key(|(_, at)| *at)
    }

    /// What is due. `running`: seconds since the start, sleep included. Not asked while the clock
    /// is not set.
    pub fn look(&mut self, rule: &Rule, now: i64, running: i64) -> Option<Found> {
        let before = self.looked.replace((now, running));
        let jump = before.map_or(0, |(then, ran)| (now - then) - (running - ran));
        let set = jump.abs() > SET_S;
        // Never looked at, or back in time by more than a correction.
        if set || self.seen == 0 || now < self.seen - SET_S {
            // Nine minutes stay nine minutes; without a look before nobody knows how many are left.
            self.snooze = self.snooze.filter(|_| set).map(|s| match s.until {
                i64::MAX => s,
                until => Snooze {
                    until: until + jump,
                    ..s
                },
            });
            self.from_here(now);
            return None;
        }
        let seen = self.seen;
        let due = |alarm: &Alarm| {
            let mut last = alarm.next(rule, seen).filter(|at| *at <= now)?;
            while let Some(at) = alarm.next(rule, last).filter(|at| *at <= now) {
                last = at;
            }
            Some(last)
        };
        let times = self.list.iter().enumerate();
        let times: Vec<_> = times.filter_map(|(i, a)| Some((i, due(a)?))).collect();
        let snoozed = self.snooze.filter(|s| s.until <= now);
        let snoozed = snoozed.map(|s| (s.alarm, s.until));
        let (alarm, at) = times
            .iter()
            .copied()
            .chain(snoozed)
            .max_by_key(|(_, at)| *at)?;
        for (i, _) in &times {
            self.list[*i].on = self.list[*i].days != 0;
        }
        if times.is_empty() {
            // Its count goes on until it is stopped.
            self.snooze = self.snooze.map(|s| Snooze {
                until: i64::MAX,
                ..s
            });
        } else {
            self.snooze = None;
        }
        self.from_here(now);
        if now - at <= LATE_S {
            return Some(Found::Ring { alarm, at });
        }
        self.snooze = None;
        self.missed = Some(at);
        Some(Found::Missed { at })
    }

    /// False: it was snoozed often enough and goes on ringing.
    pub fn snooze(&mut self, alarm: usize, now: i64) -> bool {
        let count = self.snooze.map_or(0, |s| s.count);
        if count >= MOST_SNOOZES {
            return false;
        }
        self.snooze = Some(Snooze {
            until: now + SNOOZE_S,
            count: count + 1,
            alarm,
        });
        self.unsaved = true;
        true
    }
    pub fn no_more_snoozing(&self) -> bool {
        self.snooze.is_some_and(|s| s.count >= MOST_SNOOZES)
    }
    pub fn snoozed_until(&self) -> Option<i64> {
        self.waiting().map(|s| s.until)
    }
    fn waiting(&self) -> Option<Snooze> {
        self.snooze.filter(|s| s.until != i64::MAX)
    }
    /// The owner stopped it.
    pub fn stop(&mut self) {
        self.snooze = None;
        self.unsaved = true;
    }
    /// Nobody answered.
    pub fn unanswered(&mut self, at: i64) {
        self.stop();
        self.missed = Some(at);
    }
    pub fn set_motor(&mut self, on: bool) {
        self.without_motor = !on;
        self.unsaved = true;
    }
    pub fn missed(&self) -> Option<i64> {
        self.missed
    }
    pub fn read_missed(&mut self) {
        self.unsaved |= self.missed.take().is_some();
    }
}

#[cfg(test)]
#[path = "alarms_tests.rs"]
mod tests;
