//! Who has the sound: the player (music, stations and films are one stream) or one guest.
use reborn_core::{AudioOutput, HpLevel};
use std::time::Instant;

/// Why a guest must be silent until its next key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Unplugged,
    HeadphonesLost,
    SleepTimer,
}

/// Something with a sound output of its own. All but `release` return at once (`quiet`
/// may take 100 ms to close its device); none may enter or leave from inside a call.
pub trait Guest {
    /// The player's output is closed, or why it is not: then the guest is out again.
    fn admitted(&mut self, closed: Result<(), String>);
    /// What the listener reads on Play while the guest has the sound.
    fn refusal(&self) -> String;
    fn sounding(&self, now: Instant) -> bool;
    fn last_sounded(&self) -> Option<Instant>;
    /// Silent until the next key, also when nothing sounds now. True: the listener is told.
    fn quiet(&mut self, why: Quiet) -> bool;
    /// Open again on the player's output as it is now; a quiet guest stays quiet.
    fn output_changed(&mut self);
    /// As `quiet`, with the device closed on return; as the player's own output, at most 2 s.
    fn release(&mut self) -> Result<(), String>;
}

/// What the main loop does next for a guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Admit,
    End,
}

/// What a guest's sound was opened for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub output: AudioOutput,
    pub speaker: bool,
    /// Of the jack only.
    pub level: Option<HpLevel>,
    /// Of Bluetooth only; none while it is not known.
    pub transport: Option<u64>,
}

/// Music that a guest interrupted, as it was left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupted {
    pub paused_at: Option<Instant>,
    pub speaker: bool,
}

struct Stay {
    guest: Box<dyn Guest>,
    next: Option<Step>,
    music: Option<Interrupted>,
    route: Option<Route>,
    /// The output was switched since the last look, not lost.
    switched: bool,
}

#[derive(Default)]
pub struct Sound {
    stay: Option<Stay>,
    /// Asked for the sound while the one before it was leaving.
    after: Option<Stay>,
}

