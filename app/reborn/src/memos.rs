//! Voice Memos in the runtime: the recording that goes on in the dark, the memo that plays, and
//! what ends either. The microphone is on only while a recording runs. No name goes into a log.
use crate::playback::{clip::Clip, tone::Way};
use crate::*;
use reborn_core::clock::{self, Local};
use reborn_core::platform::{ChargingState, LowBattery, SdCard};
use reborn_core::{MediaSource, MemoRequest, NormalizedInput, PhysicalControl};
use reborn_platform::memos::{self, End, Memo, Recorder, Source};
use reborn_platform::party::{Answer, For, Need, Party};
use reborn_platform::power::AwakeReason;
use reborn_platform::sd_window::{Ask, SdWindow};
use reborn_ui::voice_memos::{self as page, State as View};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// Nobody looked at it for this long: it was forgotten.
const FORGOTTEN: Duration = Duration::from_secs(4 * 3600);
/// The card's write window opens in this time, or it is refused.
const OPENS: Duration = Duration::from_secs(10);
/// A card that is asked for waits this long for the last bytes.
const CLOSES: Duration = Duration::from_millis(1500);
const SKIP_MS: i64 = 10_000;

pub(crate) struct Places {
    /// The kernel's list of sound devices.
    pub pcm: PathBuf,
    pub source: fn(String) -> Source,
    pub window: Ask,
}
impl Default for Places {
    fn default() -> Self {
        Self {
            pcm: memos::PCM.into(),
            source: Source::new,
            window: client::sd_write_window,
        }
    }
}

/// Where memos go: the card if there is one, else the internal storage.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    folder: PathBuf,
    card: bool,
}

struct Running {
    /// None while the card is opened.
    recorder: Option<Recorder>,
    window: Option<SdWindow>,
    place: Place,
    name: String,
    asked: Instant,
    /// Minutes that fitted when it began.
    room: u64,
    battery: LowBattery,
    /// Why it was ended, for the list.
    why: Option<&'static str>,
    shown: (u64, bool),
}

struct Playing {
    clip: Clip,
    way: Way,
    memo: usize,
    levels: Vec<f32>,
    shown: (u64, bool),
}

