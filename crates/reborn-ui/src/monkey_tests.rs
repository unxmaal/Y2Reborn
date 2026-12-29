//! A seeded monkey: random buttons on every screen while the library, radios, battery and queue
//! change underneath. A failure prints its seed and the shortest steps that still show it.
//! Longer: MONKEY_RUNS=5000 cargo test --release -p reborn-ui monkey. Again: MONKEY_SEED=n.
use super::tests::*;
use super::*;
use reborn_core::platform::*;
use reborn_core::{buttons::Command, playlist, AppModel, BookStart, PlatformTask, PlaybackState};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

/// Kept whole: a step holds its own dice, so leaving others out does not change it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Press(Action),
    World(u8, u64),
}

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn of<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }
}

const PLANTED: &str = "the planted fault";
/// The longest a damaged file can claim (FFmpeg counts microseconds in 63 bits), in ms.
const HUGE: u64 = i64::MAX as u64 / 1000;
const WORLDS: u8 = 13;
const COMMANDS: [Command; 36] = {
    use Command::*;
    [
        Nothing,
        Select,
        Back,
        Home,
        Options,
        ScrollForward,
        ScrollBack,
        NowPlaying,
        Queue,
        PlayPause,
        Next,
        Previous,
        NextChapter,
        PreviousChapter,
        SeekForward,
        SeekBack,
        Scrub,
        Stop,
        Shuffle,
        Repeat,
        VolumeUp,
        VolumeDown,
        BrightnessUp,
        BrightnessDown,
        SleepTimer,
        ScreenOff,
        Wifi,
        Bluetooth,
        OpenMusic,
        OpenAudiobooks,
        OpenVideos,
        OpenPlaylists,
        OpenRadio,
        OpenSearch,
        OpenSettings,
        Select,
    ]
};

fn steps(seed: u64, count: usize) -> Vec<Step> {
    use Action::*;
    let mut d = Dice(seed);
    (0..count)
        .map(|_| match d.below(100) {
            0..=33 => Step::Press(Select),
            34..=50 => Step::Press(WheelClockwise(d.of(&[1, 1, 1, 2, 3, 9, 255]))),
            51..=60 => Step::Press(WheelCounterClockwise(d.of(&[1, 1, 2, 3, 40]))),
            61..=69 => Step::Press(Back),
            70..=76 => Step::Press(ContextMenu),
            77..=79 => Step::Press(Command(d.of(&COMMANDS))),
            80..=88 => Step::Press(d.of(&[
                Home,
                NavigateUp,
                NavigateDown,
                NavigateLeft,
                NavigateRight,
                PlayPause,
                ShowNowPlaying,
                PreviousTrack,
                NextTrack,
                SeekBackward,
                SeekForward,
                VolumeUp,
                VolumeDown,
                ScreenWake,
                ScreenSleep,
                PowerShort,
                PowerTriple(true),
                PowerTriple(false),
                PowerHold,
                PowerHoldCancel,
            ])),
            _ => Step::World(d.below(WORLDS as usize) as u8, d.next()),
        })
        .collect()
}

fn words(d: &mut Dice) -> String {
    let long = "Very Long Title ".repeat(80);
    d.of(&[
        "",
        " ",
        "A",
        "The",
        "Song",
        "Night Drive",
        "Ænima",
        "Élodie · Μουσική",
        "音楽の時間",
        "مرحبا بالعالم",
        "👩‍👩‍👧‍👦🏳️‍🌈🇩🇪",
        "e\u{301}\u{301}\u{301}",
        "\u{0}\u{7}\n\t",
        "\u{202e}desrever",
        "\u{200d}\u{fe0f}",
        "../../etc",
        "%s%n",
        "0",
        "#1",
        long.as_str(),
    ])
    .to_owned()
}

