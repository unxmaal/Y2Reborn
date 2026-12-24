//! Who is asked before the player sleeps, powers off or stops, and who keeps it awake.
use crate::power::AwakeReason;
use std::time::{Duration, Instant};

/// How often an unfinished party is looked at again, only until its deadline.
const LOOK: Duration = Duration::from_millis(10);

/// What the parties get ready for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    Sleep,
    PowerOff,
    Stop,
}

impl For {
    /// All parties together; the supervisor kills Reborn about 2 s after asking it to stop.
    pub fn limit(self) -> Duration {
        match self {
            For::Sleep | For::PowerOff => Duration::from_secs(2),
            For::Stop => Duration::from_millis(500),
        }
    }
}

/// A reason to stay awake, over at `until` (open without one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    pub why: AwakeReason,
    pub until: Option<Instant>,
    pub keep_wifi: bool,
}

impl Need {
    /// An open need that does without Wi-Fi.
    pub fn open(why: AwakeReason) -> Self {
        Self {
            why,
            until: None,
            keep_wifi: false,
        }
    }
    pub fn holds(&self, now: Instant) -> bool {
        self.until.is_none_or(|until| now < until)
    }
}

/// A party's answer after `begin`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Pending,
    Ready,
    Refused(String),
}

/// Something with its own sound or work. `begin` and `poll` return at once.
pub trait Party {
    fn need(&self, now: Instant) -> Option<Need>;
    fn audible(&self, now: Instant) -> bool;
    fn begin(&mut self, what: For, deadline: Instant);
    fn poll(&mut self) -> Answer;
    /// Awake again, or the sleep was refused (may come twice). Never starts sound.
    fn resume(&mut self);
}

#[derive(Default)]
pub struct Parties(Vec<Box<dyn Party>>);

impl Parties {
    pub fn add(&mut self, party: Box<dyn Party>) {
        self.0.push(party);
    }
    pub fn audible(&self, now: Instant) -> bool {
        self.0.iter().any(|party| party.audible(now))
    }
    /// What the parties need now; sound is a need of its own.
    pub fn needs(&self, now: Instant) -> impl Iterator<Item = Need> + '_ {
        self.0
            .iter()
            .flat_map(move |party| {
                let sound = party.audible(now).then(|| Need::open(AwakeReason::Playing));
                [sound, party.need(now)]
            })
            .flatten()
            .filter(move |need| need.holds(now))
    }
    /// `timer` put off past the needs `of` picks; none while one of them is open.
    pub fn put_off(
        &self,
        timer: Instant,
        now: Instant,
        of: impl Fn(&Need) -> bool,
    ) -> Option<Instant> {
        self.needs(now)
            .filter(of)
            .try_fold(timer, |at, need| need.until.map(|until| at.max(until)))
    }
    /// Tell every party at once; the common deadline goes to `settle`.
    pub fn begin(&mut self, what: For) -> Instant {
        let deadline = Instant::now() + what.limit();
        for party in &mut self.0 {
            party.begin(what, deadline);
        }
        deadline
    }
    /// Wait for all until `deadline`. Only a sleep can be refused.
    pub fn settle(&mut self, what: For, deadline: Instant) -> Result<(), String> {
        let mut open: Vec<_> = self.0.iter_mut().collect();
        loop {
            let mut pending = vec![];
            for party in open {
                match party.poll() {
                    Answer::Pending => pending.push(party),
                    Answer::Refused(why) if what == For::Sleep => return Err(why),
                    Answer::Ready | Answer::Refused(_) => {}
                }
            }
            open = pending;
            let left = deadline.saturating_duration_since(Instant::now());
            if open.is_empty() || (left.is_zero() && what != For::Sleep) {
                return Ok(());
            }
            if left.is_zero() {
                return Err("no answer in time".into());
            }
            std::thread::sleep(left.min(LOOK));
        }
    }
    pub fn resume(&mut self) {
        for party in &mut self.0 {
            party.resume();
        }
    }
}
