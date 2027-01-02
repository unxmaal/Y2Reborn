//! Podcast subscriptions: asking the feeds, downloading and deleting episodes, one job after the
//! other on a thread of its own. An address is in no log line and no message: only the show's name.
use crate::*;
use reborn_core::feed;
use reborn_core::platform::SdCard;
use reborn_core::subscriptions::{episode_number, Download, Known, Subscriptions};
use reborn_core::PodcastRequest;
use reborn_platform::music_sync::{clock_trusted, CLOCK};
use reborn_platform::party::{Answer, For, Need, Party};
use reborn_platform::podcasts::{self, Body, Cancel, Failure, Here, Net, Wanted, Whose};
use reborn_platform::power::AwakeReason;
use reborn_platform::sd_window::{Ask, SdWindow};
use reborn_ui::podcasts::{Episode, PodcastsView, Show};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, TryRecvError};

#[path = "podcasts_auto.rs"]
mod auto;

const FILE: &str = "state/podcasts.json";
const OTHER_CARD: &str = "The SD card with this episode isn't in the player.";
const MB: u64 = 1_000_000;
/// The largest episode, what always stays free, and all downloads together.
const MAX_EPISODE: u64 = 1000 * MB;
const KEEP_FREE: u64 = 500 * MB;
/// How often a download looks whether that is still so.
const ROOM_EVERY: u64 = 4 * MB;
const MAX_DOWNLOADS: u64 = 4000 * MB;
const MAX_WAITING: usize = 50;
const CARD_BUSY: &str = "The SD card can't be changed right now.";