fn songs(d: &mut Dice) -> Vec<Track> {
    let count = d.of(&[0, 1, 2, 9, 45, 300]);
    let mut all: Vec<Track> = (0..count)
        .map(|i| {
            let (ext, folder) = d.of(&[
                ("flac", "music"),
                ("mp3", "music"),
                ("m4b", "Audiobooks/One"),
                ("mp3", "Audiobooks/Two"),
                ("mkv", "Videos"),
                ("opus", "music/a/b/c"),
            ]);
            let filename = format!("{i}.{ext}");
            Track {
                id: d.of(&[i as i64, i as i64 + 1000]),
                source_id: d.of(&["internal", "sd"]).into(),
                path: PathBuf::from(format!("/data/{folder}/{filename}")),
                filename,
                title: words(d),
                artist: words(d),
                album: words(d),
                album_artist: words(d),
                genre: words(d),
                series: words(d),
                series_part: d.of(&["", "1", "2.5", "3/10", "x"]).into(),
                track: d.of(&[0, 1, 7, u32::MAX]),
                disc: d.of(&[0, 1, u32::MAX]),
                year: d.of(&[0, 1999, u16::MAX]),
                duration_ms: d.of(&[0, 1, 200_000, 36_000_000, HUGE]),
                bitrate: d.of(&[0, 320_000, HUGE]),
                sample_rate: d.of(&[0, 44_100, 192_000, u32::MAX]),
                size: d.of(&[0, 5_000_000, HUGE]),
                codec: ext.into(),
                online: !d.one_in(6),
                artwork: d.one_in(2),
                ..Default::default()
            }
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    all.retain(|t| seen.insert(t.id));
    for t in &mut all {
        t.book = reborn_core::books::is_book(t);
    }
    reborn_core::albums::unify_album_artists(&mut all);
    all
}

/// As `query_results` publishes a library.
fn publish(ui: &mut Ui, m: &mut AppModel, tracks: Vec<Track>) {
    if matches!(
        m.screen,
        Screen::Tracks | Screen::Album | Screen::Artist | Screen::Folders | Screen::TrackInfo
    ) {
        m.navigation.modal = None;
        m.navigation.context_target = None;
        m.navigation.context_key = None;
        if m.screen == Screen::TrackInfo {
            m.screen = Screen::Tracks;
            m.navigation.filter.clear();
        }
    }
    m.library.tracks = tracks;
    m.rehydrate_queue();
    ui.invalidate_catalog();
    ui.forget_missing_covers();
}

fn world(ui: &mut Ui, m: &mut AppModel, kind: u8, dice: u64) {
    let d = &mut Dice(dice);
    match kind {
        0 | 1 => {
            let tracks = songs(d);
            publish(ui, m, tracks);
        }
        2 => {
            let mut tracks = m.library.tracks.clone();
            tracks.truncate(d.below(tracks.len() + 1));
            publish(ui, m, tracks);
        }
        3 => {
            let mut sources = m.sources.clone();
            for s in &mut sources {
                s.online = d.one_in(2);
            }
            m.apply(reborn_core::Event::SourceChanged(sources));
        }
        4 => {
            ui.wifi = if d.one_in(4) {
                WifiView::default()
            } else {
                radio_wifi()
            };
            ui.wifi.powered = !d.one_in(4);
            ui.wifi.networks.truncate(d.below(3));
            for n in &mut ui.wifi.networks {
                n.ssid = words(d);
            }
            ui.wifi_join_changed();
            ui.radio.online = ui.online();
        }
        5 => {
            ui.bluetooth = if d.one_in(4) {
                BluetoothView::default()
            } else {
                radio_bluetooth()
            };
            for b in &mut ui.bluetooth.devices {
                b.connected = d.one_in(2);
                b.paired = d.one_in(2);
                b.name = words(d);
            }
            if d.one_in(3) {
                ui.pairing = Some(words(d));
            }
        }
        6 => {
            let stations = (0..d.of(&[0, 1, 60]))
                .map(|i| reborn_core::RadioStation {
                    uuid: format!("u{i}"),
                    name: words(d),
                    url: format!("http://127.0.0.1/{i}"),
                    country: words(d),
                    tags: words(d),
                    ..Default::default()
                })
                .collect();
            ui.radio.set_stations(stations);
            ui.radio.loading = d.one_in(3);
            ui.radio.error = d.one_in(3).then(|| words(d));
            ui.radio.set_song(Some(&words(d)));
        }
        7 => {
            let library: Vec<PathBuf> = m.library.tracks.iter().map(|t| t.path.clone()).collect();
            let lists = (0..d.of(&[0, 1, 5]))
                .map(|i| playlist::Playlist {
                    path: format!("/data/music/Playlists/{i}.m3u8").into(),
                    name: words(d),
                    entries: (0..d.of(&[0, 1, 30]))
                        .map(|_| playlist::PlaylistEntry {
                            location: match library.len() {
                                0 => words(d),
                                _ => d.of(&library).display().to_string(),
                            },
                            info: None,
                            extra: vec![],
                        })
                        .collect(),
                    read_only: d.one_in(5),
                    ..Default::default()
                })
                .collect();
            ui.playlists.set_lists(lists);
        }
        8 => {
            m.platform.battery = BatteryState {
                percent: d.of(&[None, Some(0), Some(4), Some(50), Some(100), Some(255)]),
                estimated: d.one_in(2),
                charging: d.of(&[
                    ChargingState::OnBattery,
                    ChargingState::Charging,
                    ChargingState::Full,
                ]),
                cable: d.one_in(2),
                level: d.of(&[LowBattery::Normal, LowBattery::Low, LowBattery::Critical]),
            };
        }
        9 => {
            let snapshot = &mut m.platform.snapshot;
            snapshot.usb = d.of(&[
                UsbTransfer::Disconnected,
                UsbTransfer::Ready,
                UsbTransfer::Copying,
                UsbTransfer::Error,
            ]);
            snapshot.storage.sd = d.of(&[
                SdCard::Absent,
                SdCard::Error,
                SdCard::NeedsRepair,
                SdCard::OnComputer,
            ]);
            snapshot.update.phase = d.of(&[
                UpdatePhase::UpToDate,
                UpdatePhase::Checking,
                UpdatePhase::Available {
                    version: "9".into(),
                },
                UpdatePhase::ReadyToInstall,
                UpdatePhase::Unknown,
            ]);
        }
        10 => {
            m.position_ms = d.of(&[0, 1, 100_000, HUGE]);
            m.playback = d.of(&[
                PlaybackState::Playing,
                PlaybackState::Paused,
                PlaybackState::Stopped,
                PlaybackState::Error,
            ]);
        }
        11 => m.library.scanning = d.one_in(2),
        _ => {
            ui.alert = d.one_in(2).then_some(Alert::BatteryLow);
            ui.flash(words(d));
        }
    }
}

/// The app's part that the screens depend on (`runtime/effects.rs`), without sound or services.
fn carry_out(ui: &mut Ui, m: &mut AppModel, effect: Effect) {
    let known = m.library.tracks.len();
    let inside = |what: &str, members: &[usize]| {
        assert!(
            members.iter().all(|i| *i < known),
            "{what} names a song outside the library: {members:?} of {known}"
        );
    };
    match effect {
        Effect::Play(i) | Effect::PlayShuffled(i) => {
            inside("Play", &[i]);
            let window = reborn_core::queue_window(known, i, reborn_core::MAX_QUEUE);
            let at = i - window.start;
            m.replace_queue(m.library.tracks[window].to_vec(), at)
                .unwrap();
            m.playback = PlaybackState::Playing;
        }
        Effect::PlayCollection {
            selected,
            members,
            source,
            origin,
            ..
        } => {
            inside("PlayCollection", &members);
            let songs: Vec<Track> = members
                .iter()
                .map(|i| m.library.tracks[*i].clone())
                .collect();
            let at = members.iter().position(|i| *i == selected).unwrap_or(0);
            if m.replace_queue(songs, at).is_ok() {
                m.set_source(source, None);
                m.queue_origin = origin;
                m.playback = PlaybackState::Playing;
            }
        }
        Effect::PlayQueue(i) => {
            m.jump_to(i);
        }
        Effect::PlayNow(i) | Effect::PlayNext(i) => {
            inside("PlayNext", &[i]);
            let _ = m.queue_next(vec![m.library.tracks[i].clone()]);
        }
        Effect::AddToQueue(i) => {
            inside("AddToQueue", &[i]);
            let _ = m.queue_last(vec![m.library.tracks[i].clone()]);
        }
        Effect::PlayNextCollection(members) | Effect::AddToQueueCollection(members) => {
            inside("a collection", &members);
            let songs = members
                .iter()
                .map(|i| m.library.tracks[*i].clone())
                .collect();
            let _ = m.queue_last(songs);
        }
        Effect::NextTrack => {
            let _ = m.step(1) || m.wrap();
        }
        Effect::PreviousTrack => {
            m.step(-1);
        }
        Effect::TogglePlayback => {
            m.playback = match m.playback {
                PlaybackState::Playing => PlaybackState::Paused,
                _ if m.queue.is_empty() => PlaybackState::Stopped,
                _ => PlaybackState::Playing,
            }
        }
        Effect::QueueRemove(i) => {
            if let Some(&id) = m.queue_entry_ids.get(i) {
                m.remove_entries(&[id]);
            }
        }
        Effect::QueueMove { index, delta } => {
            if let Some(&id) = m.queue_entry_ids.get(index) {
                m.move_entry(id, delta < 0);
            }
        }
        Effect::QueueRemoveEntries(ids) => {
            m.remove_entries(&ids);
        }
        Effect::QueueEntriesNext(ids) => {
            m.entries_next(&ids);
        }
        Effect::QueueEntriesLast(ids) => {
            m.entries_last(&ids);
        }
        Effect::ClearQueued => {
            m.clear_queued();
        }
        Effect::ClearQueue => {
            m.clear_future_queue();
        }
        Effect::PlayBook(key, start) => {
            let _: (String, BookStart) = (key, start);
        }
        Effect::ScreenSleep | Effect::PowerSleep | Effect::Platform(PlatformTask::SleepRequest) => {
            m.screen_off = true
        }
        Effect::ScreenWake => m.screen_off = false,
        Effect::SetShuffle(mode) => {
            m.settings.set_shuffle_mode(mode);
            m.unshuffle_source();
            m.shuffle_source(7);
        }
        Effect::SetRepeat(mode) => m.settings.repeat = mode,
        Effect::SetAlbumView(v, turn) => {
            m.settings.album_view = v;
            m.settings.covers_turn = turn;
        }
        Effect::SetAlbumOrder(v) => m.settings.album_order = v,
        Effect::SetArtistAlbums(v) => m.settings.artist_albums = v,
        Effect::SetArtistsList(v, compilations) => {
            m.settings.artists_list = v;
            m.settings.compilation_artists = compilations;
        }
        Effect::SetPlayingReturn(v) => m.settings.playing_return = v,
        Effect::AnswerFeel(on) => m.settings.answer_feel(on),
        Effect::SetWrapAround(v) => m.settings.wrap_around = v,
        Effect::SetFastScroll(v) => m.settings.fast_scroll = v,
        Effect::SetButtons(v) => m.settings.buttons = *v,
        Effect::SetAudiobooksOnHome(v) => m.settings.audiobooks_on_home = v,
        Effect::SetPodcastsDeletePlayed(v) => m.settings.podcasts_delete_played = v,
        Effect::SetAudiobookSeries(v) => m.settings.audiobook_series = v,
        Effect::SetTimeZone(v) => m.settings.time_zone = v,
        Effect::SetHomeOrder(v) => m.settings.home_order = v,
        Effect::SetPlaylistOrder(v) => m.settings.playlist_order = v,
        Effect::SetHomePin(key, on) => {
            m.settings.pin_home(&key, on);
        }
        Effect::SetHomeShown(key, on) => {
            m.settings.show_on_home(&key, on);
        }
        Effect::SetPlaylistSort(path, sort) => m.settings.set_playlist_sort(&path, sort),
        Effect::Playlist(_) | Effect::Radio(_) => ui.flash("asked"),
        _ => {}
    }
}

/// What the button router makes of a press while the keyboard has the buttons (`keyboard_route`).
fn routed(ui: &Ui, m: &AppModel, action: Action, held: bool) -> Option<Action> {
    let context = ui.button_context(m);
    if m.screen_off {
        // Power wakes; Select too here, or most of a run would pass in the dark.
        let wakes = matches!(action, Action::PowerShort | Action::Select);
        return Some(if wakes { Action::ScreenWake } else { action });
    }
    if !context.keyboard {
        return Some(action);
    }
    match action {
        Action::Back if held => Some(Action::Home),
        Action::Back => Some(Action::NavigateUp),
        Action::PlayPause => Some(Action::NavigateDown),
        Action::PreviousTrack => Some(Action::NavigateLeft),
        Action::NextTrack => Some(Action::NavigateRight),
        Action::WheelClockwise(_) | Action::WheelCounterClockwise(_) if !context.keyboard_wheel => {
            None
        }
        _ => Some(action),
    }
}

fn press(ui: &mut Ui, m: &mut AppModel, action: Action, held: bool) {
    if let Some(action) = routed(ui, m, action, held) {
        let effect = ui.model_action(m, action);
        carry_out(ui, m, effect);
    }
}

fn look(ui: &mut Ui, m: &mut AppModel) {
    ui.observe(m);
    ui.expire_notice();
    if !m.screen_off {
        SEEN.with_borrow_mut(|seen| {
            let modal = format!("{:?}", m.navigation.modal);
            let modal = modal
                .split(['(', ')'])
                .filter(|w| *w != "Some")
                .take(3)
                .collect::<Vec<_>>()
                .join(" ");
            for what in [
                format!("{:?}", m.screen),
                format!("modal {modal}"),
                format!("keyboard {}", ui.keyboard.is_some()),
            ] {
                *seen.entry(what).or_default() += 1;
            }
        });
        let tracks = std::mem::take(&mut m.library.tracks);
        ui.normalize(m, &tracks);
        m.library.tracks = tracks;
        let frame = ui.draw(m, &m.library.tracks, false);
        assert!(!frame.is_empty(), "an empty picture on {:?}", m.screen);
        assert!(
            frame.len() < 20_000,
            "{} pieces in one picture on {:?}",
            frame.len(),
            m.screen
        );
        for q in &frame {
            assert!(
                [q.x, q.y, q.w, q.h]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() < 1e6),
                "a piece drawn at {} {} {} {} on {:?}",
                q.x,
                q.y,
                q.w,
                q.h,
                m.screen
            );
        }
    }
    assert!(
        m.queue.is_empty() || m.queue_position < m.queue.len(),
        "the queue is at {} of {}",
        m.queue_position,
        m.queue.len()
    );
    assert_eq!(
        m.queue.len(),
        m.queue_entry_ids.len(),
        "songs and entries in the queue"
    );
    let ids: std::collections::HashSet<_> = m.queue_entry_ids.iter().collect();
    assert_eq!(
        ids.len(),
        m.queue_entry_ids.len(),
        "an entry is in the queue twice"
    );
    assert!(
        m.navigation.stack.len() <= 64,
        "{} screens deep",
        m.navigation.stack.len()
    );
    assert_eq!(
        m.navigation.stack.len(),
        m.navigation.history.len(),
        "screens and places to go back to"
    );
    assert!(
        m.navigation.remembered.len() <= 32,
        "{} places remembered",
        m.navigation.remembered.len()
    );
}

fn play(steps: &[Step], broken: bool) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| {
        let mut m = app(Screen::Home);
        let mut ui = radios();
        ui.ui_motion = steps.len() % 2 == 1;
        for (at, step) in steps.iter().enumerate() {
            let began = Instant::now();
            match *step {
                Step::Press(action) => {
                    assert!(
                        !(broken && m.screen == Screen::Queue && action == Action::ContextMenu),
                        "{PLANTED}"
                    );
                    press(&mut ui, &mut m, action, false);
                }
                Step::World(kind, dice) => world(&mut ui, &mut m, kind, dice),
            }
            look(&mut ui, &mut m);
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "step {at} {step:?} took {:?}",
                began.elapsed()
            );
        }
        // From anywhere, Back leads home.
        m.screen_off = false;
        m.platform.battery = BatteryState::default();
        for _ in 0..80 {
            if m.screen == Screen::Home && m.navigation.modal.is_none() && ui.keyboard.is_none() {
                break;
            }
            // The keyboard is left with Back held.
            let held = ui.button_context(&m).keyboard;
            press(&mut ui, &mut m, Action::Back, held);
            look(&mut ui, &mut m);
        }
        assert!(
            m.screen == Screen::Home && m.navigation.modal.is_none(),
            "80 times Back stays on {:?} {:?}, {:?}",
            m.screen,
            m.navigation.filter,
            m.navigation.modal
        );
        let saved = serde_json::to_vec(&m).expect("the session cannot be saved");
        serde_json::from_slice::<AppModel>(&saved).expect("the saved session cannot be read");
    }))
    .map_err(|e| {
        let text = e.downcast_ref::<String>().cloned();
        text.or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    })
}

