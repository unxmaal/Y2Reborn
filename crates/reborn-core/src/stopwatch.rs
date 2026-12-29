//! A stopwatch and a timer. Both are told the time in milliseconds of a clock that goes on during
//! sleep (CLOCK_BOOTTIME), so neither counts anything itself. They live in memory: a restart ends
//! them.
use std::time::Duration;

/// The timer's lengths in minutes; the last one is the longest it takes.
pub const TIMER_MINUTES: [u16; 14] = [1, 3, 5, 10, 15, 20, 30, 45, 60, 90, 120, 240, 480, 1440];
/// Laps kept; a further one takes the place of the oldest.
pub const LAPS: usize = 99;

/// The stopwatch: what it counted before, and since when it runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stopwatch {
    before_ms: u64,
    since: Option<u64>,
    /// Number and length, the oldest first.
    laps: Vec<(usize, u64)>,
    lap_from: u64,
}

impl Stopwatch {
    pub fn running(&self) -> bool {
        self.since.is_some()
    }
    /// Never started since the last reset.
    pub fn is_clear(&self) -> bool {
        *self == Self::default()
    }
    pub fn elapsed_ms(&self, now: u64) -> u64 {
        self.before_ms + self.since.map_or(0, |since| now.saturating_sub(since))
    }
    /// Start, or stop and keep what was counted.
    pub fn toggle(&mut self, now: u64) {
        let elapsed = self.elapsed_ms(now);
        self.since = match self.since {
            Some(_) => None,
            None => Some(now),
        };
        self.before_ms = elapsed;
    }
    /// The time since the lap before; only while it runs.
    pub fn lap(&mut self, now: u64) {
        if !self.running() {
            return;
        }
        let (elapsed, number) = (
            self.elapsed_ms(now),
            self.laps.last().map_or(1, |l| l.0 + 1),
        );
        if self.laps.len() == LAPS {
            self.laps.remove(0);
        }
        self.laps.push((number, elapsed - self.lap_from));
        self.lap_from = elapsed;
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    /// The laps, the newest first: number and length.
    pub fn laps(&self) -> impl Iterator<Item = (usize, u64)> + '_ {
        self.laps.iter().rev().copied()
    }
}

/// A running timer: the moment it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub minutes: u16,
    ends: u64,
}

impl Timer {
    pub fn new(minutes: u16, now: u64) -> Self {
        let longest = TIMER_MINUTES[TIMER_MINUTES.len() - 1];
        let minutes = minutes.clamp(1, longest);
        Self {
            minutes,
            ends: now + u64::from(minutes) * 60_000,
        }
    }
    pub fn left(&self, now: u64) -> Duration {
        Duration::from_millis(self.ends.saturating_sub(now))
    }
    pub fn over(&self, now: u64) -> bool {
        now >= self.ends
    }
}

/// "1:02:03", "2:03": whole seconds.
pub fn clock_label(ms: u64) -> String {
    let s = ms / 1000;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stopwatch_counts_by_the_clock_it_is_given_across_an_hour_asleep() {
        let mut w = Stopwatch::default();
        assert!(w.is_clear() && w.elapsed_ms(5) == 0);
        w.toggle(1_000);
        // Nothing asks it for an hour.
        assert_eq!(w.elapsed_ms(3_601_000), 3_600_000);
        w.toggle(3_601_000);
        assert_eq!(w.elapsed_ms(9_000_000), 3_600_000, "stopped");
        w.toggle(9_000_000);
        assert_eq!(w.elapsed_ms(9_000_500), 3_600_500, "goes on");
        w.reset();
        assert!(w.is_clear());
    }

    #[test]
    fn laps_are_the_time_since_the_one_before_and_the_oldest_give_way() {
        let mut w = Stopwatch::default();
        w.lap(5);
        assert_eq!(w.laps().count(), 0, "not running");
        w.toggle(0);
        for at in [1_000, 3_000, 6_000] {
            w.lap(at);
        }
        assert_eq!(
            w.laps().collect::<Vec<_>>(),
            [(3, 3_000), (2, 2_000), (1, 1_000)]
        );
        for n in 0..200 {
            w.lap(7_000 + n * 1_000);
        }
        let laps: Vec<_> = w.laps().collect();
        assert_eq!((laps.len(), laps[0]), (LAPS, (203, 1_000)));
        assert_eq!(laps[LAPS - 1], (105, 1_000), "the oldest kept");
    }

    #[test]
    fn a_timer_ends_at_its_moment_and_takes_a_day_at_most() {
        let t = Timer::new(5, 1_000);
        assert_eq!(t.left(1_000), Duration::from_secs(300));
        assert!(!t.over(300_999) && t.over(301_000));
        assert_eq!(t.left(999_000), Duration::ZERO, "seen late, after a sleep");
        assert_eq!(Timer::new(u16::MAX, 0).left(0), Duration::from_secs(86_400));
        assert_eq!(Timer::new(0, 0).minutes, 1);
    }

    #[test]
    fn times_read_as_a_clock() {
        let read = [999, 62_000, 3_723_000, 86_400_000].map(clock_label);
        assert_eq!(read, ["0:00", "1:02", "1:02:03", "24:00:00"]);
    }
}
