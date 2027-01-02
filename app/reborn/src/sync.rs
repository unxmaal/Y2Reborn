//! Settings → Library → Sync Music: checks, runs and follows the sync program, which goes on when
//! the page is left or the screen is dark.
use crate::*;
use reborn_core::platform::SdCard;
use reborn_core::SyncRequest;
use reborn_platform::listens;
use reborn_platform::music_sync::{
    self, Failure, Knows, MusicSync, Outcome, Progress, Report, Said,
};
use reborn_platform::party::{Answer, For, Need, Party};
use reborn_platform::power::AwakeReason;
use reborn_platform::scrobble::boottime_ms;
use reborn_platform::sd_window::{Ask, SdWindow};
use reborn_platform::stars::{read_soon, Brought};
use reborn_ui::{SyncDone, SyncStep, SyncView};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

#[path = "sync_stars.rs"]
mod stars;

pub(crate) struct Places {
    pub program: PathBuf,
    /// Pairing, record of the songs, time of the last sync: never on the card.
    pub data: PathBuf,
    pub folder: PathBuf,
    /// The program's own folder among the photos; what is beside it is not touched.
    pub photos: PathBuf,
    pub clock: PathBuf,
    pub window: Ask,
}
impl Default for Places {
    fn default() -> Self {
        Self {
            program: "/usr/bin/ponticello-pull".into(),
            data: "/data/ponticello".into(),
            folder: "/media/sd/Ponticello".into(),
            photos: "/media/sd/Photos/Mac".into(),
            clock: music_sync::CLOCK.into(),
            window: client::sd_write_window,
        }
    }
}
impl Places {
    fn pairing(&self) -> PathBuf {
        self.data.join("pairing.json")
    }
    /// Its folder, made where it is missing. None: the music is synced without photos.
    fn photos(&self) -> Option<&Path> {
        // Never the card's own folder: a card that is gone must stay missing.
        for folder in [self.photos.parent()?, &self.photos] {
            let _ = std::fs::create_dir(folder);
        }
        self.photos.is_dir().then_some(&self.photos)
    }
    fn stamp(&self) -> PathBuf {
        self.data.join("last-sync")
    }
    fn last(&self) -> Option<String> {
        let at = std::fs::metadata(self.stamp()).ok()?.modified().ok()?;
        Some(ago(at.elapsed().ok()?.as_secs()))
    }
}

#[derive(Default)]
pub(crate) struct Sync {
    pub places: Places,
    run: Option<MusicSync>,
    /// The card is read-only between writes: open from before the start until after the end.
    window: Option<SdWindow>,
    /// Waits for the card to be opened.
    asked: Option<SyncRequest>,
    /// The path last told to the program.
    /// And the one after it.
    playing: (Option<String>, Option<String>),
    cancelled: bool,
    /// This run brought at least one song.
    copied: bool,
    /// The card went away under this run.
    card_gone: bool,
    party: bool,
    page: bool,
    /// Home or its menu, where a paired player may show Sync Music.
    home: bool,
    scanning: bool,
    /// What the program can do beside music, once it says so.
    asks: Option<Receiver<Knows>>,
    knows: Knows,
    /// Where the answer of this run comes to, if it exchanges them.
    stars_to: Option<PathBuf>,
    /// Taken in once the songs that came are in the library.
    stars_came: Option<(Receiver<Brought>, PathBuf)>,
}

impl Sync {
    fn busy(&self) -> bool {
        self.run.is_some() || self.asked.is_some()
    }
    fn cancel(&mut self) {
        if let Some(run) = &mut self.run {
            run.cancel();
        }
        // Not started yet: `sync_open` ends it.
        self.cancelled = true;
    }
}

thread_local! {
    pub(crate) static SYNC: RefCell<Sync> = RefCell::default();
}

fn ago(seconds: u64) -> String {
    let (n, unit) = match seconds {
        0..=119 => return "just now".into(),
        120..=7199 => (seconds / 60, "minutes"),
        7200..=172_799 => (seconds / 3600, "hours"),
        _ => (seconds / 86_400, "days"),
    };
    format!("{n} {unit} ago")
}

/// The end of a power off's wait that is left to a program killed in it.
const REAP: Duration = Duration::from_millis(200);