impl Sound {
    /// Ask for the sound: the player is refused from now on, `admitted` follows in the next pass.
    pub fn enter(&mut self, guest: Box<dyn Guest>) -> Result<(), String> {
        let new = Stay {
            guest,
            next: Some(Step::Admit),
            music: None,
            route: None,
            switched: false,
        };
        match (&self.stay, &self.after) {
            (None, _) => self.stay = Some(new),
            (Some(stay), None) if stay.next == Some(Step::End) => self.after = Some(new),
            (Some(stay), None) | (_, Some(stay)) => return Err(stay.guest.refusal()),
        }
        Ok(())
    }
    /// `resume`: music it interrupted may go on, if the guest never sounded.
    /// One not admitted yet is out at once and hears nothing more. Once for each `enter`.
    pub fn leave(&mut self, resume: bool) {
        if self.after.take().is_some() {
            return;
        }
        if !resume {
            self.forget_music();
        }
        match &mut self.stay {
            Some(stay) if stay.next != Some(Step::Admit) => stay.next = Some(Step::End),
            stay => *stay = None,
        }
    }
    pub fn taken(&self) -> bool {
        self.stay.is_some()
    }
    pub fn refusal(&self) -> Option<String> {
        self.stay.as_ref().map(|stay| stay.guest.refusal())
    }
    pub fn sounding(&self, now: Instant) -> bool {
        self.stay
            .as_ref()
            .is_some_and(|stay| stay.guest.sounding(now))
    }
    pub fn last_sounded(&self) -> Option<Instant> {
        self.stay.as_ref()?.guest.last_sounded()
    }
    pub fn next(&self) -> Option<Step> {
        self.stay.as_ref()?.next
    }
    /// The player's output closed, or did not: then the guest is out and music stays paused.
    pub fn admit(&mut self, closed: Result<(), String>, music: Option<Interrupted>) {
        let Some(stay) = &mut self.stay else { return };
        let refused = closed.is_err();
        stay.next = None;
        stay.music = music;
        stay.guest.admitted(closed);
        if refused {
            self.stay = None;
        }
    }
    /// The guest is out, and the one that asked meanwhile is next; the music that may go on.
    pub fn end(&mut self) -> (Result<(), String>, Option<Interrupted>) {
        let after = self.after.take();
        let Some(mut stay) = std::mem::replace(&mut self.stay, after) else {
            return (Ok(()), None);
        };
        let music = stay.music.filter(|_| stay.guest.last_sounded().is_none());
        (stay.guest.release(), music)
    }
    fn forget_music(&mut self) {
        if let Some(stay) = &mut self.stay {
            stay.music = None;
        }
    }
    pub fn quiet(&mut self, why: Quiet) -> bool {
        self.forget_music();
        self.stay.as_mut().is_some_and(|stay| {
            // What it had open is closed: the next output is no change.
            stay.route = None;
            stay.guest.quiet(why)
        })
    }
    pub fn release(&mut self) -> Result<(), String> {
        self.forget_music();
        self.stay
            .as_mut()
            .map_or(Ok(()), |stay| stay.guest.release())
    }
    /// The output was switched, by the listener or to headphones that came.
    pub fn switched(&mut self) {
        if let Some(stay) = &mut self.stay {
            stay.switched = true;
        }
    }
    /// The output now. `waits`: for lost headphones, with nothing open. True: the listener is told
    /// that it went quiet, as the headphones went away and left the speaker.
    pub fn follow(&mut self, mut route: Route, waits: bool) -> bool {
        let Some(stay) = &mut self.stay else {
            return false;
        };
        let switched = std::mem::take(&mut stay.switched);
        let old = stay.route.take();
        if let Some(old) = old.as_ref().filter(|old| old.output == route.output) {
            route.transport = route.transport.or(old.transport);
        }
        stay.route = Some(route.clone());
        let Some(old) = old else { return false };
        let moved = old.output != route.output;
        // Known for the first time is no change.
        let reopened = !moved && old.transport.is_some() && old.transport != route.transport;
        let wired = (old.speaker, old.level) != (route.speaker, route.level);
        if moved && route.speaker && !switched {
            return self.quiet(Quiet::HeadphonesLost);
        }
        if (moved || reopened || wired) && !waits {
            stay.guest.output_changed();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct Seen {
        told: Vec<String>,
        last: Option<Instant>,
    }
    struct Stand(Rc<RefCell<Seen>>);
    impl Stand {
        fn note(&self, what: String) {
            self.0.borrow_mut().told.push(what);
        }
    }
    impl Guest for Stand {
        fn admitted(&mut self, closed: Result<(), String>) {
            self.note(format!("admitted {}", closed.is_ok()));
        }
        fn refusal(&self) -> String {
            "Close it first".into()
        }
        fn sounding(&self, _: Instant) -> bool {
            false
        }
        fn last_sounded(&self) -> Option<Instant> {
            self.0.borrow().last
        }
        fn quiet(&mut self, why: Quiet) -> bool {
            self.note(format!("{why:?}"));
            true
        }
        fn output_changed(&mut self) {
            self.note("output".into());
        }
        fn release(&mut self) -> Result<(), String> {
            self.note("release".into());
            Ok(())
        }
    }
    const MUSIC: Option<Interrupted> = Some(Interrupted {
        paused_at: None,
        speaker: false,
    });
    fn entered() -> (Sound, Rc<RefCell<Seen>>) {
        let (mut sound, seen) = (Sound::default(), Rc::new(RefCell::new(Seen::default())));
        sound.enter(Box::new(Stand(seen.clone()))).unwrap();
        (sound, seen)
    }
    fn told(seen: &Rc<RefCell<Seen>>) -> Vec<String> {
        std::mem::take(&mut seen.borrow_mut().told)
    }

    #[test]
    fn one_guest_at_a_time_and_the_player_is_refused_at_once() {
        let (mut sound, seen) = entered();
        assert_eq!(sound.refusal().as_deref(), Some("Close it first"));
        assert!(told(&seen).is_empty(), "not called while it enters");
        let second = sound.enter(Box::new(Stand(Rc::default())));
        assert_eq!(second, Err("Close it first".into()));
        sound.leave(true);
        assert!(!sound.taken(), "gone before it was let in");
        assert!(told(&seen).is_empty());
    }

    #[test]
    fn an_output_that_stays_open_keeps_the_guest_out() {
        let (mut sound, seen) = entered();
        sound.admit(Err("busy".into()), MUSIC);
        assert_eq!(told(&seen), ["admitted false"]);
        assert!(!sound.taken());
    }

    #[test]
    fn interrupted_music_goes_on_only_after_a_silent_undisturbed_guest() {
        type Act = fn(&mut Sound, &Rc<RefCell<Seen>>);
        let cases: [(&str, Act, bool); 7] = [
            ("nothing", |_, _| {}, true),
            (
                "sounded",
                |_, g| g.borrow_mut().last = Some(Instant::now()),
                false,
            ),
            (
                "unplugged",
                |s, _| assert!(s.quiet(Quiet::Unplugged)),
                false,
            ),
            (
                "lost",
                |s, _| assert!(s.quiet(Quiet::HeadphonesLost)),
                false,
            ),
            ("timer", |s, _| assert!(s.quiet(Quiet::SleepTimer)), false),
            ("sleep", |s, _| s.release().unwrap(), false),
            ("not wanted", |s, _| s.leave(false), false),
        ];
        for (name, act, goes_on) in cases {
            let (mut sound, seen) = entered();
            assert_eq!(sound.next(), Some(Step::Admit));
            sound.admit(Ok(()), MUSIC);
            assert_eq!(sound.next(), None);
            act(&mut sound, &seen);
            sound.leave(true);
            assert_eq!(sound.next(), Some(Step::End), "{name}");
            told(&seen);
            assert_eq!(sound.end(), (Ok(()), MUSIC.filter(|_| goes_on)), "{name}");
            assert_eq!(told(&seen), ["release"], "{name}");
            assert!(!sound.taken());
        }
    }

    fn wired(speaker: bool) -> Route {
        Route {
            output: AudioOutput::Wired,
            speaker,
            level: Some(HpLevel::default()),
            transport: None,
        }
    }
    fn bluetooth(address: &str, transport: Option<u64>) -> Route {
        Route {
            output: AudioOutput::Bluetooth(address.into()),
            speaker: false,
            level: None,
            transport,
        }
    }

    #[test]
    fn a_guest_opens_again_when_its_output_is_another_one() {
        let other = HpLevel::ALL.into_iter().find(|l| *l != HpLevel::default());
        let level = Route {
            level: other,
            ..wired(false)
        };
        for (name, from, to, heard) in [
            ("same", wired(false), wired(false), 0),
            ("plugged in", wired(true), wired(false), 1),
            ("level", wired(false), level, 1),
            ("to the jack", bluetooth("A", Some(1)), wired(false), 1),
            (
                "other headphones",
                bluetooth("A", Some(1)),
                bluetooth("B", None),
                1,
            ),
            (
                "stream",
                bluetooth("A", Some(1)),
                bluetooth("A", Some(2)),
                1,
            ),
            ("unknown", bluetooth("A", Some(1)), bluetooth("A", None), 0),
            ("known", bluetooth("A", None), bluetooth("A", Some(1)), 0),
        ] {
            let (mut sound, seen) = entered();
            sound.admit(Ok(()), None);
            assert!(!sound.follow(from.clone(), false));
            told(&seen);
            assert!(!sound.follow(to.clone(), false), "{name}");
            assert!(!sound.follow(to, false));
            assert_eq!(told(&seen), vec!["output"; heard], "{name}");
        }
    }

    #[test]
    fn a_stream_unknown_for_a_moment_is_compared_with_the_one_before() {
        for (back, heard) in [(1, 0), (2, 1)] {
            let (mut sound, seen) = entered();
            for transport in [Some(1), None, None, Some(back)] {
                sound.follow(bluetooth("A", transport), false);
            }
            assert_eq!(told(&seen), vec!["output"; heard], "{back}");
        }
    }

    #[test]
    fn only_a_switch_moves_a_guest_from_headphones_to_the_speaker() {
        for (switched, expected) in [(false, "HeadphonesLost"), (true, "output")] {
            let (mut sound, seen) = entered();
            sound.follow(bluetooth("A", Some(1)), false);
            if switched {
                sound.switched();
            }
            assert_eq!(sound.follow(wired(true), false), !switched);
            assert_eq!(told(&seen), [expected]);
        }
    }

    #[test]
    fn a_guest_that_waits_or_was_told_to_be_quiet_opens_nothing() {
        let (mut sound, seen) = entered();
        sound.follow(wired(true), true);
        sound.follow(bluetooth("A", Some(1)), true);
        assert!(told(&seen).is_empty(), "it waits for lost headphones");
        sound.quiet(Quiet::Unplugged);
        sound.follow(wired(true), false);
        assert_eq!(told(&seen), ["Unplugged"]);
    }

    #[test]
    fn a_guest_that_comes_as_another_leaves_is_next() {
        let (mut sound, first) = entered();
        sound.admit(Ok(()), MUSIC);
        sound.leave(true);
        let second = Rc::new(RefCell::new(Seen::default()));
        sound.enter(Box::new(Stand(second.clone()))).unwrap();
        assert!(
            sound.enter(Box::new(Stand(Rc::default()))).is_err(),
            "a third"
        );
        assert_eq!(sound.next(), Some(Step::End), "the first goes first");
        assert_eq!(sound.end(), (Ok(()), MUSIC));
        assert_eq!(told(&first), ["admitted true", "release"]);
        assert_eq!(sound.next(), Some(Step::Admit));
        sound.admit(Ok(()), None);
        assert_eq!(told(&second), ["admitted true"]);
    }

    #[test]
    fn the_next_guest_may_think_better_of_it() {
        let (mut sound, _first) = entered();
        sound.admit(Ok(()), MUSIC);
        sound.leave(true);
        sound.enter(Box::new(Stand(Rc::default()))).unwrap();
        sound.leave(false);
        assert_eq!(sound.end(), (Ok(()), MUSIC), "the first one's music");
        assert!(!sound.taken());
    }
}