pub(crate) struct Places {
    pub net: Net,
    pub window: Ask,
    pub clock: PathBuf,
    pub free: fn(&Path) -> Result<u64, String>,
    /// Whether the computer has the card.
    pub lent: fn() -> bool,
}
impl Default for Places {
    fn default() -> Self {
        Self {
            net: Net::default(),
            window: client::sd_write_window,
            clock: CLOCK.into(),
            free: reborn_platform::free_bytes,
            lent: reborn_platform::storage::sd_lent,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Want {
    /// Subscribe to an address, with the name a list gives it.
    Add(String, String),
    /// Ask a show's feed.
    News(String),
    /// A show's episode, by its number.
    Get(String, u32),
    Delete(Vec<Download>),
    /// Heard ones, which the player deletes by itself: no word when it can not.
    Tidy(Vec<Download>),
    /// A list of feeds that was read.
    DeleteList(PathBuf),
}
enum Told {
    Feed(Result<(Option<feed::Feed>, podcasts::Got), Failure>),
    /// What came of it, and the heard ones deleted for it.
    Saved(Result<Download, Failure>, Vec<PathBuf>),
    Deleted(Vec<PathBuf>),
}
struct Run {
    want: Want,
    cancel: Cancel,
    told: Receiver<Told>,
    bytes: Arc<AtomicU64>,
}

#[derive(Default)]
pub(crate) struct Podcasts {
    pub places: Places,
    pub subs: Option<Subscriptions>,
    waiting: VecDeque<Want>,
    run: Option<Run>,
    /// The job that waits for the card, and its window.
    opening: Option<(Want, SdWindow)>,
    window: Option<SdWindow>,
    party: bool,
    page: bool,
    /// A new file has to get into the library.
    scan: bool,
    added: usize,
    failed: usize,
    new: usize,
    asked_by_owner: bool,
    shown: Option<Instant>,
    lists: Vec<PathBuf>,
    /// What the player asked for by itself: it goes without a word.
    auto: Vec<Want>,
    /// Nothing is begun by itself before.
    pub auto_at: Option<Instant>,
}
thread_local! {
    pub(crate) static PODCASTS: RefCell<Podcasts> = RefCell::default();
}

impl Podcasts {
    fn busy(&self) -> bool {
        self.run.is_some() || self.opening.is_some() || !self.waiting.is_empty()
    }
    fn cancel(&mut self) {
        self.waiting.clear();
        self.opening = None;
        self.forget_auto();
        if let Some(run) = &self.run {
            run.cancel.cancel();
        }
    }
    fn now(&self) -> Option<&Want> {
        let opening = self.opening.as_ref().map(|(want, _)| want);
        self.run.as_ref().map(|r| &r.want).or(opening)
    }
    fn is_wanted(&self, want: &Want) -> bool {
        self.now() == Some(want) || self.waiting.contains(want)
    }
    fn state(&self, key: &str, e: &Known) -> Option<String> {
        let want = Want::Get(key.to_owned(), episode_number(e));
        if self.now() != Some(&want) {
            return self.waiting.contains(&want).then(|| "Waiting".into());
        }
        let done = self.run.as_ref().map_or(0, |r| r.bytes.load(Relaxed)) / MB;
        let of = e.bytes.map_or(0, |b| b / MB);
        Some(if of > done {
            format!("{done} of {of} MB")
        } else {
            format!("{done} MB so far")
        })
    }
}

/// Keeps the player awake, with Wi-Fi, while a job runs.
struct Awake;
impl Party for Awake {
    fn need(&self, _: Instant) -> Option<Need> {
        PODCASTS.with_borrow(Podcasts::busy).then(|| Need {
            keep_wifi: true,
            ..Need::open(AwakeReason::Busy)
        })
    }
    fn audible(&self, _: Instant) -> bool {
        false
    }
    fn begin(&mut self, _: For, _: Instant) {
        PODCASTS.with_borrow_mut(Podcasts::cancel);
    }
    fn poll(&mut self) -> Answer {
        Answer::Ready
    }
    fn resume(&mut self) {}
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs() as i64)
}

impl Runtime {
    fn subs<R>(&self, read: impl FnOnce(&mut Subscriptions) -> R) -> R {
        let path = self.root.join(FILE);
        PODCASTS.with_borrow_mut(|p| {
            read(p.subs.get_or_insert_with(|| {
                reborn_core::copies::load(&path, Subscriptions::read).unwrap_or_default()
            }))
        })
    }
    /// Write the subscriptions; called only where something changed.
    fn write_podcasts(&self) {
        let path = self.root.join(FILE);
        let written = self.subs(|s| {
            let worth = !s.feeds.is_empty();
            let bytes = s.write()?;
            reborn_core::copies::save(&path, &bytes, |b| Subscriptions::read(b).map(|_| worth))
                .map_err(|e| e.to_string())
        });
        if let Err(error) = written {
            self.podcast_log(
                Level::Warn,
                "podcasts_write_failed",
                json!({"error": error}),
            );
        }
    }
    fn podcast_log(&self, level: Level, event: &str, fields: serde_json::Value) {
        self.log
            .emit(level, "library", event, "Podcasts", None, fields);
    }

    pub(crate) fn podcast_request(&mut self, request: PodcastRequest) {
        match request {
            PodcastRequest::ByItself(show, on) => self.podcast_by_itself(&show, on),
            PodcastRequest::Update => {
                let online = self.wifi_connected();
                PODCASTS.with_borrow_mut(Podcasts::news_are_the_owners);
                PODCASTS.with_borrow_mut(|p| p.asked_by_owner = online);
                self.ask_feeds();
            }
            PodcastRequest::Add(url) => self.podcast_want(Want::Add(String::new(), url.0)),
            PodcastRequest::Read(path) => self.read_podcast_list(path),
            PodcastRequest::DeleteList(path) => self.podcast_want(Want::DeleteList(path)),
            PodcastRequest::Get(show, number) => {
                let want = Want::Get(show, number);
                if PODCASTS.with_borrow(|p| p.is_wanted(&want)) {
                    self.decline_podcasts(Some(&want));
                    PODCASTS.with_borrow_mut(|p| {
                        p.waiting.retain(|w| *w != want);
                        p.opening.take_if(|(w, _)| *w == want);
                        if let Some(run) = p.run.as_ref().filter(|r| r.want == want) {
                            run.cancel.cancel();
                        }
                    });
                } else {
                    self.podcast_want(want);
                }
            }
            PodcastRequest::Delete(path) => {
                let file = self.subs(|s| s.downloads().find(|d| d.path == path).cloned());
                if let Some(file) = file {
                    let here = self.podcasts_here();
                    if here.has(&file) || here.whose(&file) == Whose::There {
                        self.podcast_want(Want::Delete(vec![file]));
                    } else {
                        self.ui.flash(OTHER_CARD);
                    }
                }
            }
            PodcastRequest::Remove(show) => {
                let want = |w: &Want| matches!(w, Want::News(k) | Want::Get(k, _) if *k == show);
                PODCASTS.with_borrow_mut(|p| {
                    p.waiting.retain(|w| !want(w));
                    p.opening.take_if(|(w, _)| want(w));
                    if let Some(run) = p.run.as_ref().filter(|r| want(&r.want)) {
                        run.cancel.cancel();
                    }
                });
                if self.subs(|s| s.remove(&show)) {
                    self.write_podcasts();
                    // The copies hold its address.
                    self.forget_copies(FILE);
                    self.ui.flash("Podcast removed. Its files stay.");
                }
            }
            PodcastRequest::Cancel => {
                self.decline_podcasts(None);
                PODCASTS.with_borrow_mut(Podcasts::cancel);
            }
        }
        self.show_podcasts();
    }

    /// Every feed's news, when Wi-Fi is there.
    fn ask_feeds(&mut self) {
        let feeds: Vec<String> = self.subs(|s| s.feeds.iter().map(|f| f.key()).collect());
        for key in feeds {
            self.podcast_want(Want::News(key));
        }
    }

    fn read_podcast_list(&mut self, path: PathBuf) {
        let large = path
            .metadata()
            .map_or(true, |m| m.len() > feed::MAX_BYTES as u64);
        let read = (!large).then(|| fs::read(&path).ok()).flatten();
        let found = feed::list(&read.unwrap_or_default());
        if found.is_empty() {
            self.ui.flash("There is no podcast address in this file.");
            return;
        }
        for (name, url) in found {
            self.podcast_want(Want::Add(name, url));
        }
        if PODCASTS.with_borrow(Podcasts::busy) {
            Ui::ask_about_podcast_list(&mut self.model, &path);
        }
    }

    fn podcast_want(&mut self, want: Want) {
        let online = !matches!(want, Want::Delete(_) | Want::Tidy(_) | Want::DeleteList(_));
        if online && !self.wifi_connected() {
            self.ui.flash("Connect to Wi-Fi first.");
            return;
        }
        let full = PODCASTS.with_borrow_mut(|p| {
            // A list may hold 100 feeds, and they all are asked.
            let gets = p.waiting.iter().filter(|w| matches!(w, Want::Get(..)));
            if matches!(want, Want::Get(..)) && gets.count() >= MAX_WAITING {
                return true;
            }
            if !p.is_wanted(&want) {
                p.waiting.push_back(want);
            }
            false
        });
        if full {
            self.ui.flash("Too many episodes are waiting.");
        }
        self.podcasts_party();
    }
    fn podcasts_party(&mut self) {
        if !PODCASTS.with_borrow_mut(|p| std::mem::replace(&mut p.party, true)) {
            self.parties.add(Box::new(Awake));
        }
    }

    /// Where new episodes go: the card when there is one, else inside.
    fn podcast_root(&self) -> Result<PathBuf, &'static str> {
        let lent = PODCASTS.with_borrow(|p| p.places.lent);
        let card = self
            .model
            .sources
            .iter()
            .find(|s| s.online && matches!(s.kind, reborn_core::MediaSource::SdCard(_)));
        match (card, &self.model.platform.snapshot.storage.sd) {
            _ if lent() => Err("The computer has the SD card."),
            (Some(card), _) => Ok(card.root.clone()),
            (None, SdCard::Absent) => Ok(self.model.settings.music_directory.clone()),
            _ => Err("The SD card isn't ready."),
        }
    }
    /// The storages as the thread and the list take them.
    fn podcasts_here(&self) -> Here {
        let card = self.model.sources.iter().find_map(|s| match &s.kind {
            reborn_core::MediaSource::SdCard(id) if s.online => {
                // Without an identity it goes by the slot, which every card has.
                let id = Some(id.clone()).filter(|id| !id.starts_with("device:"));
                Some((s.root.clone(), id))
            }
            _ => None,
        });
        Here {
            inside: self.model.settings.music_directory.clone(),
            card,
        }
    }
    fn card_online(&self) -> bool {
        let card = |s: &reborn_core::Source| matches!(s.kind, reborn_core::MediaSource::SdCard(_));
        self.model.sources.iter().any(|s| s.online && card(s))
    }
    fn on_card(&self, path: &Path) -> bool {
        let card = |s: &&reborn_core::Source| matches!(s.kind, reborn_core::MediaSource::SdCard(_));
        let mut cards = self.model.sources.iter().filter(card);
        cards.any(|s| path.starts_with(&s.root))
    }

    /// Once a tick.
    pub(crate) fn podcasts_tick(&mut self) {
        let page = self.model.screen == Screen::Audiobooks
            && reborn_ui::podcasts::is_podcasts(&self.model.navigation.filter);
        let was = PODCASTS.with_borrow_mut(|p| std::mem::replace(&mut p.page, page));
        if page && !was {
            self.podcasts_opened();
        }
        self.podcasts_auto_tick();
        if !PODCASTS.with_borrow(Podcasts::busy) {
            if PODCASTS.with_borrow(|p| p.scan) && !self.model.library.scanning {
                PODCASTS.with_borrow_mut(|p| p.scan = false);
                // The changed folders only, and without a word over what was just told.
                self.model.apply(Event::LibraryScanStarted);
                if let Err(error) = self.scanner.scan(self.model.sources.clone()) {
                    self.model.apply(Event::LibraryScanFailed(error));
                }
            }
            return;
        }
        self.podcast_answer();
        self.podcast_opening();
        self.podcast_next();
        let old = |at: Instant| at.elapsed() >= Duration::from_secs(1);
        // The last job may have ended without an answer: the page must not go on saying so.
        if !PODCASTS.with_borrow(Podcasts::busy) {
            self.show_podcasts();
        } else if page && PODCASTS.with_borrow(|p| p.shown.is_none_or(old)) {
            self.show_podcast_progress();
        }
    }

    /// Podcasts is on the screen: old downloads go, and the feeds are asked if that costs nothing
    /// but the asking: Wi-Fi is connected, and the last time is an hour ago.
    fn podcasts_opened(&mut self) {
        let lists = self.podcast_lists();
        PODCASTS.with_borrow_mut(|p| p.lists = lists);
        self.tidy_podcasts();
        if self.wifi_connected() && self.subs(|s| s.due(now())) {
            // Also when none answers: not again at each opening.
            self.subs(|s| s.asked = now());
            self.ask_feeds();
        }
        self.show_podcasts();
    }
    /// Downloads heard a day ago go.
    fn tidy_podcasts(&mut self) {
        self.forget_missing_podcasts();
        // The card's in a job of their own: it alone waits for a write window. Out of the player or
        // with the computer it is left alone.
        let card_here = self.card_online() && !PODCASTS.with_borrow(|p| p.places.lent)();
        let here = self.podcasts_here();
        let old = self.played_podcasts().into_iter();
        let old = old.filter(|d| here.whose(d) != Whose::Away);
        let (card, inside): (Vec<_>, Vec<_>) = old.partition(|d| self.on_card(&d.path));
        let card = if card_here { card } else { vec![] };
        for old in [inside, card].into_iter().filter(|old| !old.is_empty()) {
            self.podcast_want(Want::Tidy(old));
        }
    }
    /// Downloads somebody else deleted can be fetched again, and one whose card was not noted is
    /// told by its file which card it is on.
    fn forget_missing_podcasts(&self) {
        let here = self.podcasts_here();
        let (root, card) = here.card.clone().unwrap_or_default();
        let pick = |want: &dyn Fn(&Download) -> bool| -> Vec<PathBuf> {
            self.subs(|s| {
                let these = s.downloads().filter(|d| want(d));
                these.map(|d| d.path.clone()).collect()
            })
        };
        let gone = pick(&|d| here.lacks(d));
        let known = pick(&|d| {
            let unsaid = d.card.is_none() && card.is_some();
            unsaid && d.path.starts_with(&root) && here.has(d)
        });
        if gone.is_empty() && known.is_empty() {
            return;
        }
        self.subs(|s| {
            gone.iter().for_each(|path| s.let_go(path));
            let files = s.feeds.iter_mut().flat_map(|f| &mut f.episodes);
            for file in files.filter_map(|e| e.file.as_mut()) {
                if known.contains(&file.path) {
                    file.card.clone_from(&card);
                }
            }
        });
        self.write_podcasts();
    }
    fn podcast_lists(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for root in self.storage_roots() {
            let entries = fs::read_dir(root.join("Podcasts")).into_iter().flatten();
            found.extend(entries.flatten().map(|e| e.path()).filter(|p| {
                let ending = p.extension().map(|e| e.to_ascii_lowercase());
                ending.is_some_and(|e| e == "opml" || e == "txt") && p.is_file()
            }));
        }
        found.sort();
        found.truncate(10);
        found
    }

    /// The downloads that may go: finished a day ago, without a star, not playing.
    pub(crate) fn played_podcasts(&self) -> Vec<Download> {
        let clock = PODCASTS.with_borrow(|p| clock_trusted(&p.places.clock));
        if !self.model.settings.podcasts_delete_played || !clock {
            return vec![];
        }
        self.finished_podcasts(|finished, s| s.played(now(), finished))
    }
    fn finished_podcasts(
        &self,
        pick: impl FnOnce(&dyn Fn(&Path) -> Option<i64>, &Subscriptions) -> Vec<Download>,
    ) -> Vec<Download> {
        let m = &self.model;
        let playing = m.current().map(|t| t.path.as_path());
        self.subs(|s| {
            // The few finished ones first, then the library once, by size: it may hold 120,000.
            let own: HashMap<&OsStr, u64> = s
                .downloads()
                .map(|d| (d.path.as_os_str(), d.bytes))
                .collect();
            let places = m.library.shelf.books.values().filter(|p| p.finished);
            let mut heard: HashMap<&OsStr, i64> = places
                .map(|p| (p.part_path.as_os_str(), p.updated))
                .filter(|(path, _)| own.contains_key(path))
                .collect();
            let mut sizes: Vec<u64> = heard.keys().map(|path| own[path]).collect();
            sizes.sort_unstable();
            let tracks = if sizes.is_empty() {
                &[]
            } else {
                &m.library.tracks[..]
            };
            let free: HashSet<&OsStr> = tracks
                .iter()
                .filter(|t| sizes.binary_search(&t.size).is_ok())
                .filter(|t| heard.contains_key(t.path.as_os_str()))
                .filter(|t| m.marks.stars(t) == 0 && playing != Some(&t.path))
                .map(|t| t.path.as_os_str())
                .collect();
            heard.retain(|path, _| free.contains(path));
            pick(&|path| heard.get(path.as_os_str()).copied(), s)
        })
    }

    fn podcast_answer(&mut self) {
        let answer = PODCASTS.with_borrow_mut(|p| {
            let answer = match p.run.as_ref()?.told.try_recv() {
                Ok(told) => Some(told),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
            };
            p.window = None;
            p.run.take().map(|run| (run.want, answer))
        });
        let Some((want, answer)) = answer else {
            return;
        };
        let auto = PODCASTS.with_borrow_mut(|p| p.take_auto(&want));
        match (want, answer) {
            (Want::Get(key, number), Some(Told::Saved(result, gone))) if auto => {
                self.podcasts_gone(&gone);
                self.podcast_came(&key, number, result);
            }
            (Want::Add(name, url), Some(Told::Feed(result))) => {
                self.podcast_added(&name, &url, result)
            }
            (Want::News(key), Some(Told::Feed(result))) => self.podcast_news(&key, result, auto),
            (Want::Get(key, number), Some(Told::Saved(result, gone))) => {
                self.podcasts_gone(&gone);
                self.podcast_saved(&key, number, result);
            }
            (Want::Delete(_) | Want::Tidy(_), Some(Told::Deleted(gone))) => {
                self.podcasts_gone(&gone);
            }
            (Want::DeleteList(_), Some(_)) => {
                let lists = self.podcast_lists();
                PODCASTS.with_borrow_mut(|p| p.lists = lists);
            }
            _ => self.podcast_log(Level::Warn, "podcasts_job_died", json!({})),
        }
        if !PODCASTS.with_borrow(Podcasts::busy) {
            self.podcasts_done();
        }
        self.show_podcasts();
    }

    fn podcasts_gone(&mut self, gone: &[PathBuf]) {
        if gone.is_empty() {
            return;
        }
        self.subs(|s| gone.iter().for_each(|path| s.let_go(path)));
        self.write_podcasts();
        self.podcast_log(
            Level::Info,
            "podcasts_deleted",
            json!({"files": gone.len()}),
        );
        PODCASTS.with_borrow_mut(|p| p.scan = true);
    }

    /// The last job is through: what came of the feeds, once.
    fn podcasts_done(&mut self) {
        let (added, failed, new, asked) = PODCASTS.with_borrow_mut(|p| {
            let take = std::mem::take::<usize>;
            let asked = std::mem::take(&mut p.asked_by_owner);
            (
                take(&mut p.added),
                take(&mut p.failed),
                take(&mut p.new),
                asked,
            )
        });
        let count = |n, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let mut said = Vec::new();
        if added > 0 {
            said.push(format!("{} added", count(added, "podcast")));
        } else if new > 0 {
            said.push(count(new, "new episode"));
        } else if asked && failed == 0 {
            said.push("No new episodes".into());
        }
        if failed > 0 && (added > 0 || asked) {
            said.push(format!("{} didn't answer", count(failed, "podcast")));
        }
        if !said.is_empty() {
            self.ui.flash(said.join(", "));
        }
    }

    fn podcast_failed(&mut self, event: &str, show: &str, failure: Failure) {
        if failure == Failure::Cancelled {
            return;
        }
        self.podcast_log(
            Level::Warn,
            event,
            json!({"show": show, "why": format!("{failure:?}")}),
        );
    }
    fn podcast_reason(&self, failure: Failure) -> &'static str {
        failure.text(PODCASTS.with_borrow(|p| clock_trusted(&p.places.clock)))
    }

