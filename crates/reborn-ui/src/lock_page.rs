//! The lock screen: a short press of Power shows it for a few seconds while the player is locked.
//! A skin that names its pages in a bar gets that bar, its fonts and its colours.
use crate::skin::{Align, Bx, El, Node, Paint, Seg, Skin, Var};
use crate::theme::{color, HEIGHT, WIDTH};
use crate::{canvas::Canvas, components, text::Face, *};

/// How long it stays up after a press of Power.
pub const SHOWN: Duration = Duration::from_secs(4);
pub(crate) const TITLE: &str = "Locked";
pub(crate) const HOW: &str = "Press Power three times to unlock";

impl Ui {
    pub fn show_lock_page(&mut self) {
        self.lock_page = Some(Instant::now() + SHOWN);
    }

    /// The timer's alert goes over it.
    pub fn lock_page_shows(&self) -> bool {
        self.locked && !self.timer_rings() && self.lock_page.is_some_and(|t| t > Instant::now())
    }
}

pub(crate) fn draw(c: &mut Canvas, ui: &Ui, m: &AppModel) {
    c.rect(0., 0., WIDTH, HEIGHT, color::BG);
    components::status_bar(c, ui, m, "", false);
    padlock(c, color::TEXT);
    let x = WIDTH / 2.;
    c.text_mid_center(x, 252., TITLE, Face::S28, color::TEXT);
    c.text_mid_center(x, 292., HOW, Face::R17, color::MUTED);
}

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

/// Whether blocks suit it: square covers, and nothing in its bar shines or is a picture.
pub(crate) fn blocks(skin: &Skin, bar: &[Node]) -> bool {
    fn flat(nodes: &[Node]) -> bool {
        nodes.iter().all(|node| match &node.el {
            El::Group { children, .. } => flat(children),
            el => !matches!(el, El::Gradient { .. } | El::Picture { .. }),
        })
    }
    skin.square_covers && flat(bar)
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