/// What a look at the folders brought.
struct Found {
    memos: Vec<(Memo, bool)>,
    room: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Memos {
    pub places: Places,
    device: Option<String>,
    looked: bool,
    page: bool,
    list: Vec<(Memo, bool)>,
    looks: Option<Receiver<Found>>,
    look_again: bool,
    /// Where the last look went.
    seen: Vec<Place>,
    /// To be deleted by the next look.
    gone: Vec<(PathBuf, bool)>,
    running: Option<Running>,
    playing: Option<Playing>,
    /// Why a memo is as short as it is, until the player is off.
    notes: HashMap<PathBuf, &'static str>,
    swallowed: Option<PhysicalControl>,
    party: bool,
}

thread_local! {
    pub(crate) static MEMOS: RefCell<Memos> = RefCell::default();
}

/// The microphone may be on, or was asked for.
pub(crate) fn recording() -> bool {
    MEMOS.with_borrow(|s| s.running.is_some())
}
/// A recording or a memo that plays: its page moves ten times a second.
pub(crate) fn moving() -> bool {
    MEMOS.with_borrow(|s| s.running.is_some() || s.playing.is_some())
}

impl Memos {
    fn stop(&mut self, why: Option<&'static str>) {
        if let Some(running) = &mut self.running {
            running.why = running.why.or(why);
            match &running.recorder {
                Some(recorder) => recorder.stop(),
                // The card was still being opened: nothing was recorded.
                None => self.running = None,
            }
        }
    }
    fn silence(&mut self) {
        if let Some(playing) = &self.playing {
            playing.clip.stop();
        }
    }
    /// Both files are closed.
    fn closed(&self) -> bool {
        let running = self.running.as_ref().and_then(|r| r.recorder.as_ref());
        running.is_none_or(|recorder| recorder.end().is_some())
            && self.playing.as_ref().is_none_or(|p| p.clip.ended())
    }
}

/// Keeps the player awake, without Wi-Fi; asked to end, it saves first.
struct Awake;
impl Party for Awake {
    fn need(&self, _: Instant) -> Option<Need> {
        recording().then(|| Need::open(AwakeReason::Busy))
    }
    fn audible(&self, _: Instant) -> bool {
        MEMOS.with_borrow(|s| s.playing.as_ref().is_some_and(|p| !p.clip.paused()))
    }
    fn begin(&mut self, _: For, _: Instant) {
        MEMOS.with_borrow_mut(|s| {
            s.stop(None);
            s.silence();
        });
    }
    fn poll(&mut self) -> Answer {
        match MEMOS.with_borrow(Memos::closed) {
            true => Answer::Ready,
            false => Answer::Pending,
        }
    }
    fn resume(&mut self) {}
}

/// "Today, 09:12" of a file named by its date; any other name as it is.
fn label(name: &str, now: Option<Local>, twelve: bool) -> String {
    let number = |range: std::ops::Range<usize>| name.get(range)?.parse::<u8>().ok();
    let date = || {
        let bytes = name.as_bytes();
        let marks = [(4, b'-'), (7, b'-'), (10, b' '), (13, b'.'), (16, b'.')];
        if !marks.iter().all(|&(at, mark)| bytes.get(at) == Some(&mark)) {
            return None;
        }
        let date = Local {
            year: name.get(..4)?.parse().ok()?,
            month: number(5..7).filter(|m| (1..=12).contains(m))?,
            day: number(8..10).filter(|d| (1..=31).contains(d))?,
            hour: number(11..13).filter(|h| *h < 24)?,
            minute: number(14..16).filter(|m| *m < 60)?,
        };
        Some((date, name.get(19..)?))
    };
    let Some((date, rest)) = date() else {
        return name.to_owned();
    };
    let day = |t: &Local| t.seconds().div_euclid(86_400);
    let when = match now.map(|now| (day(&now) - day(&date), now.year == date.year)) {
        Some((0, _)) => "Today".to_owned(),
        Some((1, _)) => "Yesterday".to_owned(),
        Some((_, true)) => clock::date_text(&date, twelve),
        _ => format!("{} {}", clock::date_text(&date, twelve), date.year),
    };
    format!("{when}, {}{rest}", clock::clock_text(&date, twelve))
}

/// Deletes `gone`, lengthens what a power cut left too short, and lists.
fn look(places: Vec<Place>, gone: Vec<(PathBuf, bool)>, ask: Ask) -> Found {
    let window = || {
        let window = SdWindow::open(ask).ok()?;
        let until = Instant::now() + OPENS;
        while Instant::now() < until {
            match window.answer() {
                Some(answer) => return answer.is_ok().then_some(window),
                None => thread::sleep(Duration::from_millis(20)),
            }
        }
        None
    };
    for (path, card) in gone {
        let _open = card.then(window);
        let _ = std::fs::remove_file(&path);
        if let Some(folder) = path.parent() {
            let _ = std::fs::File::open(folder).and_then(|folder| folder.sync_all());
        }
    }
    let mut all = vec![];
    for place in &places {
        let mut found = memos::list(&place.folder);
        if memos::torn(&found) {
            let open = place.card.then(window);
            if !matches!(open, Some(None)) {
                memos::mend(&mut found);
            }
        }
        all.extend(found.into_iter().map(|memo| (memo, place.card)));
    }
    all.sort_by(|(a, _), (b, _)| b.name.cmp(&a.name));
    Found {
        memos: all,
        room: places.first().and_then(|place| memos::room(&place.folder)),
    }
}

impl Runtime {
    /// Where a memo would go first; the internal storage always comes last.
    fn memo_places(&self) -> Vec<Place> {
        let card = matches!(self.model.platform.snapshot.storage.sd, SdCard::Ready(_));
        let cards = self.model.sources.iter();
        let cards = cards.filter(|s| card && s.online && matches!(s.kind, MediaSource::SdCard(_)));
        let inside = self.model.settings.music_directory.clone();
        cards
            .map(|s| (s.root.clone(), true))
            .chain([(inside, false)])
            .map(|(root, card)| Place {
                folder: root.join(memos::FOLDER),
                card,
            })
            .collect()
    }