    fn podcast_added(
        &mut self,
        name: &str,
        url: &str,
        result: Result<(Option<feed::Feed>, podcasts::Got), Failure>,
    ) {
        let more = PODCASTS.with_borrow(Podcasts::busy);
        let (feed, got) = match result {
            Ok((Some(feed), got)) => (feed, got),
            other => {
                let failure = other.err().unwrap_or(Failure::NoFeed);
                self.podcast_failed("podcast_not_added", name, failure);
                let alone = !more && PODCASTS.with_borrow(|p| p.added + p.failed == 0);
                if !alone {
                    PODCASTS.with_borrow_mut(|p| p.failed += 1);
                } else if failure != Failure::Cancelled {
                    self.ui.flash(self.podcast_reason(failure));
                }
                return;
            }
        };
        let name = if name.is_empty() { &feed.title } else { name }.to_owned();
        let added: Result<(), &str> = self.subs(|s| {
            let key = s.subscribe(&name, url)?;
            if let Some(show) = s.get_mut(&key) {
                show.home = got.home;
                show.looked = now();
                show.merge(feed, &got.etag);
            }
            Ok(())
        });
        match added {
            Ok(()) => {
                PODCASTS.with_borrow_mut(|p| p.added += 1);
                self.write_podcasts();
            }
            Err(why) if !more => self.ui.flash(why),
            Err(_) => {}
        }
    }

