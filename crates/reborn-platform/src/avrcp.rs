#![forbid(unsafe_code)]
//! BlueZ's registered MPRIS player projects the existing model; it owns no playback state.
use dbus::{
    arg::{Append, Arg, Dict, PropMap, RefArg, Variant},
    blocking::{stdintf::org_freedesktop_dbus::ObjectManager, Connection},
    channel::{BusType, Channel, MatchingReceiver, Sender},
    message::MatchRule,
    Message, Path,
};
use reborn_core::{Action, AppModel, PlaybackState};
use reborn_observability::{HealthState, Observer};
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    io::{Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const PLAYER: &str = "/org/reborn/player";
const IFACE: &str = "org.mpris.MediaPlayer2.Player";
const BLUEZ_OWNER: &str =
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',\
    member='NameOwnerChanged',arg0='org.bluez'";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteAction {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}
impl RemoteAction {
    pub fn semantic(self, model: &AppModel) -> Option<Action> {
        let active = matches!(
            model.playback,
            PlaybackState::Playing | PlaybackState::Buffering
        );
        match self {
            Self::Play if active => None,
            Self::Pause if !active => None,
            Self::Play | Self::Pause | Self::Toggle => Some(Action::PlayPause),
            Self::Next => Some(Action::NextTrack),
            Self::Previous => Some(Action::PreviousTrack),
        }
    }
}

/// A press, and the BlueZ path of the device it came from when BlueZ says so (our patch does).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    pub action: RemoteAction,
    pub device: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    status: String,
    track: String,
    title: String,
    artist: String,
    album: String,
    length_us: i64,
    position_us: i64,
    can_play: bool,
    can_next: bool,
    can_previous: bool,
}
impl Default for View {
    fn default() -> Self {
        Self::model(&AppModel::default())
    }
}
impl View {
    pub fn model(model: &AppModel) -> Self {
        let track = model.current();
        let mut view = Self::track(model, track);
        // An audiobook: the chapter is the title, the book the album, its
        // author the artist; length and position are the chapter's.
        if let Some((book, part)) = model.book_part() {
            if let Some(at) = book.chapter_at(part, model.position_ms) {
                let (start, length) = book.chapter_span(at).unwrap_or((0, 0));
                view.title = bounded(&book.chapters[at].title);
                view.album = bounded(&book.title);
                if !book.author.is_empty() {
                    view.artist = bounded(&book.author);
                }
                if length > 0 {
                    view.length_us = length.saturating_mul(1000).min(i64::MAX as u64) as i64;
                    view.position_us = model
                        .position_ms
                        .saturating_sub(start)
                        .saturating_mul(1000)
                        .min(i64::MAX as u64) as i64;
                }
                // A new chapter is a new item for the remote.
                if let Some(t) = track {
                    view.track = song_id(t.id.saturating_mul(4096) + at as i64);
                }
            }
        }
        view
    }
    /// Something else than a song: its title, and whether it plays.
    pub fn other(title: &str, playing: bool) -> Self {
        let title = bounded(title);
        let mut id = std::hash::DefaultHasher::new();
        title.hash(&mut id);
        Self {
            status: if playing { "Playing" } else { "Paused" }.into(),
            track: format!("/org/reborn/track/o{:x}", id.finish()),
            title,
            artist: String::new(),
            album: String::new(),
            length_us: 0,
            position_us: 0,
            can_play: true,
            can_next: true,
            can_previous: true,
        }
    }
    fn track(model: &AppModel, track: Option<&reborn_core::Track>) -> Self {
        Self {
            // A song that loads is meant to play: a car takes "Paused" at a skip for the end.
            status: match model.playback {
                PlaybackState::Playing | PlaybackState::Buffering => "Playing",
                PlaybackState::Paused => "Paused",
                PlaybackState::Stopped | PlaybackState::Error => "Stopped",
            }
            .into(),
            track: track.map_or_else(
                || "/org/mpris/MediaPlayer2/TrackList/NoTrack".into(),
                |t| song_id(t.id),
            ),
            title: track.map(|t| bounded(&t.title)).unwrap_or_default(),
            artist: track.map(|t| bounded(&t.artist)).unwrap_or_default(),
            album: track.map(|t| bounded(&t.album)).unwrap_or_default(),
            length_us: track
                .map(|t| t.duration_ms.saturating_mul(1000).min(i64::MAX as u64) as i64)
                .unwrap_or(0),
            position_us: model.position_ms.saturating_mul(1000).min(i64::MAX as u64) as i64,
            can_play: track.is_some_and(|t| t.online),
            can_next: !model.queue.is_empty(),
            can_previous: !model.queue.is_empty(),
        }
    }
    /// In BlueZ's order of need: it takes them one by one, the metadata sets the position to 0,
    /// and a new status must not go out with the old title.
    fn properties(&self) -> Properties {
        let mut metadata = PropMap::new();
        metadata.insert(
            "mpris:trackid".into(),
            Variant(Box::new(Path::from(self.track.clone()))),
        );
        metadata.insert("mpris:length".into(), Variant(Box::new(self.length_us)));
        metadata.insert("xesam:title".into(), Variant(Box::new(self.title.clone())));
        metadata.insert(
            "xesam:artist".into(),
            Variant(Box::new(vec![self.artist.clone()])),
        );
        metadata.insert("xesam:album".into(), Variant(Box::new(self.album.clone())));
        let mut p: Properties = vec![
            ("Metadata", Variant(Box::new(metadata))),
            ("Position", Variant(Box::new(self.position_us))),
            ("PlaybackStatus", Variant(Box::new(self.status.clone()))),
        ];
        for (name, value) in [
            ("CanControl", true),
            ("CanPlay", self.can_play),
            ("CanPause", self.can_play),
            ("CanGoNext", self.can_next),
            ("CanGoPrevious", self.can_previous),
            ("CanSeek", false),
        ] {
            p.push((name, Variant(Box::new(value))));
        }
        p
    }
    /// What BlueZ must hear after `last`. Metadata is a track change to it, whatever is in it, and
    /// a position other than 0 goes to the car as "seeking".
    fn changes(&self, last: &Self) -> Properties {
        let song = |v: &Self| {
            let words = [&v.track, &v.title, &v.artist, &v.album].map(String::clone);
            (words, v.length_us)
        };
        let new_song = song(self) != song(last);
        let again = !new_song
            && self.position_us < SECOND_US
            && last.position_us - self.position_us > SECOND_US;
        let mut p = self.properties();
        p.retain(|(name, _)| match *name {
            "Metadata" => new_song,
            "Position" => again,
            "PlaybackStatus" => self.status != last.status,
            "CanPlay" | "CanPause" => self.can_play != last.can_play,
            "CanGoNext" => self.can_next != last.can_next,
            "CanGoPrevious" => self.can_previous != last.can_previous,
            _ => false,
        });
        if again {
            for (name, value) in &mut p {
                if *name == "Position" {
                    *value = Variant(Box::new(0_i64));
                }
            }
        }
        p
    }
}

