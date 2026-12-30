//! Said once at a start that finds Internal Storage full or read-only (y2r-w9fx).
use crate::{Alert, Ui};
use reborn_core::AppModel;

pub(crate) fn copy(read_only: bool) -> (&'static str, &'static str) {
    match read_only {
        true => (
            "Internal Storage Is Locked",
            "Music plays, but nothing new is saved: no stars, no settings, not your place. Turn \
             the player off and on again. If this message comes back, copy your files to a \
             computer.",
        ),
        false => (
            "Internal Storage Is Full",
            "Music plays, but nothing new is saved: no stars, no settings, not your place. Delete \
             some songs or files from it, and saving goes on by itself.",
        ),
    }
}

impl Ui {
    /// Whether it is said now: on Home with nothing over it.
    pub fn say_not_saved(&mut self, m: &AppModel, read_only: bool) -> bool {
        if !self.home_is_free(m) {
            return false;
        }
        self.alert = Some(Alert::NotSaved { read_only });
        self.alert_focus = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{app, drawn_text, radios};
    use reborn_core::Screen;

    #[test]
    fn a_start_that_cannot_save_says_so_on_home_and_ok_closes_it() {
        for (read_only, title) in [(true, "Is Locked"), (false, "Is Full")] {
            let mut ui = radios();
            let mut m = app(Screen::Albums);
            assert!(!ui.say_not_saved(&m, read_only), "only on Home");
            m.screen = Screen::Home;
            assert!(ui.say_not_saved(&m, read_only));
            let text = drawn_text(&ui.draw(&m, &m.library.tracks, false));
            for part in [title, "nothing new is saved", "OK"] {
                assert!(text.contains(part), "{part}: {text}");
            }
            assert!(!ui.offer_feel(&m), "one at a time");
            ui.model_action(&mut m, reborn_core::Action::Select);
            assert_eq!(ui.alert, None);
        }
    }
}