    fn podcast_news(
        &mut self,
        key: &str,
        result: Result<(Option<feed::Feed>, podcasts::Got), Failure>,
        auto: bool,
    ) {
        if !matches!(result, Err(Failure::Cancelled)) {
            self.subs(|s| s.get_mut(key).into_iter().for_each(|f| f.looked = now()));
        } else if auto {
            self.podcasts_auto_pause();
        }
        match result {
            Ok((feed, got)) => {
                let new = self.subs(|s| {
                    if !auto {
                        s.asked = now();
                    }
                    let show = s.get_mut(key)?;
                    show.home = got.home;
                    Some(feed.map_or(0, |feed| show.merge(feed, &got.etag)))
                });
                let new = new.filter(|_| !auto).unwrap_or(0);
                PODCASTS.with_borrow_mut(|p| p.new += new);
                // One write for all feeds, unless the player is stopped before.
                if !PODCASTS.with_borrow(|p| p.waiting.iter().any(|w| matches!(w, Want::News(_)))) {
                    self.write_podcasts();
                }
            }
            Err(failure) => {
                self.podcast_failed("podcast_not_asked", key, failure);
                PODCASTS.with_borrow_mut(|p| p.failed += usize::from(!auto));
            }
        }
    }

    fn podcast_saved(&mut self, key: &str, number: u32, result: Result<Download, Failure>) {
        let file = match result {
            Ok(file) => Download { at: now(), ..file },
            Err(failure) => {
                self.podcast_failed("episode_not_saved", key, failure);
                if failure == Failure::Full {
                    PODCASTS.with_borrow_mut(|p| p.waiting.retain(|w| !matches!(w, Want::Get(..))));
                }
                if failure != Failure::Cancelled {
                    self.ui.flash(self.podcast_reason(failure));
                }
                return;
            }
        };
        self.podcast_log(
            Level::Info,
            "episode_saved",
            json!({"show": key, "bytes": file.bytes}),
        );
        let deletes = self.model.settings.podcasts_delete_played;
        let first = self.subs(|s| {
            let show = s.get_mut(key);
            let mut episodes = show.into_iter().flat_map(|f| &mut f.episodes);
            if let Some(e) = episodes.find(|e| episode_number(e) == number) {
                e.file = Some(file);
            }
            deletes && !std::mem::replace(&mut s.told, true)
        });
        self.write_podcasts();
        PODCASTS.with_borrow_mut(|p| p.scan = true);
        if first {
            self.ui.flash(
                "Downloads you have heard are deleted after a day. Podcasts has a switch for it.",
            );
            self.ui.notice_until = Some(Instant::now() + Duration::from_secs(8));
        }
    }