/// The same fault: what it says up to the first number.
fn same(a: &str, b: &str) -> bool {
    let words = |s: &str| {
        s.chars()
            .take_while(|c| !c.is_ascii_digit())
            .take(60)
            .collect::<String>()
    };
    words(a) == words(b)
}

/// Drop ever smaller runs of steps while the fault stays.
fn shorten(mut steps: Vec<Step>, broken: bool, why: &str) -> Vec<Step> {
    let mut whole = steps.len();
    let mut size = whole / 2;
    while size > 0 {
        let mut at = 0;
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + size).min(steps.len()));
            if play(&fewer, broken).is_err_and(|e| same(&e, why)) {
                steps = fewer;
            } else {
                at += size;
            }
        }
        size /= 2;
        // What is left may now go in longer runs.
        if size == 0 && steps.len() < whole {
            whole = steps.len();
            size = whole / 2;
        }
    }
    steps
}

fn setting(name: &str, otherwise: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(otherwise)
}

thread_local!(static SEEN: RefCell<std::collections::BTreeMap<String, usize>> = const { RefCell::new(std::collections::BTreeMap::new()) });
thread_local!(static HUNTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Each different fault of these seeds, shortened.
fn hunt(seeds: std::ops::Range<u64>, count: usize, broken: bool) -> Vec<(u64, Vec<Step>, String)> {
    static QUIET: std::sync::Once = std::sync::Once::new();
    QUIET.call_once(|| {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !HUNTING.get() {
                hook(info);
            }
        }));
    });
    HUNTING.set(true);
    let mut found: Vec<(u64, Vec<Step>, String)> = vec![];
    for seed in seeds {
        let all = steps(seed, count);
        let Err(why) = play(&all, broken) else {
            continue;
        };
        if found.iter().any(|f| same(&f.2, &why)) || (broken && why != PLANTED) {
            continue;
        }
        let short = shorten(all, broken, &why);
        found.push((seed, short, why));
        if broken || found.len() >= 12 {
            break;
        }
    }
    HUNTING.set(false);
    found
}

#[test]
fn a_monkey_at_the_buttons_breaks_nothing() {
    let first = setting("MONKEY_SEED", 1);
    let found = hunt(
        first..first + setting("MONKEY_RUNS", 30),
        setting("MONKEY_STEPS", 300) as usize,
        false,
    );
    // With --nocapture: where it has been, in frames.
    SEEN.with_borrow(|seen| println!("{} places: {seen:?}", seen.len()));
    let told: Vec<String> = found
        .iter()
        .map(|(seed, steps, why)| format!("seed {seed}: {why}\n  {steps:?}"))
        .collect();
    assert!(found.is_empty(), "{}", told.join("\n"));
}

#[test]
fn the_monkey_finds_a_planted_fault_and_tells_the_shortest_way() {
    let found = hunt(1..200, 300, true);
    let (_, steps, why) = found.first().expect("the planted fault was not found");
    assert_eq!(why, PLANTED);
    assert!(steps.len() <= 4, "{steps:?}");
}
