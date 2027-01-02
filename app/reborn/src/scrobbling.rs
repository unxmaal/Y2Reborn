//! Scrobbling on the player: following plays (`reborn_core::scrobble`), the
//! queue and log on disk, and Last.fm (sign-in, Now Playing, sending).
//!
//! Nothing is recorded unless the listener chose it (a Last.fm account or the
//! scrobbler log). Network work runs in short worker threads that answer on a
//! channel; it never wakes the player and never keeps Wi-Fi up — plays wait
//! in the queue until the player is online anyway. No secret is ever logged.
use crate::Runtime;
use reborn_core::{
    scrobble::{play_of, Counted, Scrobble},
    LastFmRequest, PlaybackState,
};
use reborn_observability::Level;
use reborn_platform::{lastfm, scrobble as disk};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// How often a sign-in in progress asks whether it was approved, and for how
/// long (Last.fm's codes last an hour; the page gives up sooner).
const POLL_EVERY: Duration = Duration::from_secs(3);
const SIGN_IN_FOR: Duration = Duration::from_secs(15 * 60);
/// The player's own play history (Music's Recently Played and Most Played), under the root.
pub(crate) const PLAY_STATS: &str = "state/play-stats.json";
/// Plays counted before the clock was known, under the root.
pub(crate) const UNDATED: &str = "state/scrobbles-undated.jsonl";
/// That many at most.
pub(crate) const UNDATED_MAX: usize = 500;
/// Now Playing is announced again after a pause or a failed attempt, at most
/// this often for the same play (Last.fm drops it once the song's length has
/// passed since the announcement).
const ANNOUNCE_AGAIN_AFTER: Duration = Duration::from_secs(30);

pub enum Reply {
    Token(Result<(String, String), lastfm::Error>),
    /// From the password sign-in (`polled` false) or the approval poll.
    Session(Result<lastfm::Session, lastfm::Error>, bool),
    /// With the session it was sent with.
    Flushed(Result<u32, lastfm::Error>, lastfm::Session),
    /// For the play (queue occurrence, play number) it announced.
    NowPlaying(Result<(), lastfm::Error>, (u64, u64), lastfm::Session),
}

pub struct LastFm {
    client: Option<lastfm::Client>,
    session: Option<lastfm::Session>,
    session_path: PathBuf,
    /// A sign-in in progress: its code, approval address and start.
    token: Option<(String, String, Instant)>,
    next_poll: Instant,
    polling: bool,
    /// A token request, password sign-in or batch is running.
    busy: bool,
    flushing: bool,
    next_flush: Instant,
    failures: u32,
    waiting: usize,
    /// The play last announced as Now Playing (queue occurrence, play
    /// number) and when.
    announced: Option<((u64, u64), Instant)>,
    /// Paused since that announcement.
    paused_since: bool,
    /// The announcement failed for a passing reason; tried once more.
    announce_failed: bool,
    announce_retried: bool,
    replies: (Sender<Reply>, Receiver<Reply>),
}
impl LastFm {
    pub fn load(root: &Path) -> Self {
        let client = lastfm::app_credentials().map(lastfm::Client::new);
        let session_path = lastfm::session_path(root);
        Self {
            session: lastfm::load_session(&session_path),
            client,
            session_path,
            token: None,
            next_poll: Instant::now(),
            polling: false,
            busy: false,
            flushing: false,
            next_flush: Instant::now(),
            failures: 0,
            waiting: disk::Queue::new(root.join("state/scrobbles.jsonl")).len(),
            announced: None,
            paused_since: false,
            announce_failed: false,
            announce_retried: false,
            replies: channel(),
        }
    }
    /// `sent` is no longer valid: whether that ends the session of now.
    fn revoked(&mut self, sent: &lastfm::Session) -> bool {
        let ends = self.session.as_ref() == Some(sent);
        if ends {
            let _ = lastfm::invalidate_session(&self.session_path);
            self.session = None;
        }
        ends
    }
    /// An account to send to (and a key to send with).
    pub fn connected(&self) -> bool {
        self.client.is_some() && self.session.is_some()
    }
}