    /// Start the job that waited for the card.
    fn podcast_opening(&mut self) {
        let answer = PODCASTS.with_borrow_mut(|p| {
            let answer = p.opening.as_ref()?.1.answer()?;
            let (want, window) = p.opening.take()?;
            Some((want, window, answer))
        });
        match answer {
            Some((want, window, Ok(()))) => {
                PODCASTS.with_borrow_mut(|p| p.window = Some(window));
                self.podcast_start(want);
            }
            Some((want, ..)) => self.podcast_card_refused(&want, CARD_BUSY),
            None => {}
        }
    }

    /// The card can't be written: what waits for it is dropped, the feeds are still asked.
    fn podcast_card_refused(&mut self, want: &Want, why: &str) {
        if PODCASTS.with_borrow_mut(|p| p.take_auto(want)) {
            self.podcasts_auto_pause();
            if !PODCASTS.with_borrow(Podcasts::busy) {
                self.podcasts_done();
            }
            return self.show_podcasts();
        }
        let done = PODCASTS.with_borrow_mut(|p| {
            p.waiting
                .retain(|w| matches!(w, Want::Add(..) | Want::News(_)));
            !p.busy()
        });
        if done {
            self.podcasts_done();
        }
        if !matches!(want, Want::Tidy(_)) {
            self.ui.flash(why);
        }
        self.show_podcasts();
    }

