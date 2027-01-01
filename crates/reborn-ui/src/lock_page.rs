//! The lock screen: while the player is locked, a short press of Power shows it for a few seconds,
//! on a lit screen every other button and the wheel too.
//! A skin that names its pages in a bar gets that bar, its fonts and its colours.
use crate::skin::{Align, Bx, El, FillMode, Level, Node, Paint, Seg, Skin, Var};
use crate::theme::{color, HEIGHT, WIDTH};
use crate::{canvas::Canvas, components, text::Face, *};
use reborn_core::NormalizedInput;

/// How long it stays up after a press of Power.
pub const SHOWN: Duration = Duration::from_secs(4);
pub(crate) const TITLE: &str = "Locked";
pub(crate) const HOW: &str = "Press Power three times to unlock";

impl Ui {
    pub fn show_lock_page(&mut self) {
        self.lock_page = Some(Instant::now() + SHOWN);
    }

    /// A new press or turn that the lock took shows the lock screen, unless it is up already or the
    /// screen is about to go dark again.
    pub fn lock_says(&mut self, input: NormalizedInput) -> bool {
        use NormalizedInput::*;
        let new = matches!(
            input,
            Press(_) | WheelClockwise(_) | WheelCounterClockwise(_)
        );
        let says = new && !self.lock_glance && !self.lock_page_shows();
        if says {
            self.show_lock_page();
        }
        says
    }

    /// The player woke locked: the lock screen, then dark again.
    pub fn show_lock_glance(&mut self) {
        self.show_lock_page();
        self.lock_glance = true;
    }

    /// Whether the look at the lock screen is over and the screen goes dark again. An alert that
    /// came meanwhile keeps it lit for the usual time.
    pub fn lock_glance_over(&mut self) -> bool {
        if !self.locked || self.timer_rings() {
            self.lock_glance = false;
        }
        let over = self.lock_glance && self.power_hold.is_none() && !self.lock_page_shows();
        self.lock_glance &= !over;
        over
    }

    /// What Power does to the lock: three short presses set and lift it, and while it is set one
    /// press shows it.
    pub(crate) fn lock_action(&mut self, m: &mut AppModel, action: Action) -> Option<Effect> {
        match action {
            Action::PowerTriple(_) if self.locked => {
                self.locked = false;
                self.lock_page = None;
                self.lock_glance = false;
                self.flash("Unlocked");
                Some(Effect::ScreenWake)
            }
            Action::PowerTriple(lit) => {
                if replacing_root(m) || m.platform.shutting_down.is_some() {
                    return Some(Effect::None);
                }
                self.close_quick_menu(m);
                self.locked = true;
                if !lit {
                    return Some(Effect::ScreenSleep);
                }
                self.show_lock_page();
                Some(Effect::ScreenWake)
            }
            Action::ScreenWake if self.locked && m.screen_off => {
                self.show_lock_glance();
                Some(Effect::ScreenWake)
            }
            Action::PowerShort if self.locked => {
                self.show_lock_page();
                Some(Effect::ScreenWake)
            }
            _ => None,
        }
    }

    /// The timer's alert goes over it.
    pub fn lock_page_shows(&self) -> bool {
        self.locked && !self.timer_rings() && self.lock_page.is_some_and(|t| t > Instant::now())
    }
}

/// The platform replaces the system; it owns the screen and the restart.
fn replacing_root(m: &AppModel) -> bool {
    matches!(
        m.platform.busy,
        Some(PlatformTask::UpdateApply | PlatformTask::UpdateRollback)
    )
}

pub(crate) fn draw(c: &mut Canvas, ui: &Ui, m: &AppModel) {
    c.rect(0., 0., WIDTH, HEIGHT, color::BG);
    components::status_bar(c, ui, m, "", false);
    padlock(c, color::TEXT);
    let x = WIDTH / 2.;
    c.text_mid_center(x, 252., TITLE, Face::S28, color::TEXT);
    c.text_mid_center(x, 292., HOW, Face::R17, color::MUTED);
    recording(c, ui, 326.);
}

/// A recording goes on under the lock: said on the page of every skin.
pub(crate) fn recording(c: &mut Canvas, ui: &Ui, y: f32) {
    if ui.memos.recording() {
        let half = crate::text::width(Face::S15, RECORDING) / 2.;
        c.disc(WIDTH / 2. - half - 4., y, 6., components::LIVE_RED);
        c.text_mid_center(WIDTH / 2. + 8., y, RECORDING, Face::S15, color::TEXT);
    }
}
pub(crate) const RECORDING: &str = "Recording";

/// The shackle, its opening, the body and the keyhole.
pub(crate) fn padlock(c: &mut Canvas, body: u32) {
    let x = WIDTH / 2.;
    c.rrect(x - 36., 74., 72., 96., 36., color::TEXT);
    c.rrect(x - 24., 86., 48., 84., 24., color::BG);
    c.rrect(x - 56., 128., 112., 88., 16., body);
    c.rrect(x - 9., 154., 18., 18., 9., color::BG);
    c.rect(x - 3., 166., 6., 24., color::BG);
}

/// The same of square blocks: `#` the shackle, `o` the body.
pub(crate) fn block_padlock(c: &mut Canvas) {
    const ROWS: [&str; 10] = [
        " ######## ",
        " ######## ",
        " ##    ## ",
        " ##    ## ",
        "oooooooooo",
        "oooo  oooo",
        "oooo  oooo",
        "oooo  oooo",
        "oooooooooo",
        "oooooooooo",
    ];
    const STEP: f32 = 15.;
    for (n, row) in ROWS.iter().enumerate() {
        for (k, block) in row.bytes().enumerate() {
            let tint = match block {
                b'#' => color::TEXT,
                b'o' => color::ACCENT,
                _ => continue,
            };
            let (x, y) = (WIDTH / 2. + (k as f32 - 5.) * STEP, 60. + n as f32 * STEP);
            c.rect(x + 1., y + 1., STEP - 2., STEP - 2., tint);
        }
    }
}