type Properties = Vec<(&'static str, Variant<Box<dyn RefArg>>)>;
const SECOND_US: i64 = 1_000_000;

fn dict(p: &Properties) -> impl Append + Arg + '_ {
    Dict::new(p.iter().map(|(name, value)| (*name, value)))
}

fn song_id(id: i64) -> String {
    format!("/org/reborn/track/t{}", id.unsigned_abs())
}

/// A text as it goes out to a car.
fn bounded(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(256).collect()
}

/// Whether to ask the bus again on time: BlueZ has not taken the player yet, or the question itself
/// failed. BlueZ being absent is an answer; its arrival is signalled.
fn ask_again(owner: &Result<String, dbus::Error>, registered: &str) -> bool {
    match owner {
        Ok(owner) => owner != registered,
        Err(e) => e.name() != Some("org.freedesktop.DBus.Error.NameHasNoOwner"),
    }
}

pub struct Player {
    pub actions: Receiver<Press>,
    view: Arc<Mutex<View>>,
    stop: Arc<AtomicBool>,
    wake: UnixStream,
}
impl Player {
    pub fn spawn(log: Observer) -> std::io::Result<Self> {
        Self::spawn_with(log, || Channel::get_private(BusType::System))
    }
    pub fn spawn_notified(
        log: Observer,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_inner(
            log,
            || Channel::get_private(BusType::System),
            Arc::new(notify),
        )
    }
    /// On the bus at `address`: the tests' own.
    #[doc(hidden)]
    pub fn spawn_at(log: Observer, address: String) -> std::io::Result<Self> {
        Self::spawn_with(log, move || {
            let mut channel = Channel::open_private(&address)?;
            channel.register()?;
            Ok(channel)
        })
    }
    fn spawn_with(
        log: Observer,
        connect: impl Fn() -> Result<Channel, dbus::Error> + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_inner(log, connect, Arc::new(|| {}))
    }
    fn spawn_inner(
        log: Observer,
        connect: impl Fn() -> Result<Channel, dbus::Error> + Send + 'static,
        notify: Arc<dyn Fn() + Send + Sync>,
    ) -> std::io::Result<Self> {
        let (mut wake_reader, wake) = UnixStream::pair()?;
        wake_reader.set_nonblocking(true)?;
        wake.set_nonblocking(true)?;
        let (sender, actions) = sync_channel(8);
        let view = Arc::new(Mutex::new(View::default()));
        let shared = view.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let ending = stop.clone();
        thread::Builder::new().name("avrcp".into()).spawn(move || {
            while !ending.load(Ordering::Relaxed) {
                let mut channel = match connect() {
                    Ok(c) => c,
                    Err(_) => {
                        thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                };
                channel.set_watch_enabled(true);
                let c: Connection = channel.into();
                let authorized = Arc::new(Mutex::new(String::new()));
                let auth = authorized.clone();
                let current = shared.clone();
                let commands = sender.clone();
                let notify = notify.clone();
                let mut rule = MatchRule::new_method_call();
                rule.path = Some(PLAYER.into());
                c.start_receive(
                    rule,
                    Box::new(move |msg, c| {
                        let owner = auth.lock().map(|s| s.clone()).unwrap_or_default();
                        let reject = || {
                            msg.error(
                                &"org.bluez.Error.Rejected".into(),
                                c"Player unavailable or request queue full",
                            )
                        };
                        if owner.is_empty()
                            || msg.sender().map(|s| s.to_string()).as_deref()
                                != Some(owner.as_str())
                        {
                            let _ = c.send(reject());
                            return true;
                        }
                        let interface = msg.interface().map(|v| v.to_string()).unwrap_or_default();
                        let member = msg.member().map(|v| v.to_string()).unwrap_or_default();
                        let mut response = None;
                        if interface == IFACE {
                            let action = match member.as_str() {
                                "Play" => Some(RemoteAction::Play),
                                "Pause" | "Stop" => Some(RemoteAction::Pause),
                                "PlayPause" => Some(RemoteAction::Toggle),
                                "Next" => Some(RemoteAction::Next),
                                "Previous" => Some(RemoteAction::Previous),
                                _ => None,
                            };
                            if let Some(action) = action {
                                let device = msg.read1::<Path>().ok().map(|p| p.to_string());
                                if commands.try_send(Press { action, device }).is_ok() {
                                    notify();
                                    response = Some(msg.method_return());
                                }
                            }
                        } else if interface == "org.freedesktop.DBus.Properties" {
                            if let Ok(view) = current.lock() {
                                if member == "GetAll"
                                    && msg.read1::<String>().is_ok_and(|v| v == IFACE)
                                {
                                    response =
                                        Some(msg.method_return().append1(dict(&view.properties())));
                                } else if member == "Get" {
                                    if let Ok((interface, name)) = msg.read2::<String, String>() {
                                        if interface == IFACE {
                                            if let Some(value) = view
                                                .properties()
                                                .into_iter()
                                                .find(|(n, _)| **n == *name)
                                                .map(|(_, value)| value)
                                            {
                                                response = Some(msg.method_return().append1(value));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        answer(c, &msg, response.unwrap_or_else(reject));
                        true
                    }),
                );
                // BlueZ came, went or restarted: look at once instead of asking every 3 s.
                let moved = Arc::new(AtomicBool::new(true));
                let seen = moved.clone();
                if c.add_match_no_cb(BLUEZ_OWNER).is_err() {
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
                c.start_receive(
                    MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged"),
                    Box::new(move |_, _| {
                        seen.store(true, Ordering::Relaxed);
                        true
                    }),
                );
                let mut registered = String::new();
                let mut unregistered = false;
                let mut last = View::default();
                let mut refresh = Instant::now();
                while !ending.load(Ordering::Relaxed) {
                    if moved.swap(false, Ordering::Relaxed)
                        || (unregistered && refresh.elapsed() >= Duration::from_secs(3))
                    {
                        refresh = Instant::now();
                        let result: Result<(String,), _> = c
                            .with_proxy(
                                "org.freedesktop.DBus",
                                "/org/freedesktop/DBus",
                                Duration::from_secs(1),
                            )
                            .method_call("org.freedesktop.DBus", "GetNameOwner", ("org.bluez",));
                        let answer = result.map(|v| v.0);
                        let owner = answer.as_ref().cloned().unwrap_or_default();
                        if let Ok(mut a) = authorized.lock() {
                            *a = owner.clone();
                        }
                        if owner != registered && !owner.is_empty() {
                            type Objects = HashMap<Path<'static>, HashMap<String, PropMap>>;
                            let objects: Result<Objects, _> = c
                                .with_proxy(owner.as_str(), "/", Duration::from_secs(1))
                                .get_managed_objects();
                            if let Ok(objects) = objects {
                                if let Some((path, _)) = objects
                                    .iter()
                                    .filter(|(_, i)| i.contains_key("org.bluez.Media1"))
                                    .min_by_key(|(path, _)| path.to_string())
                                {
                                    let told = shared.lock().map(|v| v.clone()).unwrap_or_default();
                                    let result: Result<(), _> = c
                                        .with_proxy(
                                            owner.as_str(),
                                            path.clone(),
                                            Duration::from_secs(1),
                                        )
                                        .method_call(
                                            "org.bluez.Media1",
                                            "RegisterPlayer",
                                            (Path::from(PLAYER), dict(&told.properties())),
                                        );
                                    if result.is_ok() {
                                        registered = owner.clone();
                                        last = told;
                                    }
                                }
                            }
                        }
                        unregistered = ask_again(&answer, &registered);
                        if owner.is_empty() {
                            registered.clear();
                        }
                        log.health_set(
                            "avrcp",
                            if registered.is_empty() {
                                HealthState::Unavailable
                            } else {
                                HealthState::Ok
                            },
                            false,
                            if registered.is_empty() {
                                "BlueZ player unavailable"
                            } else {
                                "BlueZ player registered"
                            },
                        );
                    }
                    // A call above may have read messages the bus will not wake us for again.
                    let Ok(queued) = c.process(Duration::ZERO) else {
                        break;
                    };
                    let watch = c.channel().watch();
                    // Bus commands, projection changes and shutdown wake immediately.
                    // Only a player BlueZ has not taken yet is tried again on time.
                    let wait = if queued || moved.load(Ordering::Relaxed) {
                        Duration::ZERO
                    } else if unregistered {
                        Duration::from_secs(1)
                    } else {
                        Duration::from_secs(3600)
                    };
                    let idle = log.idle("avrcp", 10);
                    let waited = crate::native::bluetooth_wait(
                        watch.fd,
                        watch.read,
                        watch.write,
                        wake_reader.as_raw_fd(),
                        wait,
                    );
                    drop(idle);
                    if waited.is_err() {
                        break;
                    }
                    let mut bytes = [0; 64];
                    while let Ok(n) = wake_reader.read(&mut bytes) {
                        if n == 0 {
                            break;
                        }
                    }
                    let mut failed = false;
                    for _ in 0..64 {
                        match c.process(Duration::ZERO) {
                            Ok(true) => {}
                            Ok(false) => break,
                            Err(_) => {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if failed {
                        break;
                    }
                    let value = shared.lock().map(|v| v.clone()).unwrap_or_default();
                    let changes = value.changes(&last);
                    if !registered.is_empty() && !changes.is_empty() {
                        if let Ok(signal) = Message::new_signal(
                            PLAYER,
                            "org.freedesktop.DBus.Properties",
                            "PropertiesChanged",
                        ) {
                            let _ =
                                c.send(signal.append3(IFACE, dict(&changes), Vec::<String>::new()));
                        }
                    }
                    last = value;
                    log.heartbeat("avrcp", 10);
                }
                // Closing the connection unregisters exactly this player.
            }
        })?;
        Ok(Self {
            actions,
            view,
            stop,
            wake,
        })
    }
    pub fn publish(&self, model: &AppModel) {
        self.publish_view(View::model(model));
    }
    pub fn publish_view(&self, value: View) {
        if let Ok(mut view) = self.view.lock() {
            if *view != value {
                *view = value;
                let _ = (&self.wake).write(&[1]);
            }
        }
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = (&self.wake).write(&[1]);
    }
}

/// Answer a call from BlueZ, unless it asked for no answer: it marks remote button presses so, and
/// an answer sent anyway only makes dbus-daemon log a rejected message.
fn answer(c: &dbus::blocking::Connection, msg: &Message, reply: Message) {
    if !msg.get_no_reply() {
        let _ = c.send(reply);
    }
}

#[cfg(test)]
#[path = "../tests/support/bluez.rs"]
mod bluez;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_play_pause_are_idempotent_and_metadata_is_only_a_projection() {
        let mut model = AppModel::default();
        assert_eq!(RemoteAction::Play.semantic(&model), Some(Action::PlayPause));
        model.playback = PlaybackState::Playing;
        assert_eq!(RemoteAction::Play.semantic(&model), None);
        assert_eq!(
            RemoteAction::Pause.semantic(&model),
            Some(Action::PlayPause)
        );
        assert_eq!(RemoteAction::Next.semantic(&model), Some(Action::NextTrack));
        assert_eq!(View::model(&model).status, "Playing");
        let v = View::model(&model);
        model.position_ms = 500;
        assert!(View::model(&model).changes(&v).is_empty());
        model.playback = PlaybackState::Paused;
        assert_eq!(RemoteAction::Pause.semantic(&model), None);
        assert_eq!(View::model(&model).status, "Paused");
    }

    /// Momo, at the start of its two chapters.
    fn book() -> AppModel {
        use reborn_core::{books, Track};
        let part = Track {
            id: 7,
            title: "Momo 01".into(),
            artist: "Reader".into(),
            album: "Momo".into(),
            path: "/m/Audiobooks/Momo/01.m4b".into(),
            duration_ms: 120_000,
            online: true,
            ..Default::default()
        };
        let mut model = AppModel::default();
        model.replace_queue(vec![part.clone()], 0).unwrap();
        let mut listening = books::Listening {
            key: "k".into(),
            title: "Momo".into(),
            author: "Michael Ende".into(),
            parts: vec![part.path.clone()],
            part_ms: vec![120_000],
            ..Default::default()
        };
        listening.chapters = books::spans(
            &[&part],
            &[vec![
                books::ChapterMark {
                    start_ms: 0,
                    end_ms: 50_000,
                    title: "Die Stadt".into(),
                },
                books::ChapterMark {
                    start_ms: 50_000,
                    end_ms: 120_000,
                    title: "Die Zeit".into(),
                },
            ]],
        );
        model.book = Some(listening);
        model
    }

    #[test]
    fn an_audiobook_shows_its_chapter_book_and_author() {
        let mut model = book();
        model.position_ms = 60_000;
        let v = View::model(&model);
        assert_eq!(
            (v.title.as_str(), v.album.as_str(), v.artist.as_str()),
            ("Die Zeit", "Momo", "Michael Ende")
        );
        assert_eq!((v.length_us, v.position_us), (70_000_000, 10_000_000));
        model.position_ms = 1_000;
        assert_ne!(
            View::model(&model).track,
            v.track,
            "a new chapter is a new item"
        );
        // Music is unchanged.
        model.book = None;
        assert_eq!(View::model(&model).title, "Momo 01");
    }

    #[test]
    fn a_failed_question_is_asked_again_and_an_absent_bluez_is_not() {
        let error = |name: &str| Err(dbus::Error::new_custom(name, "x"));
        assert!(!ask_again(
            &error("org.freedesktop.DBus.Error.NameHasNoOwner"),
            ""
        ));
        for failed in ["NoReply", "Timeout", "LimitsExceeded"] {
            let name = format!("org.freedesktop.DBus.Error.{failed}");
            assert!(ask_again(&error(&name), ":1.5"), "{failed}");
        }
        assert!(ask_again(&Ok(":1.5".into()), ""));
        assert!(!ask_again(&Ok(":1.5".into()), ":1.5"));
    }

    fn names(p: &Properties) -> Vec<&str> {
        p.iter().map(|(name, _)| *name).collect()
    }

    #[test]
    fn only_what_changed_goes_out_and_the_song_before_its_status() {
        let mut model = AppModel::default();
        let song = |id: i64| reborn_core::Track {
            id,
            title: format!("song {id}"),
            online: true,
            ..Default::default()
        };
        model.replace_queue(vec![song(1), song(2)], 0).unwrap();
        model.playback = PlaybackState::Paused;
        let paused = View::model(&model);
        model.playback = PlaybackState::Buffering;
        let loads = View::model(&model);
        assert_eq!(names(&loads.changes(&paused)), ["PlaybackStatus"]);
        model.playback = PlaybackState::Playing;
        assert!(View::model(&model).changes(&loads).is_empty());
        model.step(1);
        let next = View::model(&model).changes(&paused);
        assert_eq!(names(&next), ["Metadata", "PlaybackStatus"]);
        // On the way in all of it goes out, the position after what resets it.
        let all = View::model(&model).properties();
        assert_eq!(names(&all)[..3], ["Metadata", "Position", "PlaybackStatus"]);
    }

    #[test]
    fn something_else_than_a_song_has_its_title_and_an_id_of_its_own() {
        let view = View::other("News\n\u{0}at 7", true);
        assert_eq!((&*view.title, &*view.status), ("Newsat 7", "Playing"));
        assert_eq!((view.artist.len(), view.album.len()), (0, 0));
        assert_eq!((view.length_us, view.position_us), (0, 0));
        assert!(view.can_play && view.can_next && view.can_previous);
        assert_eq!(View::other("News", false).status, "Paused");
        assert_eq!(View::other(&"x".repeat(999), true).title.len(), 256);
        let id = |title| View::other(title, true).track;
        assert_eq!(id("a"), id("a"));
        assert_ne!(id("a"), id("b"));
        assert!(!id("a").starts_with(&song_id(1)[..song_id(1).len() - 1]));
        assert!(Path::new(id("a")).is_ok());
    }

    #[test]
    fn a_chapter_and_an_app_reach_the_car_as_one_track_change() {
        let since = Instant::now();
        let bluez = bluez::Bluez::start();
        let root = std::env::temp_dir().join(format!("reborn-avrcp-car-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let log = Observer::new(&root).unwrap();
        let player = Player::spawn_at(log, bluez.address.clone()).unwrap();
        bluez.wait_registered();
        let told = |case: &str| {
            thread::sleep(Duration::from_millis(100));
            bluez.told(case, since)
        };
        let mut model = book();
        model.playback = PlaybackState::Playing;
        player.publish(&model);
        assert_eq!(told("book"), ["track Die Stadt", "Playing (Die Stadt)"]);
        // The next chapter: a seek in the file, which loads.
        model.position_ms = 60_000;
        model.playback = PlaybackState::Buffering;
        player.publish(&model);
        thread::sleep(Duration::from_millis(50));
        model.playback = PlaybackState::Playing;
        player.publish(&model);
        assert_eq!(told("chapter").len(), 1);
        player.publish_view(View::other("News", true));
        assert_eq!(told("app"), ["track News"]);
        player.publish_view(View::other("News", false));
        assert_eq!(told("app-pause"), ["Paused (News)"]);
    }

    #[test]
    fn private_bus_registration_controls_properties_and_sender_authority() {
        use dbus::{arg::RefArg, channel::Channel};
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
        };
        fn connect(address: &str) -> Result<Connection, dbus::Error> {
            let mut channel = Channel::open_private(address.trim())?;
            channel.register()?;
            Ok(channel.into())
        }
        struct Bus(std::process::Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut bus = Bus(Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap());
        let mut address = String::new();
        BufReader::new(bus.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let service = connect(&address).unwrap();
        service
            .request_name("org.bluez", false, true, false)
            .unwrap();
        let (registered, registration) = sync_channel::<String>(1);
        service.start_receive(
            MatchRule::new_method_call(),
            Box::new(move |msg, c| {
                let member = msg.member().map(|s| s.to_string()).unwrap_or_default();
                let reply = if member == "GetManagedObjects" {
                    let objects: HashMap<Path<'static>, HashMap<String, PropMap>> =
                        HashMap::from([(
                            Path::from("/org/bluez/hci0"),
                            HashMap::from([("org.bluez.Media1".into(), PropMap::new())]),
                        )]);
                    msg.method_return().append1(objects)
                } else if member == "RegisterPlayer" {
                    let (path, props) = msg.read2::<Path, PropMap>().unwrap();
                    assert_eq!(path.to_string(), PLAYER);
                    assert!(props.contains_key("Metadata"));
                    registered
                        .try_send(msg.sender().unwrap().to_string())
                        .unwrap();
                    msg.method_return()
                } else {
                    msg.method_return()
                };
                c.send(reply).unwrap();
                true
            }),
        );
        let (requests, commands) = sync_channel::<(String, String)>(16);
        let (results, answers) = sync_channel::<Result<String, String>>(16);
        let end = Arc::new(AtomicBool::new(false));
        let ending = end.clone();
        let worker = thread::spawn(move || {
            while !ending.load(Ordering::Relaxed) {
                service.process(Duration::from_millis(10)).unwrap();
                if let Ok((owner, method)) = commands.try_recv() {
                    let proxy = service.with_proxy(owner, PLAYER, Duration::from_secs(2));
                    let response = if method == "GetAll" {
                        let value: Result<(PropMap,), _> = proxy.method_call(
                            "org.freedesktop.DBus.Properties",
                            "GetAll",
                            (IFACE,),
                        );
                        value
                            .map(|(p,)| p["PlaybackStatus"].0.as_str().unwrap().to_owned())
                            .map_err(|e| e.to_string())
                    } else {
                        let value: Result<(), _> = match method.split_once(' ') {
                            Some((method, device)) => {
                                proxy.method_call(IFACE, method, (Path::new(device).unwrap(),))
                            }
                            None => proxy.method_call(IFACE, method, ()),
                        };
                        value.map(|()| "ok".into()).map_err(|e| e.to_string())
                    };
                    results.try_send(response).unwrap();
                }
            }
        });
        let root = std::env::temp_dir().join(format!("reborn-avrcp-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let log = Observer::new(&root).unwrap();
        let copy = address.clone();
        let (wake_tx, wake_rx) = sync_channel(8);
        let player = Player::spawn_inner(
            log,
            move || {
                let mut channel = Channel::open_private(copy.trim())?;
                channel.register()?;
                Ok(channel)
            },
            Arc::new(move || {
                let _ = wake_tx.try_send(());
            }),
        )
        .unwrap();
        let mut model = AppModel {
            playback: PlaybackState::Playing,
            ..Default::default()
        };
        player.publish(&model);
        let owner = registration.recv_timeout(Duration::from_secs(5)).unwrap();
        // BlueZ as it comes, and with our patch.
        for (sent, action, device) in [
            ("Pause", RemoteAction::Pause, None),
            (
                "Next /org/bluez/hci0/dev_2",
                RemoteAction::Next,
                Some("/org/bluez/hci0/dev_2".to_string()),
            ),
        ] {
            requests.send((owner.clone(), sent.into())).unwrap();
            assert!(answers
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .is_ok());
            assert_eq!(
                player.actions.recv_timeout(Duration::from_secs(1)).unwrap(),
                Press { action, device }
            );
            wake_rx.recv_timeout(Duration::from_millis(100)).unwrap();
        }
        requests.send((owner.clone(), "GetAll".into())).unwrap();
        assert_eq!(
            answers
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap(),
            "Playing"
        );
        // A request never mutates metadata; only the actual runtime model does.
        model.playback = PlaybackState::Paused;
        player.publish(&model);
        requests.send((owner.clone(), "GetAll".into())).unwrap();
        assert_eq!(
            answers
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap(),
            "Paused"
        );
        let unauthorized = connect(&address).unwrap();
        let denied: Result<(), _> = unauthorized
            .with_proxy(owner, PLAYER, Duration::from_secs(2))
            .method_call(IFACE, "Next", ());
        assert!(denied.is_err());
        assert!(player.actions.try_recv().is_err());
        // BlueZ restarts: its new instance gets the player at once, without a poll.
        end.store(true, Ordering::Relaxed);
        worker.join().unwrap();
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(100));
            let service = connect(&address).unwrap();
            let (registered, registration) = sync_channel::<()>(1);
            service.start_receive(
                MatchRule::new_method_call(),
                Box::new(move |msg, c| {
                    let member = msg.member().map(|s| s.to_string()).unwrap_or_default();
                    let mut reply = msg.method_return();
                    if member == "GetManagedObjects" {
                        let objects: HashMap<Path<'static>, HashMap<String, PropMap>> =
                            HashMap::from([(
                                Path::from("/org/bluez/hci0"),
                                HashMap::from([("org.bluez.Media1".into(), PropMap::new())]),
                            )]);
                        reply = reply.append1(objects);
                    } else if member == "RegisterPlayer" {
                        let _ = registered.try_send(());
                    }
                    c.send(reply).unwrap();
                    true
                }),
            );
            service
                .request_name("org.bluez", false, true, false)
                .unwrap();
            let asked = Instant::now();
            while registration.try_recv().is_err() {
                assert!(asked.elapsed() < Duration::from_secs(2), "not told");
                service.process(Duration::from_millis(10)).unwrap();
            }
        }
        drop(player);
    }
}
