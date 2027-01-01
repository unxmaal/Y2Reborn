//! Drawing a frame: the screen slide and the visible rows.
use crate::*;

/// How far a slide or a morph has come, eased out: 0 to 1.
fn progress(s: &Slide, now: Instant) -> f32 {
    let length = if s.morph.is_some() {
        morph::MORPH_S
    } else {
        SLIDE_S
    };
    motion::ease_out(now.saturating_duration_since(s.started).as_secs_f32() / length)
}

impl Ui {
    pub fn draw(&self, m: &AppModel, tracks: &[Track], has_art: bool) -> Vec<Quad> {
        self.motion.begin_frame();
        self.spinner_drawn.set(false);
        self.parts.take();
        glyph_cache::begin_frame();
        let mut frame = self.nothing_moves_until(|| screens::draw(self, m, tracks, has_art));
        self.flow.borrow_mut().end_frame();
        // Each screen is recoloured before the slide keeps it, so a slide into or out of a film
        // recolours only the other screen.
        if self.light && self.skin.is_none() && !screens::own_colours(m) {
            crate::light::apply(&mut frame);
        }
        let frame = if self.ui_motion {
            self.slide_screens(m, frame)
        } else {
            frame
        };
        let mut frame = frame;
        crate::app_drawer::draw_launch(self, m, &mut frame);
        glyph_cache::end_frame(&frame);
        frame
    }

    /// What moved on the last screen is forgotten before any way of drawing the next one, one
    /// that leaves early too: a flag left standing keeps the main loop drawing.
    pub(crate) fn nothing_moves_until<T>(&self, draw: impl FnOnce() -> T) -> T {
        self.spinner_drawn.set(false);
        self.skin_animated.set(false);
        self.skin_visual.set(false);
        self.title_slides.set(false);
        self.skin_next_picture.set(None);
        self.photos.not_drawn();
        draw()
    }

    /// A new screen slides in from the right over the last one (Back: the
    /// last one slides out to the right), 200 ms, eased out. Home and Now
    /// Playing morph into each other instead.
    pub(crate) fn slide_screens(&self, m: &AppModel, frame: Vec<Quad>) -> Vec<Quad> {
        let now = Instant::now();
        let here = (
            m.screen,
            m.navigation.filter.clone(),
            m.navigation.history.len(),
        );
        let parts = self.parts.take();
        {
            let mut seen = self.seen.borrow_mut();
            // The buffer the last frame was kept in, for this one unless a slide takes it: a
            // frame is kept on every redraw and the screen changes only now and then.
            let mut kept = Vec::new();
            if let Some((screen, filter, depth, old, old_parts)) = seen.take() {
                // Typing changes the search page's text, not the page; a
                // section shown alone (See All) is a page of its own.
                let section = |f: &str| catalog::search_parts(f).1;
                let moved = screen != here.0
                    || (filter != here.1 && screen != Screen::Search)
                    || (screen == Screen::Search && section(&filter) != section(&here.1));
                // Cover Flow's cover flight is its own transition; a cover turns in its place.
                let turns = cover_turn::turns(m)
                    && matches!(
                        (screen, m.screen),
                        (Screen::Albums, Screen::Album) | (Screen::Album, Screen::Albums)
                    );
                let moved = moved && !turns;
                if moved && !m.screen_off && self.transition.get().is_none() && !old.is_empty() {
                    let to_playing = here.0 == Screen::NowPlaying;
                    let between = [screen, here.0] == [Screen::Home, Screen::NowPlaying]
                        || [screen, here.0] == [Screen::NowPlaying, Screen::Home];
                    let morph =
                        (between && old_parts.complete() && parts.complete()).then_some(Morph {
                            old: old_parts,
                            to_playing,
                        });
                    let mut slide = self.slide.borrow_mut();
                    let mut started = now;
                    // Turned back half way: go on from where the elements are.
                    if let Some(s) = slide.as_ref().filter(|s| {
                        morph.is_some()
                            && s.morph.as_ref().is_some_and(|m| m.to_playing != to_playing)
                    }) {
                        let back = 1. - progress(s, now).cbrt();
                        started -= Duration::from_secs_f32(back * morph::MORPH_S);
                    }
                    *slide = Some(Slide {
                        started,
                        push: here.2 >= depth,
                        old,
                        morph,
                    });
                } else {
                    kept = old;
                }
            }
            kept.clone_from(&frame);
            *seen = Some((here.0, here.1, here.2, kept, parts.clone()));
        }
        let mut slide = self.slide.borrow_mut();
        let Some(s) = slide.as_ref() else {
            return frame;
        };
        let p = progress(s, now);
        // A sheet opened on the way: there is nothing to travel to.
        let lost = s.morph.is_some() && !parts.complete();
        if p >= 1. || m.screen_off || lost {
            *slide = None;
            return frame;
        }
        let mut old = s.old.clone();
        for q in &mut old {
            q.focus_target = false;
        }
        let mut new = frame;
        if let Some(morphing) = &s.morph {
            let (from, to) = ((&old[..], &morphing.old), (&new[..], &parts));
            let light = self.light && self.skin.is_none();
            return if morphing.to_playing {
                morph::morph(from, to, p, true, light)
            } else {
                morph::morph(to, from, 1. - p, false, light)
            };
        }
        let w = theme::WIDTH;
        let mut out = Vec::with_capacity(old.len() + new.len());
        if s.push {
            motion::shift(&mut old, -w * 0.3 * p);
            motion::shift(&mut new, w * (1. - p));
            out.extend(old);
            out.extend(new);
        } else {
            motion::shift(&mut new, -w * 0.3 * (1. - p));
            motion::shift(&mut old, w * p);
            out.extend(new);
            out.extend(old);
        }
        out
    }

    /// The skin's layout this screen is drawn with; `None` when Reborn draws it.
    pub fn skin_layout_name(&self, m: &AppModel, tracks: &[Track]) -> Option<&'static str> {
        let skin = self.skin.as_deref()?;
        screens::skin_layout(skin, self, m, tracks).map(|(key, _, _)| key)
    }

    /// List rows one screen shows: the skin's list, else Reborn's own.
    pub(crate) fn visible_count(&self, m: &AppModel, tracks: &[Track]) -> usize {
        self.skin
            .as_deref()
            .and_then(|skin| screens::skin_rows(skin, self, m, tracks))
            .unwrap_or_else(|| screens::visible_rows(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_that_leaves_early_forgets_what_moved_before_it() {
        let ui = Ui::default();
        ui.skin_animated.set(true);
        ui.skin_visual.set(true);
        ui.title_slides.set(true);
        ui.skin_next_picture.set(Some(Instant::now()));
        assert!(ui.animating() && ui.shows_spectrum());
        ui.nothing_moves_until(|| ());
        assert!(!ui.animating(), "nothing moves, so nothing is drawn again");
        assert!(!ui.shows_spectrum());
        assert!(!ui.titles_sliding(), "no title is on the screen");
        // What the drawing itself sets stays.
        ui.nothing_moves_until(|| ui.skin_animated.set(true));
        assert!(ui.animating());
    }
}