/// Keeps the player awake, with Wi-Fi, while a sync runs.
#[derive(Default)]
struct Awake {
    /// A power off waits for the program until then: init unmounts before it ends processes.
    off: Option<Instant>,
}
impl Party for Awake {
    fn need(&self, _: Instant) -> Option<Need> {
        SYNC.with_borrow(Sync::busy).then(|| Need {
            keep_wifi: true,
            ..Need::open(AwakeReason::Busy)
        })
    }
    fn audible(&self, _: Instant) -> bool {
        false
    }
    fn begin(&mut self, what: For, deadline: Instant) {
        self.off = (what == For::PowerOff).then_some(deadline);
        SYNC.with_borrow_mut(|s| {
            if s.busy() {
                s.cancel();
            }
        });
    }
    fn poll(&mut self) -> Answer {
        let Some(deadline) = self.off else {
            return Answer::Ready;
        };
        SYNC.with_borrow_mut(|s| {
            let Some(run) = s.run.as_mut() else {
                return Answer::Ready;
            };
            if run.exited() {
                return Answer::Ready;
            }
            if Instant::now() + REAP >= deadline {
                run.stop_now();
            }
            Answer::Pending
        })
    }
    fn resume(&mut self) {}
}

fn failed(why: &str) -> SyncView {
    SyncView::Failed {
        why: why.into(),
        numbers: [0; 2],
    }
}

impl Runtime {
    pub(crate) fn sync_request(&mut self, request: SyncRequest) {
        let view = match request {
            SyncRequest::Cancel => SYNC.with_borrow_mut(|s| {
                s.busy().then(|| {
                    s.cancel();
                    SyncView::Working(SyncStep::Cancelling)
                })
            }),
            SyncRequest::Dismiss => Some(SyncView::Ready {
                last: SYNC.with_borrow(|s| s.places.last()),
            }),
            _ if SYNC.with_borrow(Sync::busy) => None,
            _ => Some(self.sync_start(request)),
        };
        if let Some(view) = view {
            self.sync_show(view);
        }
    }

    fn sync_show(&mut self, view: SyncView) {
        if self.ui.sync != view {
            self.ui.sync = view;
            self.dirty.mark_render();
        }
    }

    fn sync_start(&mut self, request: SyncRequest) -> SyncView {
        let online = matches!(
            self.ui.wifi.status,
            reborn_ui::WifiStatus::Connected(_) | reborn_ui::WifiStatus::NoInternet(_)
        );
        let card = self.sync_card();
        let view = SYNC.with_borrow_mut(|s| {
            let places = &s.places;
            if !places.pairing().is_file() {
                return failed("not_paired");
            }
            if !online {
                return failed("no_wifi");
            }
            if !music_sync::clock_trusted(&places.clock) {
                return failed("no_clock");
            }
            // Without a card the folder would fill the internal storage.
            if !card {
                return failed("no_card");
            }
            if !places.folder.is_dir() && request != SyncRequest::StartOnNewCard {
                return SyncView::NewCard;
            }
            let Ok(window) = SdWindow::open(places.window) else {
                return failed("stopped");
            };
            s.asks = Some(music_sync::knows(&places.program.to_string_lossy()));
            s.knows = Knows::default();
            s.stars_to = None;
            s.stars_came = None;
            s.window = Some(window);
            s.asked = Some(request);
            s.playing = Default::default();
            s.cancelled = false;
            s.copied = false;
            s.card_gone = false;
            SyncView::Working(SyncStep::Checking)
        });
        if matches!(view, SyncView::Working(_)) {
            if !SYNC.with_borrow_mut(|s| std::mem::replace(&mut s.party, true)) {
                self.parties.add(Box::new(Awake::default()));
            }
            self.sync_log("sync_started", json!({}));
        }
        if let SyncView::Failed { why, .. } = &view {
            self.sync_log("sync_refused", json!({"why": why}));
        }
        view
    }

    /// Start the program once the card can be written.
    fn sync_open(&mut self) {
        let failed = SYNC.with_borrow_mut(|s| {
            // First, as the card's answer comes only once.
            if let Some(told) = s.asks.as_ref().map(Receiver::try_recv) {
                if told == Err(TryRecvError::Empty) && !s.cancelled {
                    return None;
                }
                s.knows = told.unwrap_or_default();
                s.asks = None;
            }
            let answer = s.window.as_ref().map(SdWindow::answer)?;
            if s.cancelled {
                return Some("cancelled");
            }
            let request = s.asked?;
            let places = &s.places;
            match answer? {
                Err(_) => return Some("storage"),
                Ok(()) if places.folder.is_dir() => {}
                Ok(()) if std::fs::create_dir(&places.folder).is_ok() => {}
                Ok(()) => return Some("storage"),
            }
            let stars = s.knows.stars && self.model.settings.sync_stars;
            let stars = stars.then(|| self.stars_for(places)).flatten();
            let photos = s.knows.photos.then(|| places.photos()).flatten();
            let removals = request == SyncRequest::StartWithRemovals;
            match launch(places, removals, stars.as_ref(), photos) {
                Ok(run) => {
                    s.stars_to = stars.map(|(_, answer)| answer);
                    s.run = Some(run);
                    s.asked = None;
                    None
                }
                Err(_) => Some("stopped"),
            }
        });
        if let Some(why) = failed {
            self.sync_ended(Outcome::Failed(Failure::new(why)));
        }
    }