    fn podcast_next(&mut self) {
        let next = PODCASTS.with_borrow_mut(|p| {
            let idle = p.run.is_none() && p.opening.is_none();
            idle.then(|| p.waiting.pop_front()).flatten()
        });
        let Some(want) = next else {
            return;
        };
        let place = match &want {
            Want::Get(..) => match self.podcast_root() {
                Ok(root) => Some(root),
                Err(why) => return self.podcast_card_refused(&want, why),
            },
            Want::Delete(files) | Want::Tidy(files) => files.first().map(|f| f.path.clone()),
            Want::DeleteList(path) => Some(path.clone()),
            Want::Add(..) | Want::News(_) => None,
        };
        if !place.is_some_and(|path| self.on_card(&path)) {
            self.podcast_start(want);
            return;
        }
        let ask = PODCASTS.with_borrow(|p| p.places.window);
        match SdWindow::open(ask) {
            Ok(window) => PODCASTS.with_borrow_mut(|p| p.opening = Some((want, window))),
            Err(_) => self.podcast_card_refused(&want, CARD_BUSY),
        }
    }

    fn podcast_start(&mut self, want: Want) {
        let cancel = Cancel::default();
        let bytes = Arc::new(AtomicU64::new(0));
        let Some(job) = self.podcast_job(&want, cancel.clone(), bytes.clone()) else {
            PODCASTS.with_borrow_mut(|p| p.window = None);
            if !PODCASTS.with_borrow(Podcasts::busy) {
                self.podcasts_done();
            }
            self.show_podcasts();
            return;
        };
        let (tell, told) = channel();
        let started = std::thread::Builder::new()
            .name("podcasts".into())
            .spawn(move || {
                reborn_platform::lower_thread_priority();
                let _ = tell.send(job());
            });
        PODCASTS.with_borrow_mut(|p| {
            p.window.take_if(|_| started.is_err());
            p.run = started.is_ok().then_some(Run {
                want,
                cancel,
                told,
                bytes,
            });
        });
        self.show_podcasts();
    }

