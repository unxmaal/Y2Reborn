//! Voice Memos: the list, a recording under way, and one memo playing.
use crate::{
    canvas::{Canvas, Icon},
    components::{self, SheetRow},
    text::Face,
    theme::{color, HEIGHT, WIDTH},
    Ui,
};
use reborn_core::{Action, AppModel, Effect, MemoRequest, Screen};

const ROW_H: f32 = 48.;
const ROWS: usize = 6;
/// Bars of the level on the page, one each 100 ms.
pub const BARS: usize = 56;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memo {
    pub name: String,
    pub detail: String,
    pub ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    List,
    /// `levels`: 0 to 1, the newest last.
    Recording {
        ms: u64,
        levels: Vec<f32>,
        paused: bool,
    },
    Playing {
        memo: usize,
        ms: u64,
        levels: Vec<f32>,
        paused: bool,
    },
    /// The question before a memo is deleted.
    Delete { memo: usize },
}

#[derive(Clone, Debug, Default)]
pub struct Memos {
    pub list: Vec<Memo>,
    pub state: State,
    /// The row, or the button under the picture.
    pub focus: usize,
    /// Minutes that still fit, and where.
    pub room: u64,
    pub place: String,
}

impl Memos {
    pub fn recording(&self) -> bool {
        matches!(self.state, State::Recording { .. })
    }
    /// The list changed under the focus or the question.
    pub fn settle(&mut self) {
        match self.state {
            State::List => self.focus = self.focus.min(self.list.len()),
            State::Delete { memo } if memo >= self.list.len() => {
                (self.state, self.focus) = (State::List, 0);
            }
            _ => {}
        }
    }
    /// The rows changed: the question and the memo that plays go with theirs.
    pub fn follow(&mut self, to: impl Fn(usize) -> usize) {
        if let State::Delete { memo } | State::Playing { memo, .. } = &mut self.state {
            *memo = to(*memo);
        }
    }
    fn turn(&mut self, by: i32) {
        let last = match self.state {
            State::List => self.list.len(),
            _ => 1,
        };
        self.focus = self.focus.saturating_add_signed(by as isize).min(last);
    }
    fn ask(&mut self, memo: usize) {
        (self.state, self.focus) = (State::Delete { memo }, 0);
    }
}

impl Ui {
    /// Everything but Power and the volume is the page's own; a recording ends only by its
    /// buttons, by Back or by Home.
    pub(crate) fn memos_action(&mut self, m: &AppModel, action: Action) -> Option<Effect> {
        let covered = self.locked || self.alert.is_some() || self.timer_rings();
        if m.screen != Screen::VoiceMemos
            || m.screen_off
            || covered
            || m.navigation.modal.is_some()
            || m.platform.shutting_down.is_some()
        {
            return None;
        }
        let v = &mut self.memos;
        match action {
            Action::WheelClockwise(n) => v.turn(i32::from(n.max(1))),
            Action::WheelCounterClockwise(n) => v.turn(-i32::from(n.max(1))),
            Action::NavigateDown | Action::NavigateRight => v.turn(1),
            Action::NavigateUp | Action::NavigateLeft => v.turn(-1),
            _ => return self.memos_button(action),
        }
        Some(Effect::None)
    }

