//! Long titles: in Reborn's own look the focused row's and Now Playing's lines that are cut, in a
//! skin its texts with `scroll`. They slide through `ROUNDS` times and then stay cut. Frames are
//! drawn only while one slides; in a rest `Canvas::next_picture` says when the next slide begins.
use crate::{
    canvas::Canvas,
    text::{self, Face},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
    time::{Duration, Instant},
};

/// Pixels a second: two a frame at the calm rate.
const SPEED: f32 = 60.;
/// Seconds a title rests at its start before it slides.
const REST: f32 = 2.;
/// Pixels between a title's end and its start coming round again.
pub(crate) const GAP: f32 = 48.;
/// How often it slides through after it appeared.
const ROUNDS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shift {
    /// At its start, cut; the next slide begins after this many seconds, if one does.
    Rest(Option<f64>),
    Slide(f32),
}

/// A text that slides for as long as it shows; `until` when, if there is an end.
pub(crate) struct Endless {
    pub until: Option<Instant>,
}

/// The cut titles of the last frame. They move together, from the newest one's start, and a
/// shorter one waits for the longest.
#[derive(Default)]
struct Titles {
    frame: u64,
    /// Per title: when it appeared, the last frame it was in, and how far a round takes it.
    shown: HashMap<u64, (f64, u64, f32)>,
}

impl Titles {
    /// A frame begins: a title the last one did not show starts over when it comes back.
    fn frame(&mut self) {
        let last = self.frame;
        self.shown.retain(|_, (_, seen, _)| *seen == last);
        self.frame += 1;
    }

    /// `endless`: it slides for as long as it shows, or finishes the round that begins before
    /// this time.
    fn shift(&mut self, key: u64, travel: f32, endless: Option<f64>, now: f64) -> Shift {
        let title = self.shown.entry(key).or_insert((now, 0, travel));
        title.1 = self.frame;
        title.2 = travel;
        let (start, longest) = self
            .shown
            .values()
            .fold((0f64, 0f32), |(s, l), (since, _, t)| {
                (s.max(*since), l.max(*t))
            });
        let round = f64::from(REST + longest / SPEED);
        let gone = (now - start).max(0.);
        let done = (gone / round) as u32;
        let rounds = endless.map_or(ROUNDS, |end| ((end - start).max(0.) / round).ceil() as u32);
        if done >= rounds {
            return Shift::Rest(None);
        }
        let phase = gone - f64::from(done) * round;
        let rest = f64::from(REST);
        if phase < rest {
            return Shift::Rest(Some(rest - phase));
        }
        let slid = ((phase - rest) as f32 * SPEED).round();
        if slid < travel {
            Shift::Slide(slid)
        } else {
            let again = done + 1 < rounds;
            Shift::Rest(again.then_some(round - phase + rest))
        }
    }
}

thread_local! {
    static TITLES: RefCell<Titles> = RefCell::default();
    static START: Instant = Instant::now();
}

/// The screen is dark: every title begins again when it is lit.
pub(crate) fn forget() {
    TITLES.with(|t| t.borrow_mut().shown.clear());
}

/// A frame begins.
pub(crate) fn frame() {
    TITLES.with(|t| t.borrow_mut().frame());
}

#[cfg(test)]
thread_local! {
    static AHEAD: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
    static STANDS: Instant = Instant::now();
}

#[cfg(test)]
pub(crate) fn later(by: Duration) {
    AHEAD.set(AHEAD.get() + by);
}

/// Now; in a test it stands until the test moves it on.
pub(crate) fn now() -> Instant {
    #[cfg(test)]
    return STANDS.with(|at| *at) + AHEAD.get();
    #[cfg(not(test))]
    Instant::now()
}