/// The lock screen in the skin's own bar and type, without the padlock; nothing for a skin whose
/// pages have no bar that names them.
pub(crate) fn in_skin(skin: &Skin) -> Option<Vec<Node>> {
    let pages = ["page", "list"].into_iter().filter_map(|k| skin.layout(k));
    let (page, mut nodes) = pages
        .map(|page| (page, bar(page, 0.)))
        .find(|(_, bar)| text_with(bar, Var::Screen).is_some())?;
    let title = text_with(&nodes, Var::Screen)?;
    let heading = text_with(page, Var::PageTitle);
    let body = text_with(page, Var::PageBody);
    let text = El::text_like(
        heading.unwrap_or(title),
        (skin, skin.palette.text),
        (TITLE, line(218., 44.)),
        Some(title),
    );
    let how = El::text_like(
        body.or(heading).unwrap_or(title),
        (skin, skin.palette.muted),
        (HOW, line(270., 28.)),
        None,
    );
    let node = |el| Node {
        when: None,
        el,
        turn: None,
    };
    nodes.extend([text, how].into_iter().flatten().map(node));
    Some(nodes)
}
fn line(y: f32, h: f32) -> Bx {
    let (x, w) = (12., WIDTH - 24.);
    Bx { x, y, w, h }
}

/// What a page has at its top, and what lies behind all of it.
fn bar(nodes: &[Node], down: f32) -> Vec<Node> {
    const BOTTOM: f32 = 62.;
    let kept = nodes.iter().filter_map(|node| {
        let el = match &node.el {
            El::Group { dx, dy, children } => El::Group {
                dx: *dx,
                dy: *dy,
                children: Some(bar(children, down + dy)).filter(|c| !c.is_empty())?,
            },
            el => {
                let (top, high, wide) = el.span()?;
                let behind = high >= HEIGHT - 2. && wide >= WIDTH - 2.;
                (behind || down + top + high <= BOTTOM).then(|| el.clone())?
            }
        };
        Some(Node { el, ..node.clone() })
    });
    kept.collect()
}

/// Whether blocks suit it: square covers, a progress bar of two pictures, one uncovering, and
/// nothing in its title bar shines or is a picture.
pub(crate) fn blocks(skin: &Skin, bar: &[Node]) -> bool {
    fn flat(nodes: &[Node]) -> bool {
        nodes.iter().all(|node| match &node.el {
            El::Group { children, .. } => flat(children),
            el => !matches!(el, El::Gradient { .. } | El::Picture { .. }),
        })
    }
    fn uncovers(nodes: &[Node]) -> bool {
        nodes.iter().any(|node| match &node.el {
            El::Group { children, .. } => uncovers(children),
            El::Bar {
                level: Level::Progress,
                fill_picture: Some(_),
                track_picture: Some(_),
                fill_mode,
                ..
            } => !matches!(fill_mode, FillMode::Stretch),
            _ => false,
        })
    }
    skin.square_covers && flat(bar) && skin.layout("now_playing").is_some_and(uncovers)
}

fn text_with(nodes: &[Node], what: Var) -> Option<&El> {
    nodes.iter().find_map(|node| match &node.el {
        El::Group { children, .. } => text_with(children, what),
        El::Text { text, .. } => text.contains(&Seg::Var(what)).then_some(&node.el),
        _ => None,
    })
}

impl El {
    /// Its top, height and width; nothing for what shows the page's content.
    fn span(&self) -> Option<(f32, f32, f32)> {
        match self {
            Self::Rect { b, .. }
            | Self::Gradient { b, .. }
            | Self::Picture { b, .. }
            | Self::Bar { b, .. } => Some((b.y, b.h, b.w)),
            Self::Text { b, line, lines, .. } => Some((b.y, b.h.max(line * *lines as f32), b.w)),
            Self::Icon { y, size, .. } => Some((*y, *size, *size)),
            Self::Indicators { y, look, .. } => Some((*y, look.size, 0.)),
            _ => None,
        }
    }
    /// `words` in the type of `like`, in the middle of a box; spaced and in the case of `spaced`.
    fn text_like(
        like: &Self,
        (skin, plain): (&Skin, u32),
        (words, b): (&str, Bx),
        spaced: Option<&Self>,
    ) -> Option<Self> {
        let mut el = like.clone();
        if let Self::Text {
            b: at,
            text,
            paint: own,
            align,
            lines,
            tracking,
            case,
            scroll,
            ..
        } = &mut el
        {
            (*at, *text, *align) = (b, vec![Seg::Lit(words.into())], Align::Center);
            (*lines, *scroll) = (1, Default::default());
            // Written for a panel or a bar it may not be seen on the plain background.
            let seen = |paint| match paint {
                Paint::Fixed(c) => c & 0xFF == 0xFF && skin::contrast(c, skin.bg()) >= 3.,
                Paint::Accent(_) => false,
            };
            if !seen(*own) {
                *own = Paint::Fixed(plain);
            }
            if let Some(Self::Text {
                tracking: t,
                case: how,
                ..
            }) = spaced
            {
                (*tracking, *case) = (*t, *how);
            }
        }
        Some(el)
    }
}