    fn memos_button(&mut self, action: Action) -> Option<Effect> {
        use MemoRequest::*;
        let v = &mut self.memos;
        let (first, ask) = (v.focus == 0, |request| Some(Effect::Memo(request)));
        match (&v.state, action) {
            (State::List, Action::Select) => match v.focus {
                0 => ask(Record),
                n => ask(Play(n - 1)),
            },
            (State::List, Action::ContextMenu) if v.focus > 0 => {
                v.ask(v.focus - 1);
                Some(Effect::None)
            }
            (State::List, _) => None,
            (State::Recording { .. }, Action::Select) => ask(if first { Pause } else { Stop }),
            (State::Playing { .. }, Action::Select) if first => ask(Pause),
            (State::Playing { memo, .. }, Action::Select) => {
                v.ask(*memo);
                ask(Stop)
            }
            (State::Recording { .. } | State::Playing { .. }, Action::PlayPause) => ask(Pause),
            (State::Recording { .. } | State::Playing { .. }, Action::Back) => ask(Stop),
            (State::Playing { .. }, Action::NextTrack | Action::SeekForward) => ask(Skip(1)),
            (State::Playing { .. }, Action::PreviousTrack | Action::SeekBackward) => ask(Skip(-1)),
            (State::Delete { memo }, Action::Select | Action::Back) => {
                let memo = *memo;
                let gone = !first && action == Action::Select;
                (v.state, v.focus) = (State::List, if gone { memo } else { memo + 1 });
                match gone {
                    true => ask(Delete(memo)),
                    false => Some(Effect::None),
                }
            }
            (
                _,
                Action::Home
                | Action::VolumeUp
                | Action::VolumeDown
                | Action::ScreenWake
                | Action::ScreenSleep
                | Action::PowerShort
                | Action::PowerTriple(_)
                | Action::PowerHold
                | Action::PowerHoldCancel,
            ) => None,
            _ => Some(Effect::None),
        }
    }
}

pub(crate) fn draw(c: &mut Canvas, ui: &Ui, m: &AppModel) {
    let v = &ui.memos;
    components::status_bar(c, ui, m, "Voice Memos", true);
    let focus = v.focus;
    match &v.state {
        State::List => list(c, v, focus, true, ui.accent()),
        State::Recording { ms, levels, paused } => recording(c, v, *ms, levels, *paused, focus),
        State::Playing {
            memo,
            ms,
            levels,
            paused,
        } => {
            if let Some(memo) = v.list.get(*memo) {
                playing(c, memo, *ms, levels, *paused, focus, ui.accent());
            }
        }
        State::Delete { memo } => {
            list(c, v, memo + 1, false, ui.accent());
            let name = v.list.get(*memo).map_or("", |m| m.name.as_str());
            let body = format!("{name} will be gone for good.");
            let rows = ["Keep", "Delete"].map(|label| crate::Item::new(label, ""));
            let rows: Vec<_> = rows.iter().map(SheetRow::from_item).collect();
            components::dialog(c, "Delete This Memo?", &body, &rows, focus, true);
        }
    }
}

fn room(minutes: u64) -> String {
    match minutes {
        0..=59 => format!("{minutes} min"),
        60..=5_999 => format!("{} h", minutes / 60),
        _ => "over 100 h".into(),
    }
}

fn list(c: &mut Canvas, v: &Memos, focus: usize, lit: bool, accent: u32) {
    let total = v.list.len() + 1;
    let focus = focus.min(total - 1);
    let first = (focus + 1).saturating_sub(ROWS);
    for (at, i) in (first..total).take(ROWS).enumerate() {
        let (y, selected) = (44. + at as f32 * ROW_H, lit && i == focus);
        let mid = y + ROW_H / 2.;
        if selected {
            components::focus_row(c, 12., y + 2., WIDTH - 28., ROW_H - 4.);
        }
        let face = if selected { Face::S15 } else { Face::R15 };
        let (label, detail) = match i.checked_sub(1).map(|n| &v.list[n]) {
            None => {
                c.ring(39., mid, 15., 2., color::MUTED);
                c.disc(39., mid, 10., components::LIVE_RED);
                let left = format!("Room for {} on {}", room(v.room), v.place);
                ("New Recording", left)
            }
            Some(memo) => {
                components::icon_tile(c, 22., mid - 17., 34., 10., color::MUTED, Icon::Play, 18.);
                let time = components::time(memo.ms);
                c.text_mid_right(WIDTH - 32., mid, &time, Face::R13, color::MUTED);
                (memo.name.as_str(), memo.detail.clone())
            }
        };
        c.text_mid(70., mid - 7., 290., label, face, color::TEXT);
        c.text_mid(70., mid + 10., 320., &detail, Face::R11, color::MUTED);
    }
    if total > ROWS {
        components::scroll_rail(c, 46., HEIGHT - 60., first, total, ROWS, accent);
    }
}