/// Whether to announce play `key` (queue occurrence, play number) as Now
/// Playing: another occurrence at once; the same one when it starts over or
/// `again` (after a pause or a failed attempt), at most every
/// `ANNOUNCE_AGAIN_AFTER` (a track change can look like a restart for a
/// moment, and the last announcement has not expired yet anyway).
fn announce_due(
    announced: Option<((u64, u64), Instant)>,
    key: (u64, u64),
    again: bool,
    now: Instant,
) -> bool {
    match announced {
        None => true,
        Some(((entry, number), at)) => {
            entry != key.0
                || ((number != key.1 || again)
                    && now.saturating_duration_since(at) >= ANNOUNCE_AGAIN_AFTER)
        }
    }
}

fn unix() -> Option<i64> {
    let now = std::time::UNIX_EPOCH.elapsed().ok()?;
    Some(now.as_secs() as i64)
}

impl Runtime {
    pub(crate) fn online(&self) -> bool {
        self.wifi_connected()
    }
    pub(crate) fn lastfm_client(&self) -> Option<lastfm::Client> {
        self.lastfm.client.clone()
    }
    pub(crate) fn lastfm_user(&self) -> Option<String> {
        self.lastfm.session.as_ref().map(|s| s.name.clone())
    }
    /// What Settings > Last.fm shows.
    pub(crate) fn lastfm_view(&mut self) {
        let l = &self.lastfm;
        let approval = l.token.as_ref().map(|(_, url, _)| url.clone());
        // The QR code is encoded once per sign-in, not on every render.
        let code = if approval == self.ui.lastfm.approval {
            self.ui.lastfm.code.clone()
        } else {
            approval
                .as_deref()
                .and_then(|url| reborn_ui::qr::encode(url.as_bytes()))
        };
        let view = reborn_ui::LastFmView {
            available: l.client.is_some(),
            reads: l.client.as_ref().is_some_and(|c| c.credentials.reads),
            user: l
                .session
                .as_ref()
                .filter(|_| l.client.is_some())
                .map(|s| s.name.clone()),
            waiting: l.waiting,
            approval,
            code,
            busy: l.busy || l.flushing,
        };
        if view != self.ui.lastfm {
            self.ui.lastfm = view;
            self.dirty.mark_render();
        }
    }
    /// The wall clock now, when Y2Linux says it can be trusted (checked at
    /// most every 30 s).
    pub(crate) fn trusted_unix(&mut self) -> Option<i64> {
        self.clock_checked().then(unix).flatten()
    }
    /// The wall clock now when it can date what is heard: trusted, or set by hand, or set from the
    /// network longer ago.
    pub(crate) fn dated_unix(&mut self) -> Option<i64> {
        (self.clock_checked() || self.clock_dates)
            .then(unix)
            .flatten()
    }
    /// Whether the clock is trusted.
    fn clock_checked(&mut self) -> bool {
        if let Some((at, trusted)) = self.clock_trusted {
            if at.elapsed() < Duration::from_secs(30) {
                return trusted;
            }
        }
        let trusted = disk::clock_trusted(&self.clock_status);
        self.clock_trusted = Some((Instant::now(), trusted));
        self.clock_dates = disk::clock_dates(&self.clock_status);
        trusted
    }
    fn current_entry(&self) -> Option<(u64, &reborn_core::Track)> {
        let position = self.model.queue_position;
        self.model
            .queue_entry_ids
            .get(position)
            .map(|e| e.0)
            .zip(self.model.queue.get(position))
    }
    /// Follow the play: once it counts, keep it for Last.fm and the log.
    /// Follows the song playing: a play that counts goes into the player's own history, and to
    /// Last.fm or the scrobbler log when the listener chose one.
    pub(crate) fn scrobble_tick(&mut self) {
        self.listens_tick();
        let wanted = self.model.settings.scrobble_log
            || (self.model.settings.lastfm_scrobble && self.lastfm.connected());
        self.drop_unwanted_undated();
        let now_ms = disk::boottime_ms();
        let unix = self.dated_unix();
        self.stamp_heard(now_ms, unix);
        self.model.smart.clock_is_set(unix.is_some());
        let playing = self.model.playback == PlaybackState::Playing;
        // Borrow the queue entry in place: this runs every frame.
        let position = self.model.queue_position;
        let current = self
            .model
            .queue_entry_ids
            .get(position)
            .map(|e| e.0)
            .zip(self.model.queue.get(position));
        if let Some(counted) =
            self.scrobbles
                .observe(current, playing, self.model.position_ms, now_ms, unix)
        {
            self.count_play(now_ms, unix);
            if wanted {
                match counted.stamp(now_ms, unix) {
                    Some(scrobble) => self.keep_scrobble(&scrobble, true),
                    None => self.keep_undated(counted),
                }
            }
        }
        self.listening_tick(now_ms, unix);
        let Some(unix) = unix.filter(|_| !self.scrobbles_undated.is_empty()) else {
            return;
        };
        let plays = std::mem::take(&mut self.scrobbles_undated);
        let boot = reborn_platform::listens::boot_id();
        let user = self.lastfm_user();
        for (scrobble, whose) in disk::date(plays, &boot, now_ms, unix) {
            self.keep_scrobble(&scrobble, whose.is_some() && whose == user);
        }
        let saved = self.undated_file.replace(&[]);
        self.undated_saved(saved);
    }
    /// A play with no time yet is kept with what will date it, also over a restart.
    fn keep_undated(&mut self, counted: Counted) {
        let Some(play) = counted.play else {
            return;
        };
        let undated = disk::Undated {
            play,
            boot: reborn_platform::listens::boot_id(),
            started_mono_ms: counted.started_mono_ms,
            user: self
                .lastfm_user()
                .filter(|_| self.model.settings.lastfm_scrobble),
        };
        if self.scrobbles_undated.len() >= UNDATED_MAX {
            self.scrobbles_undated.remove(0);
        }
        let saved = self.undated_file.push(&undated);
        self.undated_saved(saved);
        self.scrobbles_undated.push(undated);
    }
    /// Without the log only plays for Last.fm wait.
    fn drop_unwanted_undated(&mut self) {
        let settings = &self.model.settings;
        let (log, lastfm) = (settings.scrobble_log, settings.lastfm_scrobble);
        let before = self.scrobbles_undated.len();
        self.scrobbles_undated
            .retain(|p| log || (lastfm && p.user.is_some()));
        if self.scrobbles_undated.len() != before {
            let saved = self.undated_file.replace(&self.scrobbles_undated);
            self.undated_saved(saved);
        }
    }
    /// The account is gone: what waited for it is no one's.
    fn forget_undated_account(&mut self) {
        if self.scrobbles_undated.iter().all(|p| p.user.is_none()) {
            return;
        }
        for play in &mut self.scrobbles_undated {
            play.user = None;
        }
        let saved = self.undated_file.replace(&self.scrobbles_undated);
        self.undated_saved(saved);
        self.drop_unwanted_undated();
    }
    /// One line for a row of failures.
    fn undated_saved(&mut self, saved: std::io::Result<()>) {
        let failed = saved.is_err();
        if let (Err(e), false) = (saved, self.undated_failed) {
            self.log.emit(
                Level::Warn,
                "scrobble",
                "undated_failed",
                "Plays without a time not saved",
                None,
                json!({"error": e.to_string()}),
            );
        }
        self.undated_failed = failed;
    }
    /// The song playing counted: its play count and place in Recently Played.
    fn count_play(&mut self, now_ms: u64, unix: Option<i64>) {
        let Some(track) = self.model.current().cloned() else {
            return;
        };
        self.model.play_stats.record(&track);
        self.note_play(track.path, now_ms, unix);
        self.save_play_stats();
    }
    /// Play counts follow moved songs; called with the library read again, before it replaces the old one.
    pub(crate) fn follow_moved_songs(&mut self, tracks: &[reborn_core::Track]) {
        let was = &self.model.library.tracks;
        if self.model.play_stats.follow(tracks, was) {
            self.save_play_stats();
        }
        let was = &self.model.library.tracks;
        self.model.marks.follow(tracks, was);
        if self.model.marks.unsaved() {
            self.dirty.mark_persistence();
        }
    }
    pub(crate) fn save_play_stats(&mut self) {
        let saved = self.model.play_stats.save(&self.root.join(PLAY_STATS));
        // Owed to the next checkpoint; one line for a row of failures.
        if let (true, Err(e)) = (crate::heard::saved(saved.is_ok()), saved) {
            self.log.emit(
                Level::Warn,
                "library",
                "play_stats_failed",
                "Play history not saved",
                None,
                json!({"error": e.to_string()}),
            );
        }
    }
    /// `send`: also to Last.fm.
    fn keep_scrobble(&mut self, scrobble: &Scrobble, send: bool) {
        if self.model.settings.scrobble_log {
            let client = format!("Y2Reborn {}", env!("CARGO_PKG_VERSION"));
            if let Err(e) =
                disk::append_log(&self.model.settings.music_directory, &client, scrobble)
            {
                self.log.emit(
                    Level::Warn,
                    "scrobble",
                    "log_failed",
                    "Scrobbler log not written",
                    None,
                    json!({"error": e.to_string()}),
                );
            }
        }
        if send && self.model.settings.lastfm_scrobble && self.lastfm.connected() {
            match self.scrobble_queue.push(scrobble) {
                Ok(()) => {
                    self.lastfm.waiting += 1;
                    // Online: send it now; otherwise it waits for Wi-Fi.
                    if self.lastfm.failures == 0 {
                        self.lastfm.next_flush = Instant::now();
                    }
                    self.lastfm_view();
                }
                Err(e) => self.log.emit(
                    Level::Warn,
                    "scrobble",
                    "queue_failed",
                    "Scrobble not queued",
                    None,
                    json!({"error": e.to_string()}),
                ),
            }
        }
        self.log.emit(
            Level::Info,
            "scrobble",
            "counted",
            "Play counted",
            None,
            json!({"duration_s": scrobble.play.duration_s}),
        );
    }
    /// Run one request in its own thread; `false` when no thread could
    /// start (the caller clears its busy flag, nothing stays stuck).
    fn lastfm_spawn(&self, name: &str, job: impl FnOnce() -> Reply + Send + 'static) -> bool {
        let reply = self.lastfm.replies.0.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ = reply.send(job());
            })
            .is_ok()
    }
    /// Settings > Last.fm.
    pub(crate) fn lastfm_request(&mut self, request: LastFmRequest) -> Result<(), String> {
        let result = match request {
            LastFmRequest::Connect | LastFmRequest::Login { .. }
                if self.lastfm.client.is_none() =>
            {
                Err("This build has no Last.fm key".to_owned())
            }
            LastFmRequest::Connect | LastFmRequest::Login { .. } | LastFmRequest::SendNow
                if !self.online() =>
            {
                Err("Connect to Wi-Fi first".to_owned())
            }
            // One sign-in request at a time (a second press waits for it).
            LastFmRequest::Connect | LastFmRequest::Login { .. } if self.lastfm.busy => Ok(()),
            // Certificate checks need the right date.
            LastFmRequest::Connect | LastFmRequest::Login { .. }
                if self.trusted_unix().is_none() =>
            {
                Err("The clock isn't set yet; try again in a moment".to_owned())
            }
            LastFmRequest::Connect => {
                let client = self.lastfm.client.clone().ok_or("no key")?;
                self.lastfm.busy = self.lastfm_spawn("lastfm-token", move || {
                    Reply::Token(client.token().map(|t| {
                        let url = client.approval_url(&t);
                        (t, url)
                    }))
                });
                Ok(())
            }
            LastFmRequest::Login { username, password } => {
                let client = self.lastfm.client.clone().ok_or("no key")?;
                self.lastfm.busy = self.lastfm_spawn("lastfm-login", move || {
                    Reply::Session(client.mobile_session(&username, &password), false)
                });
                Ok(())
            }
            LastFmRequest::Cancel => {
                self.lastfm.token = None;
                Ok(())
            }
            LastFmRequest::SendNow if !self.lastfm.connected() => {
                Err("Connect to Last.fm first".to_owned())
            }
            LastFmRequest::SendNow => {
                self.lastfm.failures = 0;
                self.lastfm.next_flush = Instant::now();
                Ok(())
            }
            LastFmRequest::Disconnect => {
                self.lastfm_forget();
                self.ui.flash("Disconnected from Last.fm");
                Ok(())
            }
        };
        self.lastfm_view();
        result
    }
    /// Forget the account: its session and the plays waiting for it.
    pub(crate) fn lastfm_forget(&mut self) {
        if let Err(e) = lastfm::forget_session(&self.lastfm.session_path) {
            self.log.emit(
                Level::Warn,
                "lastfm",
                "forget_failed",
                "Last.fm session not removed",
                None,
                json!({"error": e.to_string()}),
            );
        }
        let _ = self.scrobble_queue.drop_first(usize::MAX);
        self.forget_undated_account();
        self.lastfm.session = None;
        self.lastfm.token = None;
        self.lastfm.waiting = 0;
        self.lastfm.failures = 0;
        self.lastfm.announced = None;
        self.lastfm.announce_failed = false;
        self.log.emit(
            Level::Info,
            "lastfm",
            "disconnected",
            "Last.fm disconnected",
            None,
            json!({}),
        );
        self.lastfm_view();
    }
    /// Replies, the approval poll, sending and Now Playing.
    pub(crate) fn lastfm_tick(&mut self) {
        let replies: Vec<Reply> = self.lastfm.replies.1.try_iter().collect();
        for reply in replies {
            self.lastfm_reply(reply);
        }
        let now = Instant::now();
        // Sign-in: ask whether the code was approved.
        // (Fields read in place: this runs every frame while signing in.)
        if let Some(started) = self.lastfm.token.as_ref().map(|t| t.2) {
            if started.elapsed() > SIGN_IN_FOR {
                self.lastfm.token = None;
                self.ui.flash("The Last.fm sign-in timed out");
                self.lastfm_view();
            } else if !self.lastfm.polling
                && now >= self.lastfm.next_poll
                && self.online()
                && self.trusted_unix().is_some()
            {
                let token = self.lastfm.token.as_ref().map(|t| t.0.clone());
                if let (Some(client), Some(token)) = (self.lastfm.client.clone(), token) {
                    self.lastfm.polling = self.lastfm_spawn("lastfm-poll", move || {
                        Reply::Session(client.session(&token), true)
                    });
                    if !self.lastfm.polling {
                        self.lastfm.next_poll = now + POLL_EVERY;
                    }
                }
            }
        }
        let playing = self.model.playback == PlaybackState::Playing;
        if !playing {
            self.lastfm.paused_since = true;
        }
        if !self.lastfm.connected() || !self.online() {
            return;
        }
        if playing && self.model.settings.lastfm_now_playing {
            self.announce_now_playing();
        }
        // Sending: whatever waits, with back-off after failures.
        if self.lastfm.waiting == 0
            || self.lastfm.flushing
            || now < self.lastfm.next_flush
            || !self.model.settings.lastfm_scrobble
        {
            return;
        }
        let Some(now_unix) = self.trusted_unix() else {
            return;
        };
        let (Some(client), Some(session)) =
            (self.lastfm.client.clone(), self.lastfm.session.clone())
        else {
            return;
        };
        let queue = self.scrobble_queue.clone();
        self.lastfm.flushing = self.lastfm_spawn("lastfm-send", move || {
            Reply::Flushed(lastfm::flush(&client, &session, &queue, now_unix), session)
        });
        if !self.lastfm.flushing {
            self.lastfm.next_flush = now + lastfm::backoff_spread(0);
        }
        self.lastfm_view();
    }
    /// Now Playing: once per play when it actually plays, and again after a
    /// pause or a failed attempt.
    fn announce_now_playing(&mut self) {
        let number = self.scrobbles.play_number();
        let Some((key, play)) = self
            .current_entry()
            .map(|(id, track)| ((id, number), track))
            .filter(|&(key, _)| {
                announce_due(
                    self.lastfm.announced,
                    key,
                    self.lastfm.paused_since || self.lastfm.announce_failed,
                    Instant::now(),
                )
            })
            // A song without its tags yet is looked at again.
            .and_then(|(key, track)| Some((key, play_of(track)?)))
        else {
            return;
        };
        // Requests wait for a trustworthy clock (certificate checks).
        if self.trusted_unix().is_none() {
            return;
        }
        let same = self.lastfm.announced.is_some_and(|(k, _)| k == key);
        self.lastfm.announce_retried = same && self.lastfm.announce_failed;
        self.lastfm.announce_failed = false;
        self.lastfm.paused_since = false;
        self.lastfm.announced = Some((key, Instant::now()));
        let (Some(client), Some(session)) =
            (self.lastfm.client.clone(), self.lastfm.session.clone())
        else {
            return;
        };
        let _ = self.lastfm_spawn("lastfm-now", move || {
            Reply::NowPlaying(client.now_playing(&session, &play), key, session)
        });
    }
    fn lastfm_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Token(result) => {
                self.lastfm.busy = false;
                match result {
                    Ok((token, url)) => {
                        self.lastfm.token = Some((token, url, Instant::now()));
                        self.lastfm.next_poll = Instant::now() + POLL_EVERY;
                    }
                    Err(e) => self.ui.flash(e.message()),
                }
            }
            Reply::Session(result, polled) => {
                if polled {
                    self.lastfm.polling = false;
                } else {
                    self.lastfm.busy = false;
                }
                match result {
                    Ok(session) => {
                        // Another account than the one the waiting plays
                        // belong to: they are not this listener's to send.
                        let owner = lastfm::account_of(&self.lastfm.session_path);
                        // (Dropped before the new sign-in is saved: a crash
                        // in between loses plays, never misdirects them.)
                        if owner.is_some_and(|o| o != session.name) {
                            let _ = self.scrobble_queue.drop_first(usize::MAX);
                            self.lastfm.waiting = 0;
                            self.forget_undated_account();
                        }
                        if let Err(e) = lastfm::save_session(&self.lastfm.session_path, &session) {
                            self.ui
                                .flash(format!("Couldn't save the Last.fm sign-in: {e}"));
                            return self.lastfm_view();
                        }
                        self.ui
                            .flash(format!("Scrobbling to Last.fm as {}", session.name));
                        self.log.emit(
                            Level::Info,
                            "lastfm",
                            "connected",
                            "Last.fm connected",
                            None,
                            json!({"method": if polled { "approval" } else { "password" }}),
                        );
                        self.lastfm.session = Some(session);
                        self.lastfm.token = None;
                        self.lastfm.failures = 0;
                        self.lastfm.announced = None;
                        self.lastfm.announce_failed = false;
                    }
                    Err(lastfm::Error::NotApproved) if polled => {
                        self.lastfm.next_poll = Instant::now() + POLL_EVERY;
                    }
                    Err(e) if polled && e.retry_later() => {
                        self.lastfm.next_poll = Instant::now() + POLL_EVERY * 3;
                    }
                    Err(e) => {
                        if polled {
                            self.lastfm.token = None;
                        }
                        self.ui.flash(e.message());
                    }
                }
            }
            Reply::Flushed(result, sent) => {
                self.lastfm.flushing = false;
                self.lastfm.waiting = self.scrobble_queue.len();
                match result {
                    Ok(accepted) => {
                        self.lastfm.failures = 0;
                        self.log.emit(
                            Level::Info,
                            "lastfm",
                            "sent",
                            "Plays sent to Last.fm",
                            None,
                            json!({"accepted": accepted, "waiting": self.lastfm.waiting}),
                        );
                    }
                    Err(lastfm::Error::InvalidSession) if self.lastfm.revoked(&sent) => {
                        // Revoked on last.fm: stop sending, keep the plays
                        // for this account's next sign-in.
                        self.ui.flash("Sign in to Last.fm again");
                        self.log.emit(
                            Level::Warn,
                            "lastfm",
                            "session_invalid",
                            "Last.fm session no longer valid",
                            None,
                            json!({}),
                        );
                    }
                    Err(e) => {
                        self.lastfm.failures += 1;
                        self.lastfm.next_flush =
                            Instant::now() + lastfm::backoff_spread(self.lastfm.failures - 1);
                        self.log.emit(
                            Level::Warn,
                            "lastfm",
                            "send_failed",
                            "Plays not sent",
                            None,
                            json!({"error": e.message(), "failures": self.lastfm.failures}),
                        );
                    }
                }
            }
            Reply::NowPlaying(result, key, sent) => match result {
                Err(lastfm::Error::InvalidSession) if self.lastfm.revoked(&sent) => {
                    self.ui.flash("Sign in to Last.fm again");
                }
                // Once more for the same play, a little later.
                Err(e)
                    if e.retry_later()
                        && !self.lastfm.announce_retried
                        && self.lastfm.announced.is_some_and(|(k, _)| k == key) =>
                {
                    self.lastfm.announce_failed = true;
                }
                _ => {}
            },
        }
        self.lastfm_view();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_session_s_refusal_leaves_the_new_one() {
        let root = std::env::temp_dir().join(format!("reborn-revoked-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let [old, new] = ["old", "new"].map(|name| lastfm::Session {
            name: name.into(),
            key: format!("{name}-key"),
        });
        let mut l = LastFm::load(&root);
        lastfm::save_session(&l.session_path, &new).unwrap();
        l.session = Some(new.clone());
        assert!(!l.revoked(&old));
        assert!(l.session.as_ref() == Some(&new));
        assert!(lastfm::load_session(&l.session_path) == Some(new.clone()));
        assert!(l.revoked(&new));
        assert!(l.session.is_none() && lastfm::load_session(&l.session_path).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn now_playing_is_announced_per_play_and_again_after_a_pause() {
        let t0 = Instant::now();
        let later = t0 + ANNOUNCE_AGAIN_AFTER;
        // Nothing announced yet, another occurrence: announce at once.
        assert!(announce_due(None, (1, 1), false, t0));
        assert!(announce_due(Some(((1, 1), t0)), (2, 2), false, t0));
        // The same occurrence from its start: a new play, but not twice
        // within 30 s.
        assert!(!announce_due(Some(((1, 1), t0)), (1, 2), false, t0));
        assert!(announce_due(Some(((1, 1), t0)), (1, 2), false, later));
        // The same play: not again, unless paused or failed since...
        assert!(!announce_due(Some(((1, 1), t0)), (1, 1), false, later));
        assert!(announce_due(Some(((1, 1), t0)), (1, 1), true, later));
        // ...and never more often than every 30 s.
        let soon = t0 + ANNOUNCE_AGAIN_AFTER - Duration::from_millis(1);
        assert!(!announce_due(Some(((1, 1), t0)), (1, 1), true, soon));
    }

    #[test]
    fn a_song_resumed_before_the_library_is_read_is_announced_once_it_has_a_name() {
        let off = reborn_core::RepeatMode::Off;
        let mut p = crate::main_loop::tests::Player::new("announce-late", &[31], 0, off, false);
        p.rt.clock_trusted = Some((Instant::now(), true));
        let later = || Instant::now() + ANNOUNCE_AGAIN_AFTER * 4;
        p.rt.announce_now_playing();
        // The library is read: the queue learns the tags.
        p.rt.model.queue[0].artist = "Nobody".into();
        let key = (
            p.rt.current_entry().unwrap().0,
            p.rt.scrobbles.play_number(),
        );
        assert!(announce_due(p.rt.lastfm.announced, key, false, later()));
        p.rt.announce_now_playing();
        assert!(
            !announce_due(p.rt.lastfm.announced, key, false, later()),
            "once"
        );
    }
}
