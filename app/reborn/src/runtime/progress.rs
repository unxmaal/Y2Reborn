//! Music that is on but does not move keeps the player awake: told once in the log, never stopped.
use crate::*;

/// Longer than a station may wait for its server (45 s).
const STILL: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(crate) struct Progress {
    pub(crate) since: Option<Instant>,
    /// Generation and position at the last look.
    last: (u64, u64),
    pub(crate) told: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Moved {
    Still(u64),
    Again(u64),
}

impl Progress {
    /// Only a position that grew within one start counts: a start that fails over and over does not.
    pub(crate) fn look(&mut self, music: bool, at: (u64, u64), now: Instant) -> Option<Moved> {
        let grew = at.0 == self.last.0 && at.1 > self.last.1;
        self.last = at;
        let since = *self.since.get_or_insert(now);
        let seconds = now.saturating_duration_since(since).as_secs();
        if !music || grew {
            self.since = music.then_some(now);
            return std::mem::take(&mut self.told).then_some(Moved::Again(seconds));
        }
        if self.told || seconds < STILL.as_secs() {
            return None;
        }
        self.told = true;
        Some(Moved::Still(seconds))
    }
}

impl Runtime {
    pub(crate) fn progress_tick(&mut self, now: Instant) {
        self.listening.progress_tick(&self.model, &self.log, now);
    }
}

impl Listening {
    pub(crate) fn progress_tick(&mut self, model: &AppModel, log: &Observer, now: Instant) {
        let at = (model.generation, model.position_ms);
        let Some(moved) = self.progress.look(self.music_active(model), at, now) else {
            return;
        };
        let (level, event, message, seconds) = match moved {
            Moved::Still(s) => (
                Level::Warn,
                "playback_still",
                "Playback is on but does not move",
                s,
            ),
            Moved::Again(s) => (
                Level::Info,
                "playback_still_over",
                "Playback moves again or ended",
                s,
            ),
        };
        log.emit(
            level,
            "audio",
            event,
            message,
            None,
            json!({"seconds":seconds,"playback":model.playback,"position_ms":at.1,
                "station":model.current().is_some_and(Track::is_radio),
                "bluetooth":matches!(model.output, AudioOutput::Bluetooth(_)),
                "screen_off":model.screen_off}),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn music_that_moves_or_is_off_says_nothing() {
        let (mut p, t) = (Progress::default(), Instant::now());
        for s in 0..600 {
            assert_eq!(p.look(true, (1, s * 1000), after(t, s)), None);
        }
        for s in 600..1200 {
            assert_eq!(p.look(false, (1, 600_000), after(t, s)), None);
        }
        assert_eq!(p.look(true, (1, 600_000), after(t, 1200)), None);
        assert_eq!(
            p.look(true, (1, 600_000), after(t, 1300)),
            None,
            "a pause is no standstill"
        );
    }

    #[test]
    fn a_standstill_is_told_once_and_its_end_too() {
        let (mut p, t) = (Progress::default(), Instant::now());
        assert_eq!(p.look(true, (1, 5_000), t), None);
        assert_eq!(p.look(true, (1, 5_000), after(t, 119)), None);
        assert_eq!(
            p.look(true, (1, 5_000), after(t, 120)),
            Some(Moved::Still(120))
        );
        assert_eq!(p.look(true, (1, 5_000), after(t, 4000)), None);
        assert_eq!(
            p.look(true, (1, 6_000), after(t, 4001)),
            Some(Moved::Again(4001))
        );
        assert_eq!(
            p.look(true, (1, 6_000), after(t, 4100)),
            None,
            "a new count"
        );
        assert_eq!(
            p.look(true, (1, 6_000), after(t, 4121)),
            Some(Moved::Still(120))
        );
        assert_eq!(
            p.look(false, (1, 6_000), after(t, 4200)),
            Some(Moved::Again(199))
        );
    }

    #[test]
    fn starts_that_never_play_are_a_standstill() {
        let (mut p, t) = (Progress::default(), Instant::now());
        let told = (0..5)
            .filter_map(|n| p.look(true, (n, 1000 * (n % 2)), after(t, n * 40)))
            .collect::<Vec<_>>();
        assert_eq!(told, [Moved::Still(120)]);
    }
}