    fn memo_now(&self) -> Option<i64> {
        let set = self.model.alarms.clock_set;
        set.then(|| reborn_ui::time_zone::now(&self.ui))
    }
    fn memo_local(&self) -> Option<Local> {
        let rule = reborn_ui::time_zone::rule(&self.model);
        Some(rule.local(self.memo_now()?))
    }

    pub(crate) fn memo_request(&mut self, request: MemoRequest) {
        match request {
            MemoRequest::Record => self.memo_record(),
            MemoRequest::Pause => MEMOS.with_borrow(|s| {
                let running = s.running.as_ref().and_then(|r| r.recorder.as_ref());
                if let Some(recorder) = running {
                    recorder.pause(!recorder.paused());
                } else if let Some(playing) = &s.playing {
                    playing.clip.pause(!playing.clip.paused());
                }
            }),
            MemoRequest::Stop => MEMOS.with_borrow_mut(|s| {
                s.stop(None);
                s.silence();
            }),
            MemoRequest::Play(memo) => self.memo_play(memo),
            MemoRequest::Skip(way) => MEMOS.with_borrow(|s| {
                if let Some(playing) = &s.playing {
                    let long = s.list.get(playing.memo).map_or(0, |(memo, _)| memo.ms);
                    let to = playing
                        .clip
                        .ms()
                        .saturating_add_signed(SKIP_MS * i64::from(way));
                    playing.clip.seek(to.min(long));
                }
            }),
            MemoRequest::Delete(memo) => {
                let gone = MEMOS.with_borrow_mut(|s| {
                    s.silence();
                    (memo < s.list.len()).then(|| s.list.remove(memo))
                });
                self.memo_look(gone.map(|(memo, card)| (memo.path, card)));
            }
        }
        self.memos_tick();
        self.dirty.mark_render();
    }

    fn memo_record(&mut self) {
        // Never out of a pocket, and never twice.
        if self.model.screen_off || moving() || self.ringing() {
            return;
        }
        let Some(device) = MEMOS.with_borrow(|s| s.device.clone()) else {
            return;
        };
        let battery = &self.model.platform.battery;
        let level = battery.level;
        let empty = !matches!(level, LowBattery::Normal | LowBattery::Low);
        if empty && battery.charging == ChargingState::OnBattery {
            return self.tell("The battery is too low to record");
        }
        let Some(place) = self.memo_places().into_iter().next() else {
            return;
        };
        let Some(room) = memos::room(&place.folder).filter(|minutes| *minutes > 0) else {
            return self.tell("Too little room for a recording");
        };
        // The music and the radio stop for it and do not start again by themselves.
        let closed = match self.listening.sound.taken() {
            true => self.release_guest(),
            false => self.interrupt_music().0,
        };
        if closed.is_err() {
            return self.tell("The sound is still in use. Try again.");
        }
        let name = self.memo_local().map_or("Memo".to_owned(), |t| {
            let second = self.memo_now().unwrap_or(0).rem_euclid(60);
            format!(
                "{:04}-{:02}-{:02} {:02}.{:02}.{second:02}",
                t.year, t.month, t.day, t.hour, t.minute
            )
        });
        self.memo_party();
        let refused = MEMOS.with_borrow_mut(|s| {
            let mut running = Running {
                recorder: None,
                window: None,
                asked: Instant::now(),
                room,
                battery: level,
                why: None,
                shown: (u64::MAX, false),
                name,
                place,
            };
            if running.place.card {
                running.window = SdWindow::open(s.places.window).ok();
            } else {
                let source = (s.places.source)(device);
                running.recorder =
                    Recorder::start(source, &running.place.folder, &running.name).ok();
            }
            let refused = running.window.is_none() && running.recorder.is_none();
            s.running = (!refused).then_some(running);
            refused
        });
        if refused {
            return self.tell("The recording could not begin");
        }
        self.log.emit(
            Level::Info,
            "memos",
            "recording",
            "Recording",
            None,
            json!({}),
        );
    }

    fn memo_party(&mut self) {
        if !MEMOS.with_borrow_mut(|s| std::mem::replace(&mut s.party, true)) {
            self.parties.add(Box::new(Awake));
        }
    }