    fn sync_card(&self) -> bool {
        // Error also comes from a card too busy to answer; the write window refuses a bad one.
        let card = self.model.platform.snapshot.storage.sd;
        matches!(card, SdCard::Ready(_) | SdCard::Error)
    }

    /// The card is gone or asked for: no file on it stays open.
    pub(crate) fn sync_leave_card(&mut self) {
        SYNC.with_borrow_mut(|s| {
            if s.busy() {
                s.cancel();
                s.card_gone = true;
            }
        });
    }

    /// Tell the program which of its songs plays, and which one the decoder has open already.
    fn sync_playing(&mut self) {
        let track = self.model.current().map(|track| track.path.clone());
        let next = self.model.upcoming(1).0.pop().map(|track| track.path);
        SYNC.with_borrow_mut(|s| {
            let folder = &s.places.folder;
            let below = |path: PathBuf| {
                let path = path.strip_prefix(folder).ok()?;
                path.to_str().map(str::to_owned)
            };
            let now = (track.and_then(below), next.and_then(below));
            if let Some(run) = s.run.as_mut().filter(|_| now != s.playing) {
                run.playing(now.0.as_deref(), now.1.as_deref());
                s.playing = now;
            }
        });
    }

    /// Paired from the computer, at any time: looked at when Home comes up.
    fn sync_look_for_pairing(&mut self) {
        let (paired, last) = SYNC.with_borrow(|s| {
            let paired = s.places.program.is_file() && s.places.pairing().is_file();
            (paired, s.places.last())
        });
        if paired != self.model.sync_paired {
            self.model.sync_paired = paired;
            self.dirty.mark_render();
        }
        if paired && self.ui.sync == SyncView::Hidden {
            self.sync_show(SyncView::Ready { last });
        }
    }

    pub(crate) fn sync_tick(&mut self) {
        if SYNC.with_borrow(Sync::busy) {
            if !self.sync_card() {
                self.sync_leave_card();
            }
            if SYNC.with_borrow(|s| s.asked.is_some()) {
                self.sync_open();
            }
            self.sync_playing();
            match SYNC.with_borrow_mut(|s| s.run.as_mut().and_then(MusicSync::poll)) {
                Some(Said::Progress(progress)) => self.sync_progress(progress),
                Some(Said::Ended(outcome)) => self.sync_ended(outcome),
                None => {}
            }
            return;
        }
        let page = self.model.screen == Screen::SettingsLibrary;
        let was = SYNC.with_borrow_mut(|s| std::mem::replace(&mut s.page, page));
        let start = matches!(self.ui.sync, SyncView::Hidden | SyncView::Ready { .. });
        // An ending stays until it was seen.
        if (page && !was && start) || (was && !page) {
            self.sync_show(SYNC.with_borrow(|s| {
                if s.places.program.is_file() {
                    SyncView::Ready {
                        last: s.places.last(),
                    }
                } else {
                    SyncView::Hidden
                }
            }));
        }
        let home = matches!(self.model.screen, Screen::Home | Screen::HomeMenu);
        if home != SYNC.with_borrow_mut(|s| std::mem::replace(&mut s.home, home)) && home {
            self.sync_look_for_pairing();
        }
        self.take_stars();
        let scanned = !self.model.library.scanning;
        if scanned && SYNC.with_borrow_mut(|s| std::mem::take(&mut s.scanning)) {
            if let SyncView::Done(done) = &mut self.ui.sync {
                done.scanning = false;
                self.dirty.mark_render();
            }
        }
    }

    fn sync_progress(&mut self, progress: Progress) {
        if matches!(progress, Progress::Downloading { done: 1.., .. }) {
            SYNC.with_borrow_mut(|s| s.copied = true);
        }
        if self.ui.sync == SyncView::Working(SyncStep::Cancelling) {
            return;
        }
        self.sync_show(SyncView::Working(match progress {
            Progress::Checking => SyncStep::Checking,
            Progress::Comparing { done, of } => SyncStep::Comparing { done, of },
            Progress::Planned { downloads, .. } => SyncStep::Copying {
                done: 0,
                of: downloads,
                bytes: 0,
            },
            Progress::Downloading { done, of, bytes } => SyncStep::Copying { done, of, bytes },
            Progress::Finishing => SyncStep::Finishing {
                photos: SYNC.with_borrow(|s| s.knows.photos),
            },
            Progress::Photos { done, of } => SyncStep::Photos { done, of },
        }));
    }

