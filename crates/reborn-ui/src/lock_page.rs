//! The lock screen: a short press of Power shows it for a few seconds while the player is locked.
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
    let x = WIDTH / 2.;
    // The shackle, its opening, the body and the keyhole.
    c.rrect(x - 36., 74., 72., 96., 36., color::TEXT);
    c.rrect(x - 24., 86., 48., 84., 24., color::BG);
    c.rrect(x - 56., 128., 112., 88., 16., color::TEXT);
    c.rrect(x - 9., 154., 18., 18., 9., color::BG);
    c.rect(x - 3., 166., 6., 24., color::BG);
    c.text_mid_center(x, 252., TITLE, Face::S28, color::TEXT);
    c.text_mid_center(x, 292., HOW, Face::R17, color::MUTED);
}