    fn memo_play(&mut self, memo: usize) {
        if self.model.screen_off || moving() || self.ringing() {
            return;
        }
        let path = MEMOS.with_borrow(|s| s.list.get(memo).map(|(memo, _)| memo.path.clone()));
        let Some(path) = path else {
            return;
        };
        let closed = match self.listening.sound.taken() {
            true => self.release_guest(),
            false => self.interrupt_music().0,
        };
        let Some(way) = self.tone_way().filter(|_| closed.is_ok()) else {
            return self.tell("Plug in headphones or switch the speaker on");
        };
        self.memo_party();
        let playback = &self.listening.playback;
        playback.set_volume(self.sink_volume());
        let levels = memos::outline(&path, page::BARS).unwrap_or_default();
        let clip = playback.clip(self.listening.tone_open.clone(), way.clone(), path);
        MEMOS.with_borrow_mut(|s| {
            s.playing = Some(Playing {
                clip,
                way,
                memo,
                levels,
                shown: (u64::MAX, false),
            });
        });
    }

    /// Looks at the folders on a thread of its own; `gone` is deleted first.
    fn memo_look(&mut self, gone: Option<(PathBuf, bool)>) {
        let places = self.memo_places();
        self.ui.memos.place = match places.first() {
            Some(place) if place.card => "the card".into(),
            _ => "Internal Storage".into(),
        };
        MEMOS.with_borrow_mut(|s| {
            s.gone.extend(gone);
            if s.looks.is_some() {
                s.look_again = true;
                return;
            }
            let ask = s.places.window;
            let gone = std::mem::take(&mut s.gone);
            s.seen.clone_from(&places);
            let (tell, looks) = channel();
            let thread = thread::Builder::new().name("voice-memos".into());
            let begun = thread.spawn(move || {
                let _ = tell.send(look(places, gone, ask));
            });
            s.look_again = false;
            s.looks = begun.ok().map(|_| looks);
        });
        self.memo_show();
    }

    /// The list as the page draws it.
    fn memo_show(&mut self) {
        let now = self.memo_local();
        let twelve = clock::twelve_hour(&self.model.settings.time_zone);
        self.ui.memos.list = MEMOS.with_borrow(|s| {
            let row = |(memo, card): &(Memo, bool)| page::Memo {
                name: label(&memo.name, now, twelve),
                detail: match s.notes.get(&memo.path) {
                    Some(note) => (*note).to_owned(),
                    None if *card => "Card".into(),
                    None => "Internal Storage".into(),
                },
                ms: memo.ms,
            };
            s.list.iter().map(row).collect()
        });
        // The memo just saved is chosen before the list has it.
        if MEMOS.with_borrow(|s| s.looks.is_none()) {
            self.ui.memos.settle();
        }
        self.dirty.mark_render();
    }