    fn sync_ended(&mut self, outcome: Outcome) {
        SYNC.with_borrow_mut(|s| {
            s.run = None;
            s.asked = None;
            s.window = None;
            s.asks = None;
        });
        let photos = match &outcome {
            Outcome::Done(report) => report.photos_added + report.photos_removed > 0,
            // It may have come as far as the photos.
            Outcome::Failed(_) => SYNC.with_borrow(|s| s.knows.photos),
        };
        if photos {
            self.photos_changed();
        }
        let view = match outcome {
            Outcome::Done(report) => {
                self.sync_log(
                    "sync_done",
                    json!({"added": report.added, "removed": report.removed,
                        "kept": report.kept.len(), "deferred": report.deferred.len(),
                        "stale": report.stale, "listens_failed": report.listens_failed,
                        "listens_refused": report.listens_refused,
                        "stars_given": report.stars_given,
                        "stars_written": report.stars_written,
                        "stars_waiting": report.stars_waiting,
                        "stars_failed": report.stars_failed,
                        "photos_added": report.photos_added,
                        "photos_removed": report.photos_removed,
                        "photos_left": report.photos_left,
                        "photos_failed": report.photos_failed}),
                );
                self.sync_done(&report)
            }
            Outcome::Failed(mut failure) => {
                if SYNC.with_borrow(|s| s.card_gone) {
                    failure.why = "no_card".into();
                }
                self.sync_log("sync_failed", json!({"why": failure.why}));
                if SYNC.with_borrow(|s| s.copied) {
                    let _ = self.on_scan_library();
                }
                match failure.why.as_str() {
                    "many_removals" => SyncView::ManyRemovals {
                        count: failure.count,
                        of: failure.of,
                    },
                    _ => SyncView::Failed {
                        numbers: [failure.needed, failure.free],
                        why: failure.why,
                    },
                }
            }
        };
        self.sync_show(view);
    }

    fn sync_done(&mut self, report: &Report) -> SyncView {
        let changed = report.added + report.removed > 0;
        if changed {
            let _ = self.on_scan_library();
        }
        let stars = SYNC.with_borrow_mut(|s| {
            let _ = std::fs::write(s.places.stamp(), "");
            s.scanning = changed;
            let answer = s.stars_to.take()?;
            // Otherwise what lies there may be from another time.
            (report.stars_failed == Some(false)).then(|| {
                s.stars_came = Some((read_soon(answer.clone()), answer));
            })
        });
        SyncView::Done(SyncDone {
            photos: (report.photos_added, report.photos_removed),
            photos_failed: report.photos_failed == Some(true),
            added: report.added,
            removed: report.removed,
            kept: report.kept.len() as u64,
            deferred: report.deferred.len() as u64,
            stale: report.stale,
            scanning: changed,
            stars_failed: self.model.settings.sync_stars && stars.is_none(),
            stars_cut: false,
        })
    }

    /// The log's last word on a sync that the power off ended.
    pub(crate) fn sync_cut_off(&self) {
        if let Some(mut run) = SYNC.with_borrow_mut(|s| s.run.take()) {
            match run.poll() {
                Some(Said::Ended(Outcome::Done(_))) => self.sync_log("sync_done", json!({})),
                _ => self.sync_log("sync_failed", json!({"why": "cancelled"})),
            }
        }
    }

    fn sync_log(&self, event: &str, fields: serde_json::Value) {
        self.log
            .emit(Level::Info, "library", event, "Music sync", None, fields);
    }
}

fn launch(
    places: &Places,
    removals: bool,
    stars: Option<&(PathBuf, PathBuf)>,
    photos: Option<&Path>,
) -> std::io::Result<MusicSync> {
    let (pairing, state) = (places.pairing(), places.data.join("state.db"));
    let paths = [&places.program, &pairing, &places.folder, &state].map(|p| p.to_string_lossy());
    let [program, pairing, folder, state] = &paths;
    let mut args = vec![
        "--lines",
        "--pairing",
        pairing,
        "--root",
        folder,
        "--state",
        state,
    ];
    if removals {
        args.push("--confirm-removals");
    }
    // The songs heard are dated by the clock, which a sync has made sure of.
    let history = places
        .data
        .join("history.db")
        .to_string_lossy()
        .into_owned();
    let (boot, now) = (listens::boot_id(), boottime_ms().to_string());
    args.extend(["--history", &history, "--boot", &boot, "--boot-ms", &now]);
    let heard = listens::hand_over(&places.data).map(|p| p.to_string_lossy().into_owned());
    if let Some(heard) = &heard {
        args.extend(["--listens", heard]);
    }
    let stars = stars.map(|(own, came)| (own.to_string_lossy(), came.to_string_lossy()));
    if let Some((own, came)) = &stars {
        args.extend(["--stars", own, "--stars-out", came]);
    }
    let photos = photos.map(Path::to_string_lossy);
    if let Some(photos) = &photos {
        args.extend(["--photos", photos]);
    }
    MusicSync::start(program, &args)
}