impl Canvas {
    /// How far a cut text `width` wide has slid, its start coming round `GAP` after its end; `None`
    /// while it rests, cut. Nothing moves where titles do not (`titles_move`: Smooth Scrolling off,
    /// Battery Saver).
    pub(crate) fn slides(
        &mut self,
        key: impl Hash,
        width: f32,
        endless: Option<Endless>,
    ) -> Option<f32> {
        if !self.titles_move {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        let now = now();
        let since = |at: Instant| START.with(|s| at.duration_since(*s).as_secs_f64());
        let seconds = since(now);
        let endless = endless.map(|e| e.until.map_or(f64::INFINITY, since));
        let shift = TITLES.with(|t| {
            let mut titles = t.borrow_mut();
            titles.shift(h.finish(), width + GAP, endless, seconds)
        });
        match shift {
            Shift::Slide(by) => {
                self.animated = true;
                self.title_slides = true;
                return Some(by);
            }
            Shift::Rest(Some(wait)) => {
                // A millisecond later, so that rounding never finds it resting still.
                let at = now + Duration::from_secs_f64(wait + 0.001);
                self.next_picture = Some(self.next_picture.map_or(at, |n| n.min(at)));
            }
            Shift::Rest(None) => {}
        }
        None
    }

    /// `value` from `x`, cut to `max_width`; where titles move (`titles_move`) a cut one slides.
    pub(crate) fn title(
        &mut self,
        x: f32,
        baseline: f32,
        max_width: f32,
        value: &str,
        face: Face,
        color: u32,
    ) {
        let width = text::width(face, value);
        if width > max_width && max_width > 0. {
            let key = (value, x.to_bits(), baseline.to_bits());
            if let Some(by) = self.slides(key, width, None) {
                let start = self.draw.len();
                for left in [x - by, x - by + width + GAP] {
                    if left < x + max_width {
                        self.text(left, baseline, value, face, color);
                    }
                }
                self.clip_x(start, x, x + max_width);
                return;
            }
        }
        self.text(x, baseline, &text::fit(face, value, max_width), face, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        tests::{app, radios},
        AppModel, Screen, Ui,
    };
    use reborn_core::{Levels, PlaybackState};

    const LONG: &str = concat!(
        "Symphony No. 9 in D Minor, Op. 125 \"Choral\": IV. Finale. ",
        "Presto, Allegro assai, Andante maestoso"
    );

    #[test]
    fn an_endless_title_finishes_the_round_it_is_in_when_its_end_comes() {
        let mut t = Titles::default();
        // A round takes 12 seconds; the end comes in the second one.
        assert_eq!(t.shift(1, 600., Some(15.), 0.), Shift::Rest(Some(2.)));
        assert_eq!(t.shift(1, 600., Some(15.), 23.), Shift::Slide(540.));
        assert_eq!(t.shift(1, 600., Some(15.), 24.5), Shift::Rest(None));
        assert_eq!(t.shift(1, 600., Some(30.), 26.5), Shift::Slide(30.));
    }

    /// Draws as the main loop does, at most 29 frames a second for `seconds`; how many frames.
    fn frames(ui: &mut Ui, m: &AppModel, seconds: u32) -> u32 {
        let mut drawn = 0;
        ui.observe(m);
        // Nothing is drawn in the dark.
        if m.screen_off {
            return 0;
        }
        crate::screens::draw(ui, m, &m.library.tracks, true);
        for _ in 0..seconds * 29 {
            AHEAD.set(AHEAD.get() + Duration::from_secs_f64(1. / 29.));
            if ui.animating() {
                drawn += 1;
                crate::screens::draw(ui, m, &m.library.tracks, true);
            }
        }
        drawn
    }

    fn songs(title: &str) -> (Ui, AppModel) {
        let mut ui = radios();
        ui.ui_motion = true;
        let mut m = app(Screen::Tracks);
        for t in &mut m.library.tracks {
            t.title = title.into();
        }
        m.queue = m.library.tracks.clone();
        // Past Shuffle All and the like: a song.
        m.navigation.focus = 3;
        frames(&mut ui, &m, 2);
        AHEAD.set(AHEAD.get() + Duration::from_secs(120));
        // Another screen between, so that the titles begin again.
        let at = std::mem::replace(&mut m.screen, Screen::Home);
        frames(&mut ui, &m, 3);
        m.screen = at;
        (ui, m)
    }

    #[test]
    fn a_title_rests_slides_twice_and_stays() {
        let mut t = Titles::default();
        t.frame();
        assert_eq!(t.shift(1, 600., None, 10.), Shift::Rest(Some(2.)));
        // Not drawn while it rests, then drawn for another reason: it does not begin again.
        t.frame();
        assert_eq!(t.shift(1, 600., None, 11.5), Shift::Rest(Some(0.5)));
        t.frame();
        assert_eq!(t.shift(1, 600., None, 13.), Shift::Slide(60.));
        t.frame();
        assert_eq!(t.shift(1, 600., None, 22.5), Shift::Rest(Some(1.5)));
        t.frame();
        assert_eq!(t.shift(1, 600., None, 25.), Shift::Slide(60.));
        for now in [34.5, 300.] {
            t.frame();
            assert_eq!(t.shift(1, 600., None, now), Shift::Rest(None));
        }
        // Gone for a frame: it begins again.
        t.frame();
        t.frame();
        assert_eq!(t.shift(1, 600., None, 301.), Shift::Rest(Some(2.)));
    }

    #[test]
    fn titles_move_together_and_the_shorter_waits() {
        let mut t = Titles::default();
        t.frame();
        t.shift(1, 600., None, 0.);
        t.shift(2, 300., None, 0.);
        t.frame();
        assert_eq!(t.shift(1, 600., None, 4.), Shift::Slide(120.));
        assert_eq!(t.shift(2, 300., None, 4.), Shift::Slide(120.));
        t.frame();
        assert_eq!(t.shift(1, 600., None, 8.), Shift::Slide(360.));
        assert_eq!(t.shift(2, 300., None, 8.), Shift::Rest(Some(6.)));
    }

    #[test]
    fn a_title_stops_sliding_when_something_else_takes_the_screen() {
        let (ui, m) = songs(LONG);
        let draw = || drop(ui.draw(&m, &m.library.tracks, false));
        draw();
        AHEAD.set(AHEAD.get() + Duration::from_millis(2_300));
        draw();
        assert!(ui.titles_sliding() && ui.animating());
        // A running app's picture: drawn without the screen's own drawing.
        ui.nothing_moves_until(|| ());
        assert!(!ui.titles_sliding());
        assert!(!ui.skin_animated.get());
    }

    #[test]
    fn now_playings_second_line_begins_with_its_own_words_and_rests_there() {
        let lines = text::wrap_whole(Face::S25, LONG, 236., 2);
        assert_eq!(lines.len(), 2);
        assert_eq!(format!("{} {}", lines[0], lines[1]), LONG);
        let line = |seconds: f32| {
            AHEAD.set(AHEAD.get() + Duration::from_secs_f32(seconds));
            crate::titles::frame();
            let mut c = Canvas::new();
            c.titles_move = true;
            c.title(20., 60., 236., &lines[1], Face::S25, 0);
            (c.title_slides, c.draw)
        };
        let mut still = Canvas::new();
        let begins = text::fit(Face::S25, &lines[1], 236.);
        still.text(20., 60., &begins, Face::S25, 0);
        for seconds in [0., 1., 0.9] {
            let (slides, drawn) = line(seconds);
            assert!(!slides, "it rests for two seconds");
            assert_eq!(format!("{drawn:?}"), format!("{:?}", still.draw));
        }
        assert!(line(0.3).0);
    }

    #[test]
    fn a_row_draws_frames_only_while_its_title_slides() {
        let (mut ui, m) = songs("Short");
        assert_eq!(frames(&mut ui, &m, 60), 0, "nothing to show, nothing drawn");
        let (mut ui, mut m) = songs(LONG);
        let first = frames(&mut ui, &m, 60);
        // Two rounds of a title at most 1,000 pixels wide.
        assert!((200..1_200).contains(&first), "{first} frames");
        assert_eq!(frames(&mut ui, &m, 60), 0, "it stays after two rounds");
        m.screen_off = true;
        frames(&mut ui, &m, 1);
        m.screen_off = false;
        assert!(frames(&mut ui, &m, 60) > 200, "woken, it begins again");
    }

    #[test]
    fn the_battery_saver_keeps_titles_still() {
        let (mut ui, m) = songs(LONG);
        ui.ui_motion = false;
        assert_eq!(frames(&mut ui, &m, 60), 0);
    }

    #[test]
    fn now_playing_shows_the_whole_title_and_keeps_its_place() {
        let (mut ui, mut m) = songs(LONG);
        m.screen = Screen::NowPlaying;
        let widest = |quads: &[reborn_graphics::Quad]| {
            quads
                .iter()
                .filter(|q| {
                    q.tex != reborn_graphics::Tex::Solid
                        && q.x >= 222.
                        && (60. ..150.).contains(&q.y)
                })
                .map(|q| q.x + q.w)
                .fold(0f32, f32::max)
        };
        let still = crate::screens::draw(&ui, &m, &m.library.tracks, true);
        AHEAD.set(AHEAD.get() + Duration::from_secs(4));
        assert!(ui.animating() && !ui.titles_sliding());
        let moved = crate::screens::draw(&ui, &m, &m.library.tracks, true);
        assert_ne!(still, moved);
        assert!(ui.titles_sliding(), "the loop draws the next frame soon");
        assert!(widest(&moved) <= 459., "it leaves its column");
        assert!(frames(&mut ui, &m, 90) > 100);
        assert_eq!(frames(&mut ui, &m, 60), 0);
        assert!(!ui.titles_sliding());
    }

    /// Now Playing of a skin with one text, 120 pixels wide, that is too long for its box.
    fn in_a_skin(more: &str) -> (Ui, AppModel) {
        let text = "A title far too long to fit in a hundred and twenty pixels";
        let mut ui = crate::skin::tests::skinned(
            crate::skin::tests::compile_test(&format!(
                r##"{{"now_playing": [{{"type": "text", "x": 100, "y": 50, "w": 120, "h": 24,
                    "text": "{text}", "color": "#FF0000", {more}}}]}}"##
            ))
            .unwrap(),
        );
        ui.ui_motion = true;
        let mut m = app(Screen::NowPlaying);
        m.queue = m.library.tracks.clone();
        AHEAD.set(AHEAD.get() + Duration::from_secs(120));
        forget();
        (ui, m)
    }

    fn red(ui: &Ui, m: &AppModel) -> Vec<reborn_graphics::Quad> {
        ui.draw(m, &m.library.tracks, false)
            .into_iter()
            .filter(|q| q.color == 0xFF00_00FF)
            .collect()
    }

    #[test]
    fn a_skins_text_slides_twice_inside_its_box_and_stays_cut() {
        let (mut ui, mut m) = in_a_skin(r#""scroll": true"#);
        let cut = red(&ui, &m);
        assert!(!ui.titles_sliding(), "it rests first");
        AHEAD.set(AHEAD.get() + Duration::from_secs(3));
        let moved = red(&ui, &m);
        assert!(ui.titles_sliding());
        assert_ne!(format!("{cut:?}"), format!("{moved:?}"));
        let inside = |q: &reborn_graphics::Quad| q.x >= 100. && q.x + q.w <= 220.5;
        assert!(moved.iter().all(inside), "clipped to the box");
        assert!((200..1_200).contains(&frames(&mut ui, &m, 60)));
        assert_eq!(frames(&mut ui, &m, 60), 0, "it stays after two rounds");
        assert_eq!(format!("{:?}", red(&ui, &m)), format!("{cut:?}"));
        m.screen_off = true;
        frames(&mut ui, &m, 1);
        m.screen_off = false;
        assert!(frames(&mut ui, &m, 60) > 200, "lit again, it begins again");
    }

    #[test]
    fn a_skins_text_is_endless_only_by_name_and_never_without_motion() {
        let (mut ui, mut m) = in_a_skin(r#""scroll": "always""#);
        m.playback = PlaybackState::Playing;
        frames(&mut ui, &m, 120);
        assert!(frames(&mut ui, &m, 60) > 1_000, "it goes on");
        ui.ui_motion = false;
        ui.draw(&m, &m.library.tracks, false);
        assert_eq!(frames(&mut ui, &m, 60), 0, "Battery Saver");
        let (mut ui, m) = in_a_skin(r#""scroll": false"#);
        assert_eq!(frames(&mut ui, &m, 60), 0);
    }

    /// Plays with a loud spectrum, then pauses: frames in the first five seconds after the pause
    /// and in ten more once every title had its time.
    fn frames_paused(ui: &mut Ui, m: &mut AppModel) -> (u32, u32) {
        ui.ui_motion = true;
        AHEAD.set(AHEAD.get() + Duration::from_secs(120));
        forget();
        m.playback = PlaybackState::Playing;
        let mut loud = reborn_core::Spectrum::default();
        loud.bands.fill(0.9);
        ui.set_heard(Some(Levels::default()));
        ui.set_spectrum(Some(loud));
        frames(ui, m, 1);
        m.playback = PlaybackState::Paused;
        ui.set_heard(None);
        ui.set_spectrum(None);
        let first = frames(ui, m, 5);
        AHEAD.set(AHEAD.get() + Duration::from_secs(300));
        frames(ui, m, 1);
        (first, frames(ui, m, 10))
    }

    /// y2r-ro3o: every skin in the repository, a new one too, and Reborn's own look.
    #[test]
    fn paused_and_at_rest_no_skin_asks_for_a_frame() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let folders = ["skins", "docs/skin-example"].map(|f| std::fs::read_dir(base.join(f)));
        let mut looks: Vec<_> = folders
            .into_iter()
            .flat_map(|f| f.unwrap().map(|e| e.unwrap().path()))
            .filter(|dir| dir.join("skin.json").is_file())
            .map(Some)
            .collect();
        assert!(looks.len() >= 26);
        looks.push(None);
        for look in looks {
            let mut m = app(Screen::NowPlaying);
            for t in &mut m.queue {
                (t.title, t.artist, t.album) = (LONG.into(), LONG.into(), LONG.into());
            }
            let mut ui = look.as_deref().map_or_else(radios, |dir| {
                crate::skin::tests::skinned(crate::skin::tests::folder(dir))
            });
            let (_, rest) = frames_paused(&mut ui, &mut m);
            assert_eq!(rest, 0, "{look:?} draws while paused and at rest");
        }
    }

    /// The same for what a skin of somebody else may put on Now Playing without a condition.
    #[test]
    fn paused_and_at_rest_no_element_asks_for_a_frame() {
        let text = r#""type": "text", "x": 100, "y": 50, "w": 120, "h": 24, "text": "{title}""#;
        let art = r#""type": "art", "x": 10, "y": 90, "size": 100"#;
        let visual = r#""type": "visual", "x": 0, "y": 0, "w": 200, "h": 40, "color": "text""#;
        for element in [
            format!(r#"{text}, "scroll": "always""#),
            format!(r#"{art}, "pan": true"#),
            format!(r#"{art}, "spin": 33"#),
            visual.into(),
            format!(r#"{visual}, "style": "scope""#),
            r#""type": "bar", "x": 0, "y": 0, "w": 90, "h": 8, "value": "level", "fill": "bg""#
                .into(),
            r#""type": "image", "x": 0, "y": 0, "w": 8, "h": 8, "image": "bar", "frames": 2"#
                .into(),
        ] {
            let screens = format!(r#"{{"now_playing": [{{{element}}}]}}"#);
            let skin = crate::skin::tests::compile_test(&screens).unwrap();
            let mut ui = crate::skin::tests::skinned(skin);
            let mut m = app(Screen::NowPlaying);
            for t in &mut m.queue {
                t.title = LONG.into();
            }
            let (_, rest) = frames_paused(&mut ui, &mut m);
            assert_eq!(rest, 0, "{element}");
            m.playback = PlaybackState::Playing;
            ui.set_heard(Some(Levels::default()));
            assert!(frames(&mut ui, &m, 10) > 0, "playing, it moves: {element}");
            let (long, short) = (frames(&mut ui, &m, 200), frames(&mut ui, &m, 50));
            assert!(long > 3 * short, "and does not stop: {element}");
        }
    }

    #[test]
    fn a_skins_motion_rests_a_minute_after_the_pause_and_a_key_wakes_it() {
        let art = r#""type": "art", "x": 10, "y": 90, "size": 100, "pan": true"#;
        let strip = r#""type": "image", "x": 0, "y": 0, "w": 8, "h": 8, "image": "bar""#;
        let screens = format!(
            r#"{{"now_playing": [{{{art}}}, {{{strip}, "frames": 2}},
                {{"type": "text", "x": 100, "y": 50, "w": 120, "h": 24, "text": "{{title}}",
                  "scroll": "always"}}]}}"#
        );
        let mut ui =
            crate::skin::tests::skinned(crate::skin::tests::compile_test(&screens).unwrap());
        let mut m = app(Screen::NowPlaying);
        for t in &mut m.queue {
            t.title = LONG.into();
        }
        assert!(
            frames_paused(&mut ui, &mut m).0 > 20,
            "just paused, it still moves"
        );
        let picture = |ui: &Ui, m: &AppModel| format!("{:?}", ui.draw(m, &m.library.tracks, true));
        let stands = picture(&ui, &m);
        AHEAD.set(AHEAD.get() + Duration::from_secs(33));
        assert_eq!(
            picture(&ui, &m),
            stands,
            "drawn again it is the same picture"
        );
        ui.model_action(&mut m, crate::Action::WheelClockwise(1));
        let panned = |ui: &Ui, m: &AppModel| {
            let quads = ui.draw(m, &m.library.tracks, true);
            quads
                .iter()
                .find(|q| q.tex == reborn_graphics::Tex::Art)
                .unwrap()
                .src
        };
        // A busy computer draws late: the test's clock stands.
        std::thread::sleep(Duration::from_millis(20));
        let woken = panned(&ui, &m);
        assert!(
            stands.contains(&format!("{woken:?}")),
            "the cover goes on where it stood"
        );
        assert!(frames(&mut ui, &m, 50) > 1_000, "a key wakes it");
        AHEAD.set(AHEAD.get() + Duration::from_secs(60));
        frames(&mut ui, &m, 1);
        assert_eq!(frames(&mut ui, &m, 10), 0, "for a minute");
        m.screen_off = true;
        frames(&mut ui, &m, 1);
        m.screen_off = false;
        assert!(
            frames(&mut ui, &m, 10) > 100,
            "and so does lighting the screen"
        );
    }

    #[test]
    fn the_last_of_a_skins_lines_slides_and_the_first_stands() {
        let (ui, m) = in_a_skin(r#""scroll": true, "lines": 2, "line_height": 20"#);
        let rows = |quads: &[reborn_graphics::Quad]| {
            let (first, last): (Vec<_>, Vec<_>) = quads.iter().partition(|q| q.y < 60.);
            (format!("{first:?}"), format!("{last:?}"))
        };
        let (first, last) = rows(&red(&ui, &m));
        AHEAD.set(AHEAD.get() + Duration::from_secs(3));
        let (stands, slid) = rows(&red(&ui, &m));
        assert_eq!(first, stands);
        assert_ne!(last, slid);
    }
}