    /// The card or the storage is asked for: no memo on it stays open.
    pub(crate) fn memos_leave_card(&mut self) {
        MEMOS.with_borrow_mut(|s| {
            s.stop(Some("Ended: the storage was needed"));
            s.silence();
        });
        let until = Instant::now() + CLOSES;
        while !MEMOS.with_borrow(Memos::closed) && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// An alarm or the timer is about to sound: saved first.
    pub(crate) fn memos_give_way(&mut self) {
        MEMOS.with_borrow_mut(|s| {
            s.stop(Some("Ended for the alarm or timer"));
            s.silence();
        });
    }

    /// Any button in the dark shows a recording first, and does no more.
    pub(crate) fn memo_takes(&mut self, input: NormalizedInput) -> bool {
        use NormalizedInput::*;
        let dark = recording() && self.model.screen_off && !self.ui.locked && !input.is_power();
        let taken = MEMOS.with_borrow_mut(|s| match input {
            Press(button) => {
                s.swallowed = dark.then_some(button);
                dark
            }
            WheelClockwise(_) | WheelCounterClockwise(_) => dark,
            LongPress(button) | Repeat(button) => s.swallowed == Some(button),
            Release(button) | Cancel(button) => {
                let ours = s.swallowed == Some(button);
                s.swallowed = s.swallowed.filter(|_| !ours);
                ours
            }
        });
        if taken && dark {
            self.light();
        }
        taken
    }

    /// A headphone's button: none starts music over a recording; Play holds the memo that plays.
    pub(crate) fn memo_keeps(&mut self, effect: &Effect) -> bool {
        let play = matches!(effect, Effect::TogglePlayback);
        if !play && !matches!(effect, Effect::NextTrack | Effect::PreviousTrack) || !moving() {
            return false;
        }
        if play && !recording() {
            self.memo_request(MemoRequest::Pause);
        }
        true
    }

    /// Every pass of the main loop.
    pub(crate) fn memos_tick(&mut self) {
        let screen = self.model.screen;
        let home = matches!(screen, Screen::Home | Screen::HomeMenu);
        let here = screen == Screen::VoiceMemos;
        let (look_for_it, came) = MEMOS.with_borrow_mut(|s| {
            let seen = std::mem::replace(&mut s.looked, home || here);
            let was = std::mem::replace(&mut s.page, here);
            ((home || here) && !seen && s.device.is_none(), here && !was)
        });
        if look_for_it {
            MEMOS.with_borrow_mut(|s| s.device = memos::device(&s.places.pcm));
            let any = MEMOS.with_borrow(|s| s.device.is_some());
            if any != self.model.microphone {
                self.model.microphone = any;
                self.dirty.mark_render();
            }
        }
        if came {
            self.ui.memos.state = View::List;
            self.ui.memos.focus = 0;
            self.memo_look(None);
        }
        self.memo_recording_tick(here);
        self.memo_playing_tick(here);
        // A card came or went while the list is shown.
        if here && self.ui.memos.state == View::List {
            let places = self.memo_places();
            if MEMOS.with_borrow(|s| s.looks.is_none() && s.seen != places) {
                self.memo_look(None);
            }
        }
        let looks = MEMOS.with_borrow_mut(|s| {
            let found = match s.looks.as_ref()?.try_recv() {
                Err(TryRecvError::Empty) => return None,
                found => found.ok(),
            };
            s.looks = None;
            Some((found, s.look_again))
        });
        if let Some((found, again)) = looks {
            if again {
                return self.memo_look(None);
            }
            if let Some(found) = found {
                self.ui.memos.room = found.room.unwrap_or(0);
                MEMOS.with_borrow_mut(|s| {
                    let old = std::mem::replace(&mut s.list, found.memos);
                    // A memo that is gone gets a row past the end: nothing is deleted for it.
                    let to = |row: usize| {
                        let same = |(memo, _): &(Memo, bool)| memo.path == old[row].0.path;
                        let row = old.get(row).and_then(|_| s.list.iter().position(same));
                        row.unwrap_or(s.list.len())
                    };
                    self.ui.memos.follow(to);
                    if let Some(playing) = &mut s.playing {
                        playing.memo = to(playing.memo);
                    }
                });
                self.memo_show();
            }
        }
    }

    fn memo_recording_tick(&mut self, here: bool) {
        if !recording() {
            return;
        }
        let forgotten = self.dark_since.is_some_and(|at| at.elapsed() >= FORGOTTEN);
        let rings = self.ringing() || self.ui.timer_rings() || self.ui.alarm_rings();
        let battery = &self.model.platform.battery;
        let (level, alone) = (battery.level, battery.charging == ChargingState::OnBattery);
        let lit = !self.model.screen_off;
        let ended = MEMOS.with_borrow_mut(|s| {
            let why = match &s.running {
                _ if rings => Some(Some("Ended for the alarm or timer")),
                _ if forgotten => Some(Some("Ended after 4 hours in the dark")),
                Some(r) if alone && level as u8 > r.battery as u8 => {
                    Some(Some("Ended: the battery is low"))
                }
                _ if !here => Some(None),
                _ => None,
            };
            if let Some(why) = why {
                s.stop(why);
            }
            let source = s.places.source;
            let device = s.device.clone().unwrap_or_default();
            let running = s.running.as_mut()?;
            if running.recorder.is_none() {
                let answer = running.window.as_ref().and_then(SdWindow::answer);
                let late = running.asked.elapsed() >= OPENS;
                if matches!(answer, Some(Ok(()))) {
                    let (folder, name) = (&running.place.folder, &running.name);
                    running.recorder = Recorder::start(source(device), folder, name).ok();
                }
                if running.recorder.is_none() && (late || answer.is_some()) {
                    s.running = None;
                    return Some((None, None, 0));
                }
                return None;
            }
            let recorder = running.recorder.as_ref()?;
            let end = recorder.end()?;
            let path = recorder.path();
            let (why, ms) = (running.why, recorder.ms());
            s.running = None;
            if let (Some(path), Some(note)) = (&path, why.or(note(end))) {
                s.notes.insert(path.clone(), note);
            }
            Some((path, Some(end), ms))
        });
        let Some((path, end, ms)) = ended else {
            if lit && here {
                self.memo_show_recording();
            }
            return;
        };
        // Nothing was heard: an empty memo helps nobody.
        let empty = path.filter(|_| ms == 0);
        let gone = empty.map(|path| {
            let card = !path.starts_with(&self.model.settings.music_directory);
            (path, card)
        });
        let saved = gone.is_none() && end.is_some();
        match end {
            Some(End::Silent) if ms == 0 => self.tell("The microphone gives no sound"),
            Some(End::Storage) | None => self.tell("The recording could not be saved"),
            Some(_) if saved => self.tell("Memo saved"),
            Some(_) => {}
        }
        self.log.emit(
            Level::Info,
            "memos",
            "recorded",
            "Recording ended",
            None,
            json!({"seconds": ms / 1000, "end": end.map(|end| format!("{end:?}"))}),
        );
        self.ui.memos.state = View::List;
        self.ui.memos.focus = usize::from(saved);
        self.memo_look(gone);
    }

    fn memo_show_recording(&mut self) {
        let view = MEMOS.with_borrow_mut(|s| {
            let running = s.running.as_mut()?;
            let recorder = running.recorder.as_ref();
            let (ms, paused) = recorder.map_or((0, false), |r| (r.ms(), r.paused()));
            if std::mem::replace(&mut running.shown, (ms, paused)) == (ms, paused) {
                return None;
            }
            let levels = recorder.map(Recorder::levels).unwrap_or_default();
            let left = running.room.saturating_sub(ms / 60_000);
            Some((View::Recording { ms, levels, paused }, left))
        });
        if let Some((state, left)) = view {
            if !matches!(self.ui.memos.state, View::Recording { .. }) {
                self.ui.memos.focus = 0;
            }
            self.ui.memos.state = state;
            self.ui.memos.room = left;
            self.dirty.mark_render();
        }
    }

    fn memo_playing_tick(&mut self, here: bool) {
        if !MEMOS.with_borrow(|s| s.playing.is_some()) {
            return;
        }
        let way = self.tone_way();
        let rings = self.ringing() || self.ui.timer_rings() || self.ui.alarm_rings();
        let asks = matches!(self.ui.memos.state, View::Delete { .. });
        let (over, view) = MEMOS.with_borrow_mut(|s| {
            let Some(playing) = &mut s.playing else {
                return (None, None);
            };
            // Headphones pulled out or gone: silent, never on another output.
            if rings || !here || asks || way.as_ref() != Some(&playing.way) {
                playing.clip.stop();
            }
            if playing.clip.ended() {
                let over = (playing.memo, playing.clip.failed());
                s.playing = None;
                return (Some(over), None);
            }
            let now = (playing.clip.ms() / 100, playing.clip.paused());
            let new = std::mem::replace(&mut playing.shown, now) != now;
            let view = new.then(|| View::Playing {
                memo: playing.memo,
                ms: now.0 * 100,
                levels: playing.levels.clone(),
                paused: now.1,
            });
            (None, view)
        });
        if let Some((memo, failed)) = over {
            if failed {
                self.tell("The memo could not be played");
            }
            if !asks {
                self.ui.memos.state = View::List;
                self.ui.memos.focus = memo + 1;
            }
            self.ui.memos.settle();
            self.dirty.mark_render();
        }
        if let Some(view) = view.filter(|_| !asks && !self.model.screen_off) {
            if !matches!(self.ui.memos.state, View::Playing { .. }) {
                self.ui.memos.focus = 0;
            }
            self.ui.memos.state = view;
            self.dirty.mark_render();
        }
    }
}

fn note(end: End) -> Option<&'static str> {
    match end {
        End::Asked => None,
        End::Full => Some("Ended: the storage is full"),
        End::Silent => Some("Ended: the microphone gave no more"),
        End::Storage => Some("Ended: the storage took no more"),
    }
}