/// The level as bars around a middle line; those from `lit` on are `late`.
fn bars(c: &mut Canvas, levels: &[f32], mid: f32, lit: usize, early: u32, late: u32) {
    let step = (WIDTH - 60.) / BARS as f32;
    let from = levels.len().saturating_sub(BARS);
    let start = BARS - (levels.len() - from);
    for (i, level) in levels[from..].iter().enumerate() {
        let h = (level.clamp(0., 1.) * 84.).max(4.).round();
        let x = 30. + (start + i) as f32 * step;
        let ink = if start + i < lit { early } else { late };
        c.rrect(x.round(), mid - h / 2., 4., h, 2., ink);
    }
}

fn buttons(c: &mut Canvas, labels: [&str; 2], focus: usize) {
    for (i, label) in labels.into_iter().enumerate() {
        let x = WIDTH / 2. - 156. + i as f32 * 162.;
        components::button(c, x, 278., 150., 36., label, Face::S15, focus.min(1) == i);
    }
}

fn recording(c: &mut Canvas, v: &Memos, ms: u64, levels: &[f32], paused: bool, focus: usize) {
    let (mark, word, says) = if paused {
        (color::DIM, "Paused", "The microphone is off.".to_owned())
    } else {
        let left = format!("Room for {} on {}", room(v.room), v.place);
        (components::LIVE_RED, "Recording", left)
    };
    let half = crate::text::width(Face::S15, word) / 2.;
    c.disc(WIDTH / 2. - half - 4., 66., 6., mark);
    c.text_mid_center(WIDTH / 2. + 8., 66., word, Face::S15, color::TEXT);
    let time = components::time(ms);
    c.text_mid_center(WIDTH / 2., 108., &time, Face::L44, color::TEXT);
    let ink = if paused {
        color::DIM
    } else {
        components::LIVE_RED
    };
    c.rect(30., 191., WIDTH - 60., 1., color::GLASS);
    bars(c, levels, 191., 0, ink, ink);
    c.text_mid_center(WIDTH / 2., 254., &says, Face::R13, color::MUTED);
    let first = if paused { "Continue" } else { "Pause" };
    buttons(c, [first, "Stop and Save"], focus);
    let hint = if paused {
        "Back stops and saves."
    } else {
        "The screen may go dark; recording goes on. Back stops and saves."
    };
    c.text_mid_center(WIDTH / 2., 336., hint, Face::R11, color::DIM);
}

fn playing(
    c: &mut Canvas,
    memo: &Memo,
    ms: u64,
    levels: &[f32],
    paused: bool,
    focus: usize,
    accent: u32,
) {
    let mid = WIDTH / 2.;
    c.text_mid_center(mid, 72., &memo.name, Face::S20, color::TEXT);
    c.text_mid_center(mid, 98., &memo.detail, Face::R13, color::MUTED);
    let done = (components::progress(ms, memo.ms) * BARS as f32) as usize;
    bars(c, levels, 170., done, accent, color::TRACK);
    components::slider(
        c,
        30.,
        234.,
        WIDTH - 60.,
        components::progress(ms, memo.ms),
        accent,
        true,
    );
    c.text_mid(
        30.,
        254.,
        100.,
        &components::time(ms),
        Face::R13,
        color::MUTED,
    );
    let left = format!("-{}", components::time(memo.ms.saturating_sub(ms)));
    c.text_mid_right(WIDTH - 30., 254., &left, Face::R13, color::MUTED);
    buttons(c, [if paused { "Play" } else { "Pause" }, "Delete…"], focus);
    let hint = "Turn to choose. Previous and Next move 10 seconds.";
    c.text_mid_center(mid, 336., hint, Face::R11, color::DIM);
}

#[cfg(test)]
#[path = "voice_memos_tests.rs"]
mod tests;