    /// What the thread does for `want`; nothing when it is no longer possible.
    fn podcast_job(
        &mut self,
        want: &Want,
        cancel: Cancel,
        bytes: Arc<AtomicU64>,
    ) -> Option<Box<dyn FnOnce() -> Told + Send>> {
        let net = PODCASTS.with_borrow(|p| p.places.net);
        let stop = cancel.clone();
        let ask = |url: String, etag: String| -> Box<dyn FnOnce() -> Told + Send> {
            Box::new(move || Told::Feed(ask_feed(net, &url, &etag, &stop)))
        };
        match want {
            Want::Add(_, url) => Some(ask(url.clone(), String::new())),
            Want::News(key) => {
                let (url, etag) =
                    self.subs(|s| s.get(key).map(|f| (f.url.clone(), f.etag.clone())))?;
                Some(ask(url, etag))
            }
            Want::Delete(files) | Want::Tidy(files) => {
                let files = files.clone();
                let here = self.podcasts_here();
                Some(Box::new(move || {
                    Told::Deleted(podcasts::delete(&files, &here))
                }))
            }
            Want::DeleteList(path) => {
                let path = path.clone();
                Some(Box::new(move || {
                    let gone = fs::remove_file(&path).is_ok();
                    Told::Deleted(gone.then_some(path).into_iter().collect())
                }))
            }
            Want::Get(key, number) => {
                let (folder, home, e) = self.subs(|s| {
                    let show = s.get(key)?;
                    let e = show
                        .episodes
                        .iter()
                        .find(|e| episode_number(e) == *number)?;
                    let home = show.home.then(|| podcasts::host(&show.url)).flatten();
                    e.file
                        .is_none()
                        .then(|| (show.folder.clone(), home, e.clone()))
                })?;
                let root = self.podcast_root().ok()?;
                let here = self.podcasts_here();
                let card = here.card.as_ref().filter(|(at, _)| *at == root);
                let card = card.and_then(|(_, id)| id.clone());
                let free = PODCASTS.with_borrow(|p| p.places.free);
                let used: u64 = self.subs(|s| s.downloads().map(|d| d.bytes).sum());
                let auto = PODCASTS.with_borrow(|p| p.auto.contains(want));
                let limit = if auto {
                    self.subs(|s| s.auto_room())
                } else {
                    u64::MAX
                };
                let need = e.bytes.unwrap_or(0).max(MB);
                let fits = free(&root).is_ok_and(|free| room(free, used) >= need);
                let old = if fits || need > MAX_EPISODE {
                    vec![]
                } else {
                    self.podcasts_for_room(&root)
                };
                let (folder, name) = (
                    root.join("Podcasts").join(folder),
                    reborn_core::subscriptions::episode_file(&e),
                );
                Some(Box::new(move || {
                    let refused = |why| Told::Saved(Err(why), vec![]);
                    if need > MAX_EPISODE {
                        return refused(Failure::TooBig);
                    }
                    let Ok(there) = free(&root) else {
                        return refused(Failure::Storage);
                    };
                    let (mut gone, mut most) = (vec![], room(there, used));
                    if most < need {
                        // Nothing goes unless the episode fits then.
                        let all: u64 = old.iter().map(|d| d.bytes).sum();
                        let then = room(there.saturating_add(all), used.saturating_sub(all));
                        if then.min(limit) < need {
                            return refused(Failure::Full);
                        }
                        gone = podcasts::delete(&old, &here);
                        let less = old.iter().filter(|d| gone.contains(&d.path));
                        let less: u64 = less.map(|d| d.bytes).sum();
                        most = room(free(&root).unwrap_or(0), used.saturating_sub(less));
                    }
                    most = most.min(limit);
                    if most < need {
                        return Told::Saved(Err(Failure::Full), gone);
                    }
                    let wanted = Wanted {
                        url: &e.url,
                        typed: home.as_deref(),
                        etag: "",
                        most,
                        episode: true,
                        within: 0,
                    };
                    // Others write to the same storage meanwhile.
                    let (mut checked, mut full) = (None, false);
                    let mut progress = |n: u64| {
                        bytes.store(n, Relaxed);
                        if checked.is_none_or(|at| n >= at + ROOM_EVERY) {
                            checked = Some(n);
                            if free(&root).is_ok_and(|free| free < KEEP_FREE) {
                                full = true;
                                cancel.cancel();
                            }
                        }
                    };
                    let saved =
                        podcasts::save(net, &wanted, &folder, &name, &cancel, &mut progress);
                    let saved = saved.map(|file| Download { card, ..file });
                    let saved = match saved {
                        Err(_) if full => Err(Failure::Full),
                        // It was whole before the stop was seen.
                        Ok(file) if full => {
                            podcasts::delete(&[file], &here);
                            Err(Failure::Full)
                        }
                        saved => saved,
                    };
                    Told::Saved(saved, gone)
                }))
            }
        }
    }

