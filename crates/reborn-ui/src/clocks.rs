//! The Stopwatch and Timer pages: Date & Time's screen with a filter of their own. The runtime
//! tells them the time each pass (`Clocks::now`).
use crate::{pages::Page, Alert, Item, RowKind, Ui};
use reborn_core::{
    stopwatch::{clock_label, Stopwatch, Timer, TIMER_MINUTES},
    AppModel, Effect, NormalizedInput, PhysicalControl, Screen,
};
use std::time::{Duration, Instant};

pub const STOPWATCH: &str = "stopwatch";
pub const TIMER: &str = "timer";
/// Steps of the wheel closer than this are one turn.
const SAME_TURN: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, Default)]
pub struct Clocks {
    pub stopwatch: Stopwatch,
    pub timer: Option<Timer>,
    /// Milliseconds of the clock that goes on during sleep.
    pub now: u64,
    /// The clock chip could not be set for the next alarm.
    pub unsure: bool,
    pub plugged: bool,
    /// Pressed to close the alert: the rest of that press does nothing.
    pub(crate) swallowed: Vec<PhysicalControl>,
    /// The last step of the turn that closed it.
    turned: Option<Instant>,
}

impl Clocks {
    /// The second a lit page shows; none when nothing on it moves.
    pub fn shown(&self, m: &AppModel) -> Option<u64> {
        if m.screen != Screen::DateTime {
            return None;
        }
        match m.navigation.filter.as_str() {
            STOPWATCH if self.stopwatch.running() => {
                Some(self.stopwatch.elapsed_ms(self.now) / 1000)
            }
            TIMER => self.timer.map(|t| seconds(&t, self.now)),
            _ => None,
        }
    }
    /// The timer that just ended, once.
    pub fn ended(&mut self) -> Option<Timer> {
        let timer = self.timer.filter(|t| t.over(self.now))?;
        self.timer = None;
        Some(timer)
    }
}

impl Ui {
    /// The timer's alert is up, from before the sound is freed until it is closed.
    pub fn timer_rings(&self) -> bool {
        matches!(self.alert, Some(Alert::TimerOver { .. })) || self.alarm_rings()
    }
    /// Over whatever the screen shows, an app too; no page changes.
    pub fn show_timer_over(&mut self, length: String) {
        self.alert = Some(Alert::TimerOver { length });
        self.alert_focus = 0;
    }
    pub fn close_timer_alert(&mut self, m: &AppModel) {
        if self.timer_rings() {
            self.dismiss_alert(m);
        }
    }
    /// A new press or a turn closes the alert, also while the buttons are locked, and does nothing
    /// else. What a press from before the alert still sends goes to whoever got that press.
    pub fn timer_takes(&mut self, m: &AppModel, input: NormalizedInput) -> bool {
        use NormalizedInput::*;
        let rings = self.timer_rings();
        let swallowed = &mut self.clocks.swallowed;
        match input {
            Press(button) => {
                swallowed.retain(|b| *b != button);
                if rings {
                    swallowed.push(button);
                    self.dismiss_alert(m);
                }
                rings
            }
            LongPress(button) | Repeat(button) => swallowed.contains(&button),
            Release(button) | Cancel(button) => {
                let before = swallowed.len();
                swallowed.retain(|b| *b != button);
                swallowed.len() < before
            }
            WheelClockwise(_) | WheelCounterClockwise(_) => {
                let now = Instant::now();
                let same = |at: Instant| now.duration_since(at) < SAME_TURN;
                let taken = rings || self.clocks.turned.is_some_and(same);
                self.clocks.turned = taken.then_some(now);
                self.close_timer_alert(m);
                taken
            }
        }
    }
}

pub(crate) const OVER_TITLE: &str = "Timer Ended";
pub(crate) fn over_body(length: &str) -> String {
    format!("It was set for {length}. Press any button.")
}

/// Whole seconds left, the one under way counted.
fn seconds(t: &Timer, now: u64) -> u64 {
    (t.left(now).as_millis() as u64).div_ceil(1000)
}

pub fn length_label(minutes: u16) -> String {
    crate::minutes_label(u64::from(minutes))
}

pub(crate) fn is_clock(filter: &str) -> bool {
    matches!(filter, STOPWATCH | TIMER)
}

pub(crate) fn title(filter: &str) -> &'static str {
    match filter {
        STOPWATCH => "Stopwatch",
        TIMER => "Timer",
        crate::date_time::BY_HAND => "Set by Hand",
        _ => "Date & Time",
    }
}

/// The two rows that open the pages, each with what it counts.
pub(crate) fn entries(ui: &Ui) -> [Item; 2] {
    let c = &ui.clocks;
    let watch = match c.stopwatch.is_clear() {
        true => String::new(),
        false => clock_label(c.stopwatch.elapsed_ms(c.now)),
    };
    let left = |t: Timer| format!("{} left", clock_label(seconds(&t, c.now) * 1000));
    let timer = c.timer.map(left).unwrap_or_default();
    [("Stopwatch", STOPWATCH, watch), ("Timer", TIMER, timer)]
        .map(|(label, key, value)| Item::new(label, key).with_secondary(value))
        .map(|row| row.with_kind(RowKind::Chevron))
}

pub(crate) fn page(ui: &Ui, filter: &str) -> Page {
    let c = &ui.clocks;
    if filter == TIMER {
        return timer_page(c);
    }
    let w = &c.stopwatch;
    let time = clock_label(w.elapsed_ms(c.now));
    let label = match (w.running(), w.is_clear()) {
        (true, _) => "Stop",
        (_, true) => "Start",
        _ => "Continue",
    };
    let mut rows = vec![Item::new(label, "stopwatch_toggle").with_secondary(time)];
    if w.running() {
        rows.push(Item::new("Lap", "stopwatch_lap"));
    } else if !w.is_clear() {
        rows.push(Item::new("Reset", "stopwatch_reset"));
    }
    rows.extend(w.laps().map(|(n, ms)| {
        Item::new(format!("Lap {n}"), format!("stopwatch_lap:{n}")).with_secondary(clock_label(ms))
    }));
    Page::rows(rows)
}

fn timer_page(c: &Clocks) -> Page {
    let mut page = match c.timer {
        Some(t) => {
            let left = clock_label(seconds(&t, c.now) * 1000);
            Page::rows(vec![
                Item::new("Stop Timer", "timer_stop").with_secondary(left)
            ])
        }
        None => Page::rows(
            TIMER_MINUTES
                .iter()
                .map(|&n| Item::new(length_label(n), format!("timer_set:{n}")))
                .collect(),
        ),
    };
    page.status = Some("The player stays awake while a timer runs. A restart ends it.".into());
    page
}

/// Select on a row of either page.
pub(crate) fn select(ui: &mut Ui, m: &mut AppModel, key: &str) -> Option<Effect> {
    let c = &mut ui.clocks;
    match key {
        "stopwatch_toggle" => c.stopwatch.toggle(c.now),
        "stopwatch_lap" => c.stopwatch.lap(c.now),
        "stopwatch_reset" => {
            c.stopwatch.reset();
            m.navigation.focus = 0;
        }
        "timer_stop" => c.timer = None,
        _ if key.starts_with("stopwatch_lap:") => {}
        _ => {
            let minutes = key.strip_prefix("timer_set:")?.parse().ok()?;
            c.timer = Some(Timer::new(minutes, c.now));
            (m.navigation.focus, m.navigation.scroll) = (0, 0);
        }
    }
    Some(Effect::None)
}