    /// The heard downloads that may go when there is no room; the thread deletes them.
    fn podcasts_for_room(&self, root: &Path) -> Vec<Download> {
        if !self.model.settings.podcasts_delete_played {
            return vec![];
        }
        let here = self.podcasts_here();
        self.finished_podcasts(|finished, s| {
            let done = s.downloads().filter(|d| finished(&d.path).is_some());
            let done = done.filter(|d| here.has(d));
            // The window that is open is for the card of `root`.
            done.filter(|d| d.path.starts_with(root)).cloned().collect()
        })
    }

    /// The card is gone or asked for: no file on it stays open.
    pub(crate) fn podcasts_leave_card(&mut self) {
        PODCASTS.with_borrow_mut(|p| {
            if p.window.is_some() || p.opening.is_some() {
                p.cancel();
            }
        });
    }

    /// Only the running episode's line, once a second: all shows are up to 20,000 episodes.
    pub(crate) fn show_podcast_progress(&mut self) {
        let now = PODCASTS.with_borrow_mut(|p| {
            p.shown = Some(Instant::now());
            let Some(Want::Get(key, number)) = p.now() else {
                return None;
            };
            let show = p.subs.as_ref()?.get(key)?;
            let e = show
                .episodes
                .iter()
                .find(|e| episode_number(e) == *number)?;
            Some((key.clone(), *number, p.state(key, e)))
        });
        let Some((key, number, state)) = now else {
            return;
        };
        let mut shows = self.ui.podcasts.shows.iter_mut();
        let show = shows.find(|s| s.key == key).into_iter();
        let mut episodes = show.flat_map(|s| &mut s.episodes);
        if let Some(e) = episodes.find(|e| e.number == number && e.state != state) {
            e.state = state;
            self.ui.podcasts.revision += 1;
            self.dirty.mark_render();
        }
    }

    pub(crate) fn show_podcasts(&mut self) {
        self.subs(|_| ());
        PODCASTS.with_borrow_mut(|p| p.shown = Some(Instant::now()));
        let view = PODCASTS.with_borrow(|p| {
            let episode = |key: &str, e: &Known| Episode {
                number: episode_number(e),
                title: e.title.clone(),
                published: e.published,
                seconds: e.seconds,
                bytes: e.bytes,
                path: e.file.as_ref().map(|f| f.path.clone()),
                state: p.state(key, e),
            };
            let shows = p.subs.iter().flat_map(|s| &s.feeds).map(|f| {
                let key = f.key();
                Show {
                    name: f.folder.clone(),
                    episodes: f.episodes.iter().map(|e| episode(&key, e)).collect(),
                    auto: f.auto,
                    key,
                }
            });
            let busy = match p.now().or(p.waiting.front()) {
                None => None,
                Some(Want::Add(..)) => Some("Adding podcasts…"),
                Some(Want::News(_)) => Some("Looking for new episodes…"),
                Some(Want::Get(..)) => Some("Downloading…"),
                Some(Want::Delete(_) | Want::Tidy(_) | Want::DeleteList(_)) => Some("Deleting…"),
            };
            PodcastsView {
                revision: self.ui.podcasts.revision,
                shows: shows.collect(),
                busy: busy.map(str::to_owned),
                lists: p.lists.clone(),
            }
        });
        if self.ui.podcasts != view {
            self.ui.podcasts = view;
            self.ui.podcasts.revision += 1;
            self.dirty.mark_render();
        }
    }
}

/// How large an episode may be, with `free` bytes left and `used` ones of downloads.
fn room(free: u64, used: u64) -> u64 {
    let most = MAX_DOWNLOADS.saturating_sub(used);
    MAX_EPISODE.min(free.saturating_sub(KEEP_FREE)).min(most)
}

fn ask_feed(
    net: Net,
    url: &str,
    etag: &str,
    cancel: &Cancel,
) -> Result<(Option<feed::Feed>, podcasts::Got), Failure> {
    let host = podcasts::host(url);
    let wanted = Wanted {
        url,
        // The owner typed it, or put it into a list.
        typed: host.as_deref(),
        etag,
        most: feed::MAX_BYTES as u64,
        episode: false,
        within: 60,
    };
    let mut bytes = Vec::new();
    let got = podcasts::fetch(net, &wanted, Body::Memory(&mut bytes), cancel, &mut |_| {})?;
    if got.unchanged {
        return Ok((None, got));
    }
    let feed = feed::read(&bytes).ok_or(Failure::NoFeed)?;
    Ok((Some(feed), got))
}
