//! Startup and the main loop: `run` builds the runtime and drives input, playback, the platform and the screen.
use crate::*;
use reborn_core::copies;
mod render;
pub(crate) mod track_art;
use reborn_platform::{changes, party::For};
mod watch;
use std::ops::ControlFlow;
use std::sync::mpsc::TryRecvError;

/// After a start the platform tells of a cable that was plugged in all along within this.
const CABLE_SETTLES: Duration = Duration::from_secs(10);

fn chapter_reader(headless: bool) -> Option<books::ChapterReader> {
    if headless {
        None
    } else {
        books::ChapterReader::spawn().ok()
    }
}

/// The saved session; a damaged one's readable settings with the queue of its newest copy.
fn open_session(path: &Path, log: &Observer) -> AppModel {
    let error = match AppModel::restore(path) {
        Ok(model) => return model,
        Err(error) => error,
    };
    if error.kind() == std::io::ErrorKind::NotFound {
        // A first start, or a reset: copies from before it must not come back.
        copies::forget(path);
        return AppModel::default();
    }
    if copies::unreadable(&error) {
        log.emit(
            Level::Warn,
            "core",
            "session_unread",
            "Saved session could not be opened; it is left as it is",
            None,
            json!({"path":path,"error":error.to_string()}),
        );
        return copies::unread(path, |b| AppModel::read(b).ok()).unwrap_or_default();
    }
    // Keep the refused file (a newer Reborn may read it again after the
    // update is installed once more) and every setting this one knows.
    let salvaged = salvage::session(path);
    let (copy, kept) = copies::restore(path, |b| AppModel::read(b).ok());
    let copied = copy.is_some();
    let recovered = salvaged.is_some();
    let copy = copy.unwrap_or_default();
    let refused = kept.as_deref().unwrap_or(path);
    let settings = salvage::settings(refused, &copy.settings);
    log.emit(
        Level::Warn,
        "core",
        "restore_failed",
        "Saved session was rejected; starting with what can be read of it",
        None,
        json!({"path":path,"error":error.to_string(),"copy":copied,
            "settings_recovered":settings.is_some(),"queue_recovered":recovered,
            "kept":kept}),
    );
    let mut model = salvaged.unwrap_or(copy);
    if let Some(settings) = settings {
        model.settings = settings;
        // Until something changes nothing is saved, and the file is the older copy by now.
        let _ = model.checkpoint(path);
    }
    model
}

/// The library's answer, if there is one. A reader that ended without answering is an error: waited
/// for, it would hold sleep off for good.
fn catalog_answer<T>(rx: &Receiver<Result<T, String>>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(answer) => Some(answer),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("the library did not answer".into())),
    }
}

/// The scan at the start; internal storage waits in it while its songs are not all the player's.
fn first_scan(
    folder: PathBuf,
    scanner: &Scanner,
    sources: &[Source],
) -> Result<live::Owner, String> {
    let owner = live::Owner::new(folder);
    scanner.hold(owner.holds(uptime()));
    if owner.known() {
        // A player before this one may have met songs that were not its own yet.
        scanner.owe();
    }
    scanner.scan(sources.to_vec())?;
    Ok(owner)
}

/// Seconds since the start of the system, sleep included.
fn uptime() -> f64 {
    reborn_platform::scrobble::boottime_ms() as f64 / 1000.
}

/// What a finished library scan tells the owner. A scan the owner asked for
/// is always answered; one the player started itself (at the start, when a
/// card appears, after a USB transfer) speaks only to say that new songs
/// were read.
pub(crate) fn scan_toast(songs: u64, rescanned: u64, asked: bool) -> Option<String> {
    if rescanned > 0 && songs > 1 {
        return Some(format!("{} new songs added", rescanned.min(songs)));
    }
    if !asked {
        return None;
    }
    Some(match songs {
        0 => "Scan complete. No music found.".to_owned(),
        1 => "Scan complete. 1 song in your library.".to_owned(),
        n => format!("Scan complete. {n} songs in your library."),
    })
}

pub(crate) fn run() -> Result<(), String> {
    let process_started = Instant::now();
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let performance = performance::Trace::new(option(&args, "--performance-trace"));
    if args.iter().any(|s| s == "--default-settings") {
        let value = json!({"session_schema":reborn_core::SESSION_SCHEMA_VERSION,
            "settings":reborn_core::Settings::default()});
        writeln!(std::io::stdout(), "{value}").map_err(|e| e.to_string())?;
        return Ok(());
    }
    if args.iter().any(|s| s == "--version") {
        let _ = writeln!(std::io::stdout(), "{}", reborn_core::BUILD_LABEL);
        return Ok(());
    }
    if args.iter().any(|s| s == "--help") {
        let _ = writeln!(
            std::io::stdout(),
            "reborn [--headless --data-dir DIR --socket PATH --music-dir DIR --fixtures DIR] [--performance-trace PATH]"
        );
        return Ok(());
    }
    let headless = args.iter().any(|s| s == "--headless");
    let old_ways = client::OldWays::settle();
    if !headless && reborn_platform::contract::maintenance_pending() {
        return Err("owner maintenance is incomplete; resume through y2-platform reset".into());
    }
    if !headless && !storage::data_ready() {
        return Err("Y2DATA is not ready; refusing mutable data on Y2ROOT".into());
    }
    let root = PathBuf::from(option(&args, "--data-dir").unwrap_or("/data/reborn".into()));
    if !headless && root != Path::new("/data/reborn") {
        return Err("production data directory must be /data/reborn".into());
    }
    for p in [
        root.clone(),
        root.join("state"),
        root.join("cache"),
        root.join("logs"),
        root.join("diagnostics"),
    ] {
        unsaved::secure_dir(&p)?
    }
    let log = Observer::new(&root.join("logs")).map_err(|e| e.to_string())?;
    let _last_lines = log.last_lines();
    log.install_panic_hook(reborn_core::BUILD_LABEL);
    reborn_platform::install_signals();
    copies::count_starts_by(client::this_start);
    reborn_media::initialize_logging(log.clone());
    reborn_audio::initialize_logging(log.clone());
    log.emit(Level::Info,"startup","starting","Reborn Baseline 01",None,json!({"version":reborn_core::BUILD_LABEL,"ffmpeg":reborn_media::version(),"headless":headless,"old_ways":format!("{old_ways:?}"),"process_setup_ms":process_started.elapsed().as_millis()}));
    let session_path = root.join("state/session.json");
    let mut model = open_session(&session_path, &log);
    startup_phase(&log, process_started, "model_restored");
    if !headless {
        // A previous instance may have ended on the dark shutdown frame.
        let _ = power::blank(false);
        model.platform.brightness_available = power::brightness_available();
        // The battery first: Battery Saver may cap the brightness.
        model.platform.battery = power::battery(&power::status());
        if model.platform.brightness_available {
            let _ = power::set_brightness(model.effective_brightness());
        }
        // The wired level and DAC filter, before anything plays.
        if let Err(e) =
            reborn_audio::wired_configure(model.settings.hp_level, model.settings.dac_filter)
        {
            log.emit(
                Level::Warn,
                "audio",
                "wired_configure_failed",
                &e,
                None,
                json!({}),
            );
        }
    }
    // Open the display as soon as the process is alive. The first bounded
    // frame below hands KMS to Reborn while storage and library workers start.
    let graphics = if headless {
        log.health_set(
            "graphics",
            HealthState::Unavailable,
            true,
            "explicit headless mode",
        );
        None
    } else {
        match Renderer::open(&reborn_ui::atlases(), log.clone()) {
            Ok(g) => Some(g),
            Err(e) => {
                log.health_set("graphics", HealthState::Failed, true, &e);
                log.emit(
                    Level::Error,
                    "graphics",
                    "startup_failed",
                    &e,
                    None,
                    json!({}),
                );
                return Err(format!("screen: {e}"));
            }
        }
    };
    startup_phase(&log, process_started, "graphics_ready");
    // The player animates (Beta 7.2); previews and tests draw still frames.
    let mut ui = Ui::default();
    ui.ui_motion = !model.battery_saver_active();
    // The early splash keeps the display, showing real startup progress, until
    // the first complete UI frame below is ready. That frame is the hand-off:
    // it is presented under a full boot-screen cover that dissolves at once.
    let first_frame_presented = false;
    let first_interactive_presented = false;
    let initial_library_ready = false;
    let initial_platform_ready = false;
    if let Some(m) = option(&args, "--music-dir") {
        model.settings.music_directory = m.into();
    } else if !headless && storage::platform_manages_media() {
        // The platform decides where internal music lives (Y2Media once mounted, else Y2DATA),
        // whatever an older settings file recorded.
        model.settings.music_directory = storage::internal_music_directory();
    }
    if !headless
        && !model.settings.music_directory.starts_with("/data/")
        && !model
            .settings
            .music_directory
            .starts_with("/media/internal/")
    {
        return Err("internal music must live under Y2DATA or Y2Media".into());
    }
    make_music_folder(&model.settings.music_directory, &log);
    if !headless && storage::sd_present() && !storage::platform_manages_media() {
        let _ = storage::mount_sd();
    }
    model.play_stats = reborn_core::play_stats::PlayStats::load(&root.join(scrobbling::PLAY_STATS));
    model.marks = reborn_core::marks::Marks::load(&root.join(marks::FILE));
    model.alarms = alarms::load(&root);
    model.smart = reborn_core::smart::SmartLists::load(&root.join(marks::SMART_FILE));
    model.sources = if headless {
        vec![Source {
            id: "internal".into(),
            kind: reborn_core::MediaSource::Internal,
            root: model.settings.music_directory.clone(),
            online: true,
            mount: "host-test".into(),
            mount_id: None,
        }]
    } else {
        storage::sources(&model.settings.music_directory)
    };
    startup_phase(&log, process_started, "storage_ready");
    let socket =
        PathBuf::from(option(&args, "--socket").unwrap_or("/run/reborn/control.sock".into()));
    let (db, not_saved) = unsaved::library(&root, &socket, &log)?;
    log.emit(
        Level::Info,
        "startup",
        "database_ready",
        "Database open completed",
        None,
        json!({"elapsed_ms":process_started.elapsed().as_millis()}),
    );
    db.sources(model.sources.clone())?;
    let initial_catalog = db.catalog()?;
    let helpers = reborn_library::tag_helper::Helpers::this_player();
    let scanner = Scanner::spawn_with(db.clone(), log.clone(), helpers)?;
    let owner = first_scan(changes::FOLDER.into(), &scanner, &model.sources)?;
    startup_phase(&log, process_started, "library_workers_ready");
    let inputs = if headless {
        None
    } else {
        Some(input::InputManager::open())
    };
    log.health_set(
        "input",
        if inputs.as_ref().is_some_and(|i| i.count() > 0) {
            HealthState::Ok
        } else {
            HealthState::Unavailable
        },
        true,
        "evdev mapping",
    );
    log.health_set("storage", HealthState::Ok, true, "Y2DATA ready");
    log.health_set(
        "audio",
        if reborn_audio::wired_device().is_ok() {
            HealthState::Ok
        } else {
            HealthState::Unavailable
        },
        true,
        "ALSA card discovery",
    );
    startup_phase(&log, process_started, "core_services_ready");
    let playback = playback::Playback::spawn(log.clone())?;
    startup_phase(&log, process_started, "audio_ready");
    // Before the radios: Bluetooth's status wakes the UI's wait through it.
    let server = reborn_control::Server::spawn(&socket, log.clone()).map_err(|e| e.to_string())?;
    let wifi = if headless {
        None
    } else {
        Some(wifi::Wifi::spawn(log.clone()).map_err(|e| e.to_string())?)
    };
    let bluetooth = if headless {
        None
    } else {
        let wake = server.notifier().map_err(|e| e.to_string())?;
        Some(bluetooth_service(&log, wake, &model)?)
    };
    startup_phase(&log, process_started, "radio_workers_ready");
    let diagnostics = diagnostics::Diagnostics::spawn(
        log.clone(),
        db.clone(),
        PathBuf::from(option(&args, "--fixtures").unwrap_or("/usr/share/reborn/fixtures".into())),
        root.join("diagnostics"),
    )
    .map_err(|e| e.to_string())?;
    let background = background::Gate::new(&model.settings.music_directory, &model.sources);
    let booting = headless || reborn_platform::contract::boot_screen_is_up();
    let undated = reborn_platform::scrobble::Lines::new(root.join(scrobbling::UNDATED));
    let mut rt = Runtime {
        queued_platform: None,
        update_idle_since: None,
        films_written: 0,
        zone_lookup_again: false,
        scan_asked: false,
        listening: Listening {
            chapter_reader: chapter_reader(headless),
            lost_peer: LostPeer::at_start(
                model.last_headphones.take(),
                !headless && bluetooth::enabled(),
                Instant::now(),
            ),
            ..Listening::new(playback)
        },
        bluetooth_off_by_user: false,
        interaction_hints: reborn_platform::workload::Hints::default(),
        model,
        ui,
        platform: if headless {
            None
        } else {
            Some(client::Client::spawn().map_err(|e| e.to_string())?)
        },
        platform_refresh_pending: false,
        apps_reply: Some(crate::runtime::list_apps()),
        skin_store: Default::default(),
        card: Default::default(),
        deleting: vec![],
        large_picture: Default::default(),
        app_store: Default::default(),
        skin_on_trial: false,
        platform_observed: false,
        announced_setup: false,
        asked_reports: false,
        // After an app (or a restart) no boot screen is up whose place the first frame takes.
        boot_fade: if booting {
            reborn_ui::BOOT_FADE_FRAMES
        } else {
            0
        },
        cable_known_until: (!booting).then(|| Instant::now() + CABLE_SETTLES),
        thumbs: if headless {
            None
        } else {
            Some(artwork::Worker::spawn().map_err(|e| e.to_string())?)
        },
        log: log.clone(),
        db,
        scanner,
        wifi,
        bluetooth,
        wifi_state: Default::default(),
        bt_state: Default::default(),
        graphics,
        graphics_recovery: graphics_recovery::Recovery::default(),
        woke_at: None,
        last_action: String::new(),
        power: power::status(),
        kernel_events: Arc::new(Mutex::new(Vec::new())),
        background,
        lyrics: lyrics::Controller::new(root.join(lyrics::FOLDER)),
        art: false,
        art_square: Vec::new(),
        history_seen: None,
        history_track: None,
        dirty: DirtyState {
            render: true,
            persistence: false,
            position: false,
        },
        root: root.clone(),
        radio_favorites: reborn_platform::radio::load_favorites(&root.join("state/radio.json")),
        radio_current: None,
        radio_sequence: 0,
        whats_new_reply: None,
        whats_new_asked: false,
        radio_replies: std::sync::mpsc::channel(),
        radio_directory: Arc::new(Mutex::new(None)),
        radio_live: None,
        radio_list: vec![],
        scrobbles: reborn_core::scrobble::Tracker::default(),
        scrobbles_undated: undated.load(),
        undated_file: undated,
        undated_failed: false,
        scrobble_queue: reborn_platform::scrobble::Queue::new(root.join("state/scrobbles.jsonl")),
        clock_status: reborn_platform::scrobble::TIME_STATUS.into(),
        clock_trusted: None,
        clock_dates: false,
        marks_retry: Default::default(),
        session_retry: Default::default(),
        not_saved,
        lastfm: scrobbling::LastFm::load(&root),
        radio_logos: if headless {
            None
        } else {
            LogoFetcher::spawn(root.join("cache"))
        },
        radio_art: None,
        radio_art_pending: None,
        asked_art: None,
        art_owner: None,
        art_held: None,
        listener: for_you::Listener::new(&root, headless),
        playlist_worker: playlists::Worker::spawn(Some(root.join("cache/playlists.json"))),
        headless,
        last_activity: Instant::now(),
        query: Some(initial_catalog),
        input_resume: false,
        sleep_prepared: false,
        sleep_prepared_since: None,
        dark_since: None,
        sleep_attempt: None,
        sleep_refusals: 0,
        sleep_try_prepared: false,
        sleep_block_told: false,
        sleepless_off_asked: false,
        unused: Default::default(),
        sleep_refused_for_charger: false,
        sleep_requested_at: None,
        power_sleep_at: None,
        wifi_idle_off: false,
        idle_note: Some(socket.with_file_name("radios-idle")),
        request_shutdown: power::request_shutdown,
        wifi_idle_failed: false,
        reached_from_afar: reborn_platform::tailnet::reached_from_afar,
        wifi_glance: false,
        wifi_alone: Default::default(),
        wifi_alone_untold: false,
        near: Default::default(),
        unpairing: None,
        bt_idle_off: false,
        bt_restoring: None,
        awake_published: None,
        timeout_published: None,
        parties: Default::default(),
    };
    rt.model.library.shelf = books::load_shelf(&root.join("state/books.json"));
    rt.listening.shelf_written = rt.model.library.shelf.clone();
    rt.load_unread();
    rt.model.library.films = video::load_films(&root.join("state"));
    rt.ui.radio.favorites = rt
        .radio_favorites
        .iter()
        .map(|s| s.key().to_owned())
        .collect();
    rt.lastfm_view();
    if !rt.model.settings.theme.is_empty() {
        // A skin on a missing SD card or a refused skin falls back to Reborn's
        // own look for this session; the choice stays for the next start.
        rt.start_saved_skin();
    }
    if !headless {
        rt.idle_restore_after_restart();
    }
    rt.after_app();
    startup_phase(&log, process_started, "runtime_ready");
    let last_snapshot = Arc::new(Mutex::new(json!({"starting":true})));
    let watcher = last_snapshot.clone();
    let kernel_history = rt.kernel_events.clone();
    let observation_authority = rt.background.authority();
    let (observation_requests, observation_rx) =
        std::sync::mpsc::sync_channel::<background::Request>(1);
    let (observation_tx, observations) = std::sync::mpsc::sync_channel::<Observation>(1);
    let wl = log.clone();
    let diagnostic_root = root.join("diagnostics");
    // Set by the main loop: dark and quiet, the watchdog's pass is longer.
    let dark_quiet = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watchdog_dark = dark_quiet.clone();
    Watchdog {
        wl,
        watcher,
        kernel_history,
        watchdog_dark,
        observation_rx,
        observation_authority,
        observation_tx,
        diagnostic_root,
        headless,
    }
    .spawn()?;
    let inputs = inputs;
    // #28: the headphone jack, when the kernel reports it.
    let jack = if headless {
        None
    } else {
        reborn_platform::jack::Jack::open().ok()
    };
    if let Some(j) = &jack {
        rt.listening.headphones = j.current();
        rt.model.speaker_active = rt.speaker_route();
    }
    // The start is always on the jack output: its equalizer, or the speaker's (#222).
    rt.follow_output_eq();
    // #28: the vibration motor, when the kernel has one (Linux with VIBR).
    let seek_ticked: Option<Instant> = None;
    let motor = if headless {
        None
    } else {
        reborn_platform::haptics::Motor::open()
            .map_err(|e| {
                log.emit(
                    Level::Info,
                    "input",
                    "haptics_unavailable",
                    &e.to_string(),
                    None,
                    json!({}),
                )
            })
            .ok()
    };
    let workload_tick = Instant::now();
    // The last observation request and snapshot (`dark` spaces them out),
    // and whether the snapshot was taken dark and quiet.
    let observed = Instant::now();
    let (snapshot_taken, snapshot_quiet) = (Instant::now(), false);
    let was_dark = rt.model.screen_off;
    let (periodic, checkpoint, render_time) = (
        Instant::now(),
        Instant::now(),
        Instant::now() - Duration::from_secs(1),
    );
    let monitor: Option<(Instant, SyncSender<Response>, u64, Vec<Value>)> = None;
    let action_router = input::ActionRouter::new();
    let input_screen_off = rt.model.screen_off;
    let last_sd = storage::sd_present();
    // The start scan covers what was copied before this start (the platform keeps its last
    // generation across app restarts), so only a later change asks for another scan.
    let usb_refresh = storage::TransferRefresh::since(storage::usb_changes().0);
    let observation_pending = None;
    let xrun_bundle = 0.;
    let shutdown_intent = None;
    let player = if headless {
        None
    } else {
        let wake = server.notifier().map_err(|e| e.to_string())?;
        avrcp::Player::spawn_notified(log.clone(), move || {
            use std::io::Write;
            let _ = (&wake).write(&[1]);
        })
        .ok()
    };
    let player_publish = Instant::now() - Duration::from_secs(1);
    let platform_refresh = Instant::now() - Duration::from_secs(30);
    // Automatic time zone (Beta 7.1): one lookup per Wi-Fi network, in the
    // background; a failed one is tried again after ten minutes.
    let (zone_tx, zone_rx) = std::sync::mpsc::channel::<(String, Result<String, String>)>();
    let zone_found_on: Option<String> = None;
    let zone_tried: Option<Instant> = None;
    let zone_in_flight = false;
    let download_poll = Instant::now();
    let last_platform_screen = rt.model.screen;
    let auto_output = AutoOutput::default();
    let mut main_loop = MainLoop {
        log,
        process_started,
        performance,
        server,
        diagnostics,
        inputs,
        jack,
        motor,
        player,
        observation_requests,
        observations,
        last_snapshot,
        dark_quiet,
        zone_tx,
        zone_rx,
        first_frame_presented,
        first_interactive_presented,
        initial_library_ready,
        initial_platform_ready,
        seek_ticked,
        workload_tick,
        xrun_guard: reborn_platform::workload::XrunGuard::default(),
        observed,
        snapshot_taken,
        snapshot_quiet,
        was_dark,
        periodic,
        checkpoint,
        render_time,
        monitor,
        action_router,
        input_screen_off,
        last_sd,
        card_here: storage::sd_here,
        usb_refresh,
        observation_pending,
        xrun_bundle,
        dropouts: watch::Dropouts::default(),
        frames: watch::Frames::default(),
        shutdown_intent,
        player_publish,
        player_state: Default::default(),
        platform_refresh,
        zone_lookup: reborn_platform::geo::zone,
        zone_found_on,
        zone_tried,
        zone_in_flight,
        download_poll,
        last_platform_screen,
        auto_output,
        live: live::Live::new(
            changes::FOLDER.into(),
            changes::CABLES.into(),
            Instant::now(),
        ),
        owner,
        due: Default::default(),
    };
    while !reborn_platform::stop_requested() {
        if main_loop.pass(&mut rt).is_break() {
            break;
        }
    }
    let MainLoop {
        log,
        shutdown_intent,
        ..
    } = main_loop;
    let farewell = shut_down(&mut rt, &log, shutdown_intent.as_ref());
    let screen_lost = rt.graphics_recovery.given_up().map(str::to_owned);
    // Keep the DRM device (and its dark frame) open until the process exits;
    // the platform powers the panel down after the acknowledgement.
    let _keep_scanout = farewell;
    if let Some(w) = rt.wifi {
        let _ = w.commands.try_send(wifi::Command::Stop);
    }
    if let Some(b) = rt.bluetooth {
        let _ = b.commands.try_send(bluetooth::Command::Stop);
    }
    let _ = fs::remove_file(socket);
    log.emit(
        Level::Info,
        "core",
        "shutdown",
        "Reborn stopped",
        None,
        json!({}),
    );
    match screen_lost {
        Some(message) => Err(format!("screen: {message}")),
        None => Ok(()),
    }
}

/// The watchdog thread: the kernel's event history, the battery and media observations the main loop
/// asks for (a request ends its wait at once; dark and quiet, a pass is longer), and a diagnostic
/// bundle when health turns failed.
struct Watchdog {
    wl: Observer,
    /// The main loop's last snapshot, for that bundle.
    watcher: Arc<Mutex<Value>>,
    kernel_history: Arc<Mutex<Vec<String>>>,
    watchdog_dark: Arc<std::sync::atomic::AtomicBool>,
    observation_rx: std::sync::mpsc::Receiver<background::Request>,
    observation_authority: background::Authority,
    observation_tx: SyncSender<Observation>,
    diagnostic_root: PathBuf,
    headless: bool,
}

impl Watchdog {
    fn spawn(self) -> Result<(), String> {
        let Watchdog {
            wl,
            watcher,
            kernel_history,
            watchdog_dark,
            observation_rx,
            observation_authority,
            observation_tx,
            diagnostic_root,
            headless,
        } = self;
        thread::Builder::new()
            .name("watchdog".into())
            .spawn(move || {
                let mut last_failed = false;
                let mut kernel_reader = kernel_events::KernelEvents::default();
                loop {
                    if let Some(events) = kernel_reader.poll() {
                        if let Ok(mut history) = kernel_history.lock() {
                            *history = events;
                        }
                    }
                    // A request (the main loop's observation) ends the wait at once.
                    let pass = if watchdog_dark.load(std::sync::atomic::Ordering::Relaxed) {
                        dark::WATCHDOG
                    } else {
                        Duration::from_secs(1)
                    };
                    match observation_rx.recv_timeout(pass) {
                        Ok(request) => {
                            let started = Instant::now();
                            if let Some((power, media)) =
                                observation_authority.run(&request, || {
                                    (
                                        power::status(),
                                        (!headless).then(|| {
                                            (
                                                // A card lent to the computer is gone for the player.
                                                storage::sd_here(),
                                                storage::sources(&request.music),
                                            )
                                        }),
                                    )
                                })
                            {
                                let _ = observation_tx.try_send(Observation {
                                    request,
                                    power,
                                    media,
                                    elapsed_ms: started.elapsed().as_secs_f64() * 1000.,
                                });
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    let failed = wl.failed();
                    if failed && !last_failed {
                        wl.emit(
                            Level::Error,
                            "diagnostics",
                            "worker_or_subsystem_failed",
                            "Health transitioned to failed",
                            None,
                            json!({"unwell":wl.unwell()}),
                        );
                        if let Ok(s) = watcher.try_lock() {
                            let _ = wl.diagnostic(&diagnostic_root, s.clone(), true);
                        }
                    }
                    last_failed = failed;
                    if reborn_platform::stop_requested() {
                        break;
                    }
                }
            })
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

/// The display, its last UI frame, the closing label and the transition plan, kept open while the
/// process ends.
type Farewell = (
    Renderer,
    Vec<reborn_graphics::Quad>,
    &'static str,
    reborn_ui::ShutdownPlan,
);

/// What the end of the process is for: the platform's own power-off, or only Reborn.
fn ending(intent: Option<&reborn_core::platform::ShutdownIntent>) -> For {
    match intent {
        Some(_) => For::PowerOff,
        None => For::Stop,
    }
}

/// Platform shutdown contract: present the transition, save state, close audio and the database, end
/// on a dark frame with the backlight off, then acknowledge. The platform's own deadline bounds all of
/// this; it proceeds without us if Reborn hangs or crashes. The display stays with the caller.
fn shut_down(
    rt: &mut Runtime,
    log: &Observer,
    shutdown_intent: Option<&reborn_core::platform::ShutdownIntent>,
) -> Option<Farewell> {
    let what = ending(shutdown_intent);
    let deadline = rt.parties.begin(what);
    let mut farewell = shutdown_intent.and_then(|intent| {
        rt.model.platform.shutting_down = Some(intent.clone());
        rt.model.navigation.modal = None;
        let last = rt.ui.draw(&rt.model, &rt.model.library.tracks, rt.art);
        let closing = reborn_ui::closing_label(intent.restart, intent.low_battery);
        let plan = reborn_ui::shutdown_plan(intent.low_battery);
        rt.graphics.take().map(|g| (g, last, closing, plan))
    });
    // The UI dissolves into the shutdown screen, which says "Saving" while the
    // real save below runs; its status then becomes the closing label.
    if let Some((g, last, closing, plan)) = farewell.as_mut() {
        for frame in 0..plan.close_frame {
            let started = Instant::now();
            let _ = g.render(&reborn_ui::shutdown_frame(last, frame, closing, *plan));
            thread::sleep(Duration::from_millis(34).saturating_sub(started.elapsed()));
        }
    }
    rt.listening_stop();
    rt.model.invalidate();
    let mut shutdown_ready = true;
    if let Err(e) = rt.listening.playback.shutdown(rt.model.generation) {
        shutdown_ready = false;
        log.emit(
            Level::Error,
            "audio",
            "shutdown_failed",
            &e,
            None,
            json!({}),
        );
    }
    let _ = rt.listening.sound.release();
    rt.model.playback = PlaybackState::Paused;
    rt.listening.pending_reconfiguration = None;
    rt.marks_now();
    rt.checkpoint();
    rt.skin_lasted();
    // One that failed is not mended by the platform's waiting for it.
    shutdown_ready &= !rt.dirty.persistence || rt.session_retry.failed();
    rt.scanner.stop();
    if let Err(error) = rt.db.shutdown(Duration::from_secs(2)) {
        shutdown_ready = false;
        log.emit(
            Level::Error,
            "database",
            "shutdown_failed",
            &error,
            None,
            json!({}),
        );
    }
    // After the save; refusals do not count here.
    let _ = rt.parties.settle(what, deadline);
    rt.sync_cut_off();
    if let Some((g, last, closing, plan)) = farewell.as_mut() {
        for frame in plan.close_frame..plan.frames {
            let started = Instant::now();
            let _ = g.render(&reborn_ui::shutdown_frame(last, frame, closing, *plan));
            thread::sleep(Duration::from_millis(34).saturating_sub(started.elapsed()));
        }
        // Final dark frame first, then the backlight: the panel never shows a
        // white, stale or console framebuffer while it is lit. One refresh
        // lets the black frame reach the panel before its light goes out.
        let _ = g.render(&reborn_ui::black_frame());
        thread::sleep(Duration::from_millis(34));
        if let Err(error) = power::blank(true) {
            log.emit(
                Level::Warn,
                "power",
                "backlight_off_failed",
                &error,
                None,
                json!({}),
            );
        }
        // The screen is off for good: the DAC need not wait for it.
        hold_dac(log, false);
        log.emit(
            Level::Info,
            "power",
            "shutdown_presented",
            "Shutdown transition presented",
            None,
            json!({"frames":farewell.as_ref().map_or(0, |f| f.3.frames) + 1}),
        );
    }
    if let Some(intent) = shutdown_intent {
        if let Err(error) = power::acknowledge_shutdown(&intent.id, shutdown_ready) {
            log.emit(Level::Warn, "power", "ack_failed", &error, None, json!({}));
        }
    }
    farewell
}

impl Runtime {
    /// The Wi-Fi worker's state, and what the page makes of it.
    fn wifi_told(&mut self, s: wifi::Status) {
        let view = wifi_view(&s);
        if view != self.ui.wifi {
            self.ui.wifi = view;
            self.ui.wifi_join_changed();
            self.dirty.mark_render();
        }
        // A failed search is on the page; the switch would only stay as it was.
        let stuck = |s: &wifi::Status| {
            s.error.as_deref() == Some(wifi::NO_RADIO_SERVICE)
                && !matches!(s.scan, reborn_core::RadioScan::Failed { .. })
        };
        if stuck(&s) && !stuck(&self.wifi_state) {
            self.ui.flash(friendly_error(wifi::NO_RADIO_SERVICE));
            self.dirty.mark_render();
        }
        if let Some(forgot) = s.forgot.filter(|_| s.forgot != self.wifi_state.forgot) {
            self.ui.flash(if forgot.all {
                "Wi-Fi networks forgotten"
            } else {
                "Some networks are still saved. Try again."
            });
            self.dirty.mark_render();
        }
        self.wifi_state = s;
    }
}

/// The folder for the player's own music.
fn make_music_folder(folder: &Path, log: &Observer) {
    let Err(error) = fs::create_dir_all(folder) else {
        return;
    };
    log.emit(
        Level::Warn,
        "storage",
        "music_folder_failed",
        "The music folder could not be made",
        None,
        json!({"error":error.to_string()}),
    );
}

/// The image build looks for this text before it gives the player a user of its own.
#[used]
static WITHOUT_ROOT: [u8; 21] = *b"reborn-without-root 1";

/// What the main loop keeps from one pass to the next besides the runtime: the devices and
/// workers only it reads, its channels, timers and flags.
pub(crate) struct MainLoop {
    log: Observer,
    process_started: Instant,
    performance: performance::Trace,
    server: reborn_control::Server,
    diagnostics: diagnostics::Diagnostics,
    inputs: Option<input::InputManager>,
    jack: Option<reborn_platform::jack::Jack>,
    motor: Option<reborn_platform::haptics::Motor>,
    player: Option<avrcp::Player>,
    observation_requests: SyncSender<background::Request>,
    observations: std::sync::mpsc::Receiver<Observation>,
    last_snapshot: Arc<Mutex<Value>>,
    /// Told to the watchdog.
    dark_quiet: Arc<std::sync::atomic::AtomicBool>,
    zone_tx: std::sync::mpsc::Sender<(String, Result<String, String>)>,
    zone_rx: std::sync::mpsc::Receiver<(String, Result<String, String>)>,
    first_frame_presented: bool,
    first_interactive_presented: bool,
    initial_library_ready: bool,
    initial_platform_ready: bool,
    seek_ticked: Option<Instant>,
    workload_tick: Instant,
    /// An underrun holds playback at the heavy class so the platform keeps every core online.
    xrun_guard: reborn_platform::workload::XrunGuard,
    observed: Instant,
    snapshot_taken: Instant,
    snapshot_quiet: bool,
    was_dark: bool,
    periodic: Instant,
    checkpoint: Instant,
    render_time: Instant,
    monitor: Option<(Instant, SyncSender<Response>, u64, Vec<Value>)>,
    action_router: input::ActionRouter,
    input_screen_off: bool,
    last_sd: bool,
    card_here: fn() -> bool,
    usb_refresh: storage::TransferRefresh,
    observation_pending: Option<background::Request>,
    xrun_bundle: f64,
    dropouts: watch::Dropouts,
    frames: watch::Frames,
    shutdown_intent: Option<reborn_core::platform::ShutdownIntent>,
    player_publish: Instant,
    /// The state at the last publish: a change of it does not wait.
    player_state: (PlaybackState, Option<reborn_core::QueueEntryId>),
    platform_refresh: Instant,
    zone_lookup: fn() -> Result<String, String>,
    zone_found_on: Option<String>,
    zone_tried: Option<Instant>,
    zone_in_flight: bool,
    download_poll: Instant,
    last_platform_screen: Screen,
    auto_output: AutoOutput,
    live: live::Live,
    owner: live::Owner,
    /// What this pass has to read (`look`).
    due: live::Due,
}

impl MainLoop {
    /// One pass of the main loop; `Break` when the platform asked to shut down or no first
    /// picture could be shown.
    fn pass(&mut self, rt: &mut Runtime) -> ControlFlow<()> {
        self.look(rt);
        self.workers(rt);
        self.usb_and_time_zone(rt);
        self.platform(rt);
        self.remote_and_shutdown(rt)?;
        self.ui_and_jack(rt);
        self.input(rt);
        self.playback_events(rt);
        self.scan_results(rt);
        self.query_results(rt);
        self.wifi_and_replies(rt);
        self.bluetooth(rt);
        self.transport_epoch(rt);
        self.control_requests(rt);
        self.observations(rt);
        self.periodic(rt);
        rt.lyrics_tick();
        self.render(rt);
        if rt.graphics_recovery.given_up().is_some() {
            return ControlFlow::Break(());
        }
        self.wait(rt);
        ControlFlow::Continue(())
    }

    /// What this pass has to read: a state's notice, or its time has come.
    fn look(&mut self, rt: &Runtime) {
        self.due = self.live.due(Instant::now(), rt.model.screen_off);
    }

    /// The control socket's wakeup, the background gate, chapters, the sleep timer and the cover and logo workers.
    fn workers(&mut self, rt: &mut Runtime) {
        // Drain before inspecting any producer queue: a later event keeps the
        // descriptor readable until the next loop and cannot be lost in wait.
        self.server.drain_wake();
        if rt.background.update(
            &rt.model.settings.music_directory,
            &rt.model.sources,
            rt.sleep_prepared,
        ) {
            self.observation_pending = None;
        }
        rt.background_ticks();
        if rt.timer_felt(Instant::now()) {
            haptic_tick(&mut self.motor, rt.model.settings.haptics, &self.log);
        }
        if rt.alarm_felt(Instant::now()) {
            haptic_tick(&mut self.motor, reborn_core::Haptics::Strong, &self.log);
        }
        // Now Playing's picture, shown below.
        let mut playing = None;
        if let Some(worker) = &mut rt.thumbs {
            // Upload finished thumbnails (a few per pass, so a burst never
            // stalls a frame), then queue what the last frame could not show.
            for _ in 0..3 {
                let Some(reply) = worker.try_reply() else {
                    break;
                };
                if self.performance.enabled() {
                    self.performance.record("artwork", json!({"decode_ms":reply.decode_ms,"cache_hit":reply.cache_hit,"pixels":reply.rgba.as_ref().map(Vec::len)}));
                }
                if reply.slot == artwork::Slot::Playing {
                    playing = Some(reply);
                    continue;
                }
                if reply.slot == artwork::Slot::Centre {
                    // Cover Flow's centre cover at full resolution.
                    if reply.rgba.is_none() && rt.ui.collection_art.get() == Some(reply.thumb) {
                        // The cover shown is gone.
                        rt.ui.collection_art.set(None);
                        rt.dirty.mark_render();
                    }
                    if let (Some(mut rgba), Some(renderer)) = (reply.rgba, rt.graphics.as_mut()) {
                        if rt.ui.round_covers() {
                            reborn_ui::art::round_corners(&mut rgba, reborn_graphics::ART_SIZE);
                        }
                        if renderer.collection_artwork(&rgba).is_ok() {
                            rt.ui.collection_art.set(Some(reply.thumb));
                            rt.dirty.mark_render();
                        }
                    }
                    continue;
                }
                match (reply.rgba, rt.graphics.as_mut()) {
                    (Some(mut rgba), Some(renderer)) => {
                        // Shaped for the look now: a reply asked for before a skin
                        // switch gets the new shape (Y2Reborn #100).
                        if rt.ui.is_icon(reply.thumb) {
                            reborn_ui::art::round_icon(&mut rgba, reborn_graphics::THUMB_SIZE);
                        } else if rt.ui.round_covers() {
                            reborn_ui::art::round_corners(&mut rgba, reborn_graphics::THUMB_SIZE);
                        }
                        if renderer.upload_thumb(reply.thumb, &rgba).is_ok() {
                            rt.ui.cover_found(reply.thumb);
                            rt.dirty.mark_render();
                        }
                    }
                    (None, renderer) => {
                        if let Some(renderer) = renderer {
                            renderer.forget_thumb(reply.thumb);
                        }
                        worker.record_failure(reply.thumb);
                        self.log.add("artwork_missing", 1.);
                        // A skin's `no_cover` picture stands in from now on (Y2Reborn #289).
                        rt.ui.mark_cover_missing(reply.thumb);
                        rt.dirty.mark_render();
                        // A logo that does not decode is not asked for again.
                        if reply.thumb >> 63 == 1 {
                            if let Some(fetcher) = &mut rt.radio_logos {
                                fetcher.settle(reply.thumb);
                            }
                        }
                    }
                    _ => {}
                }
            }
            let wanted = rt.ui.take_wanted_thumbs();
            if !rt.model.screen_off && !rt.sleep_prepared && rt.graphics.is_some() {
                let tracks = &rt.model.library.tracks;
                let jobs = wanted
                    .into_iter()
                    .filter(|(key, _)| {
                        rt.graphics
                            .as_ref()
                            .is_some_and(|g| !g.thumb_resident(*key))
                    })
                    .filter_map(|(key, index)| {
                        let track = tracks.get(index)?;
                        Some(track_art::job(&rt.model, track, key, rt.root.join("cache")))
                    })
                    .collect::<Vec<_>>();
                let mut jobs = jobs;
                // Station logos: decode the ones on disk, download the others.
                let cache = rt.root.join("cache");
                if rt.radio_logos.as_mut().is_some_and(|f| f.finished() > 0) {
                    rt.dirty.mark_render();
                }
                for (key, url) in rt.ui.take_wanted_logos() {
                    if rt.graphics.as_ref().is_some_and(|g| g.thumb_resident(key))
                        || rt.radio_logos.as_ref().is_some_and(|f| f.is_settled(key))
                    {
                        continue;
                    }
                    let file = reborn_platform::radio::logo_file(&cache, key);
                    if file.exists() {
                        jobs.push(artwork::Job {
                            thumb: key,
                            art: artwork::Art::Logo { file, icon: false },
                            cache: cache.clone(),
                        });
                    } else if rt.ui.radio.online {
                        if let Some(fetcher) = &mut rt.radio_logos {
                            fetcher.want(key, &url);
                        }
                    }
                }
                let icons = rt.ui.take_wanted_icons().into_iter();
                jobs.extend(icons.map(|(thumb, file)| artwork::Job {
                    thumb,
                    art: artwork::Art::Logo { file, icon: true },
                    cache: cache.clone(),
                }));
                if !jobs.is_empty() {
                    worker.want(jobs);
                }
                // The playing station's logo becomes Now Playing's picture.
                if !rt.art {
                    if let Some((key, url)) = rt
                        .ui
                        .radio
                        .now
                        .as_ref()
                        .and_then(|s| Some((s.logo_key()?, s.favicon.clone())))
                    {
                        let file = reborn_platform::radio::logo_file(&cache, key);
                        if file.exists() {
                            if rt.radio_art_pending != Some(key) {
                                rt.radio_art = Some(key);
                                rt.radio_art_pending = Some(key);
                                worker.want_playing(artwork::Job {
                                    thumb: key,
                                    art: artwork::Art::Logo { file, icon: false },
                                    cache: cache.clone(),
                                });
                            }
                        } else if rt.ui.radio.online {
                            if let Some(fetcher) = &mut rt.radio_logos {
                                fetcher.want(key, &url);
                            }
                        }
                    }
                }
                if let Some((key, index)) = rt.ui.take_cover_request() {
                    if let Some(track) = tracks.get(index) {
                        worker.want_cover(track_art::job(&rt.model, track, key, cache.clone()));
                    }
                }
            }
        }
        if let Some(reply) = playing {
            rt.playing_picture(reply);
        }
        rt.ask_playing_picture();
    }

    /// The USB cable and transfer receipt, and the automatic time zone lookup.
    fn usb_and_time_zone(&mut self, rt: &mut Runtime) {
        // The cable and the transfer receipt, on every screen (`live` says when): the
        // computer screen appears at once instead of with the next Settings refresh.
        if self.due.usb {
            let usb = client::usb_now();
            let was = rt.model.platform.snapshot.usb;
            if usb != was && usb != reborn_core::platform::UsbTransfer::Unknown {
                rt.model.platform.snapshot.usb = usb;
                use reborn_core::platform::UsbTransfer::{Copying, Ready};
                // A computer opening the drives lights the screen to say so.
                if rt.model.screen_off && usb == Ready && !matches!(was, Ready | Copying) {
                    if let Err(error) = rt.effect(Effect::ScreenWake) {
                        rt.ui.flash(error);
                    }
                }
                rt.dirty.mark_render();
            }
        }
        if std::mem::take(&mut rt.zone_lookup_again) {
            self.zone_found_on = None;
            self.zone_tried = None;
        }
        // The next place may have a network of the same name.
        if rt.ui.wifi.status == WifiStatus::Disconnected {
            self.zone_found_on = None;
        }
        if let WifiStatus::Connected(network) = &rt.ui.wifi.status {
            if rt.model.settings.zone_auto()
                && !self.zone_in_flight
                && self.zone_found_on.as_ref() != Some(network)
                && self
                    .zone_tried
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(600))
            {
                self.zone_in_flight = true;
                self.zone_tried = Some(Instant::now());
                let (tx, network) = (self.zone_tx.clone(), network.clone());
                let lookup = self.zone_lookup;
                let _ = thread::Builder::new()
                    .name("time-zone".into())
                    .spawn(move || {
                        let _ = tx.send((network, lookup()));
                    });
            }
        }
        if let Ok((network, result)) = self.zone_rx.try_recv() {
            self.zone_in_flight = false;
            match result {
                Ok(zone) => {
                    if rt.ui.wifi.status.network() == Some(network.as_str()) {
                        self.zone_found_on = Some(network);
                    }
                    if rt.model.settings.zone_auto() && zone != rt.model.settings.time_zone {
                        self.log.emit(
                            Level::Info,
                            "clock",
                            "zone_found",
                            "Time zone set automatically",
                            None,
                            json!({}),
                        );
                        rt.model.settings.time_zone = zone;
                        rt.checkpoint();
                        rt.dirty.mark_render();
                    }
                }
                Err(error) => self.log.emit(
                    Level::Warn,
                    "clock",
                    "zone_lookup_failed",
                    "Automatic time zone lookup failed",
                    None,
                    json!({"error": error}),
                ),
            }
        }
    }

    /// The platform snapshot and tasks, and the live update download and report records.
    fn platform(&mut self, rt: &mut Runtime) {
        rt.poll_platform();
        rt.poll_apps();
        rt.poll_app_store();
        rt.poll_store();
        if rt.skin_on_trial && self.process_started.elapsed() > skin_guard::LASTED {
            rt.skin_lasted();
        }
        if rt.platform_observed && !self.initial_platform_ready {
            self.initial_platform_ready = true;
            self.log.emit(
                Level::Info,
                "startup",
                "platform_ready",
                "First platform snapshot published",
                None,
                json!({"elapsed_ms":self.process_started.elapsed().as_millis()}),
            );
        }
        rt.ask_about_reports();
        rt.platform_tick();
        // Platform screens observe on demand; one observation after start (20 s in, after the
        // boot work) also on any other screen, so the error report question comes without opening
        // Settings. With Update Notifications on, every screen observes while online (#97).
        let update_watch = update_watch_due(
            &rt.model.settings,
            rt.model.platform.snapshot.update.daily_on,
            rt.ui.online(),
            self.platform_refresh.elapsed(),
        );
        if !rt.model.screen_off
            && !rt.platform_refresh_pending
            && rt.model.platform.busy.is_none()
            && (update_watch
                || ((platform_backed(rt.model.screen)
                    || (!rt.platform_observed
                        && self.process_started.elapsed() >= Duration::from_secs(20)))
                    && (rt.model.screen != self.last_platform_screen
                        || self.platform_refresh.elapsed()
                            >= platform_refresh_interval(rt.model.screen))))
            && self.platform_refresh.elapsed() >= Duration::from_secs(2)
        {
            if let Some(worker) = &rt.platform {
                if worker
                    .commands
                    .try_send(reborn_core::PlatformTask::Refresh)
                    .is_ok()
                {
                    rt.platform_refresh_pending = true;
                    self.platform_refresh = Instant::now();
                }
            }
        }
        self.last_platform_screen = rt.model.screen;
        // The download task answers only when it is finished: show its live
        // progress from the platform's RAM file meanwhile (OTA-48).
        if (rt
            .model
            .platform
            .busy
            .is_some_and(reborn_core::PlatformTask::is_update_stage)
            || rt.model.platform.snapshot.update.phase
                == reborn_core::platform::UpdatePhase::Downloading)
            && !rt.model.screen_off
            && self.download_poll.elapsed() >= Duration::from_millis(200)
        {
            self.download_poll = Instant::now();
            let live = client::download_progress();
            if live != rt.model.platform.download {
                rt.model.platform.download = live;
                rt.dirty.mark_render();
            }
        }
        // A report the owner started answers only when it is done: show the
        // platform's live record meanwhile, like the update download.
        if matches!(
            rt.model.platform.busy,
            Some(
                reborn_core::PlatformTask::ReportSend(_) | reborn_core::PlatformTask::ReportSave(_)
            )
        ) && !rt.model.screen_off
            && self.download_poll.elapsed() >= Duration::from_millis(200)
        {
            self.download_poll = Instant::now();
            let live = client::report_progress();
            if live != rt.model.platform.report {
                rt.model.platform.report = live;
                rt.dirty.mark_render();
            }
        }
    }

    /// AVRCP requests and the now-playing publish; a platform shutdown intent ends the loop.
    fn remote_and_shutdown(&mut self, rt: &mut Runtime) -> ControlFlow<()> {
        if let Some(player) = &self.player {
            for request in player.actions.try_iter().take(8) {
                if let Err(error) = rt.remote_press(request) {
                    rt.fail("avrcp", error);
                }
            }
            let state = (rt.model.playback, rt.model.current_entry_id());
            if state != self.player_state
                || self.player_publish.elapsed() >= Duration::from_millis(250)
            {
                self.player_state = state;
                player.publish(&rt.model);
                self.player_publish = Instant::now();
            }
        }
        if !rt.headless && self.due.shutdown {
            self.shutdown_intent = power::shutdown_intent();
            if self.shutdown_intent.is_some() {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// The UI's own ticks, the pending reconfiguration and seek, and the headphone jack.
    fn ui_and_jack(&mut self, rt: &mut Runtime) {
        rt.wifi_idle_tick();
        rt.near_tick(Instant::now());
        rt.wifi_alone_tick(Instant::now());
        rt.bluetooth_idle_tick();
        self.log.heartbeat("ui", 10);
        if rt.cable_known_until.is_some_and(|at| Instant::now() < at) {
            rt.ui.know_usb(rt.model.platform.snapshot.usb);
        }
        if rt.ui.observe(&rt.model) | rt.ui.expire_notice() | rt.ui.animating() {
            rt.dirty.mark_render();
        }
        // Once the start is over and buttons are taken.
        let started = !rt.headless && rt.boot_fade == 0 && self.first_interactive_presented;
        if started && (rt.say_not_saved() || rt.ui.offer_feel(&rt.model)) {
            rt.dirty.mark_render();
        }
        // #28: a computer connecting ticks with its message (it lights the
        // screen); never in the dark.
        if rt.ui.take_connect_tick() && !rt.model.screen_off {
            haptic_tick(&mut self.motor, rt.model.settings.haptics, &self.log);
        }
        // A glide continues after the last wheel detent; keep the short
        // interactive CPU lease alive until it rests. The playing wave keeps
        // the frame rate (`gliding`) but not the lease (Beta 7.4).
        if rt.ui.responding() && !rt.model.screen_off {
            rt.interaction_hints.interactive();
        }
        if let Some(effect) = rt.ui.power_hold_complete() {
            if let Err(error) = rt.effect(effect) {
                rt.fail("power", error);
            }
        }
        rt.poll_pending_reconfiguration();
        rt.apply_seek();
        if rt
            .listening
            .held_since
            .is_some_and(|since| since.elapsed() >= rt.hold_limit())
        {
            rt.release_hold();
        }
        if rt.model.screen_off {
            rt.interaction_hints.clear();
        }
        if std::mem::take(&mut rt.input_resume) {
            if let Some(input) = &mut self.inputs {
                for event in input.resumed() {
                    self.action_router.asleep(&event);
                }
            }
            self.action_router.reset();
            if let Some(action) = self.action_router.wake_up() {
                let effect = rt.ui.model_action(&mut rt.model, action);
                if let Err(error) = rt.effect(effect) {
                    rt.fail("ui", error);
                }
            }
        }
        if let Some(plugged) = self
            .jack
            .as_mut()
            .and_then(reborn_platform::jack::Jack::poll)
        {
            rt.listening.jack_pending = Some(plugged);
        }
        // As a user action: the reconfiguration it starts is polled to its
        // end (a bare load() left the new output prepared and never fed:
        // "Starting" for good after headphones went in, test build 157).
        if rt.listening.pending_reconfiguration.is_none() {
            if let Some(plugged) = rt.listening.jack_pending.take() {
                if !plugged && rt.listening.headphones == Some(true) {
                    self.auto_output.open_to_all();
                }
                if let Err(e) = rt.with_model_action(|runtime| runtime.jack_changed(plugged)) {
                    rt.fail("audio", e);
                }
            }
        }
    }

    /// Buttons and the wheel, and an input capture the control socket asked for.
    fn input(&mut self, rt: &mut Runtime) {
        if let Some(input) = &mut self.inputs {
            if self.input_screen_off != rt.model.screen_off {
                input.reset_wheel();
                self.input_screen_off = rt.model.screen_off;
            }
            self.action_router.begin_batch();
            for event in input.poll() {
                // The first frame is revealed under the boot cover; input only
                // counts once the finished UI is fully visible.
                if rt.boot_fade > 0 || rt.sleep_prepared {
                    self.action_router.asleep(&event);
                    continue;
                }
                if rt.locked_out(event.input) {
                    continue;
                }
                if !rt.model.screen_off {
                    rt.interaction_hints.interactive();
                }
                self.log.emit(
                    Level::Debug,
                    "input",
                    "normalized_event",
                    "Normalized physical input",
                    None,
                    json!({"device":event.device,"input":event.input}),
                );
                // Per event: an action earlier in this batch may have opened the keyboard or
                // changed the screen, and so the layout's layer (Customize > Buttons).
                self.action_router
                    .set_context(rt.ui.button_context(&rt.model));
                input.set_hold(Duration::from_millis(
                    rt.model.settings.buttons.hold.millis(),
                ));
                input.set_letter_gate(rt.model.settings.fast_scroll.gate());
                let lit = !rt.model.screen_off && !self.action_router.began_dark(&event);
                let seek_run = rt.listening.seek_run;
                let actions = self.action_router.route(&event, !rt.model.screen_off);
                for &action in &actions {
                    let action_started = Instant::now();
                    if self.performance.enabled() {
                        self.performance.record("input", json!({"action":action,"screen":rt.model.screen,"focus":rt.model.navigation.focus,"kernel_mono_us":event.kernel_mono_us}));
                    }

                    self.log.emit(
                        Level::Debug,
                        "input",
                        "action",
                        "Semantic application action",
                        None,
                        json!({"action":action}),
                    );
                    if !rt.model.screen_off || matches!(action, reborn_core::Action::ScreenWake) {
                        rt.last_activity = Instant::now();
                    }
                    let effect = rt.ui.model_action(&mut rt.model, action);
                    if effect != Effect::None {
                        rt.last_action = runtime::queue::effect_name(&effect);
                    }
                    if let Err(e) = rt.effect(effect) {
                        rt.fail("ui", e)
                    }
                    self.log.gauge(
                        "ui_action_ms",
                        action_started.elapsed().as_secs_f64() * 1000.,
                    );
                    if self.performance.enabled() {
                        self.performance.record("state", json!({"action":action,"screen":rt.model.screen,"focus":rt.model.navigation.focus,"action_ms":action_started.elapsed().as_secs_f64()*1000.,"playback":rt.model.playback,"volume":rt.model.settings.volume}));
                    }
                }
                // #28: as stock, one tick per button press on a lit screen
                // (not the press that wakes it), none for wheel steps; a held
                // Previous/Next ticks on its seek steps, at most every
                // SEEK_TICK_GAP (steps come every 90 ms: one 60 ms tick each
                // would be a buzz, as the rejected wheel ticks were). The
                // setting is read after the action, so choosing a strength
                // ticks at it.
                let seeked = rt.listening.seek_run != seek_run
                    && self
                        .seek_ticked
                        .is_none_or(|at| at.elapsed() >= SEEK_TICK_GAP);
                if input_ticks(lit, event.input, &actions, seeked) {
                    if seeked {
                        self.seek_ticked = Some(Instant::now());
                    }
                    haptic_tick(&mut self.motor, rt.model.settings.haptics, &self.log);
                }
                let when = rt.model.settings.wheel_click;
                let playing = rt.audible();
                // Over music the wheel ticks in lists, not as the volume it turns.
                let list = !playing || !rt.ui.wheel_is_playings(&rt.model);
                if list && wheel_clicks(lit, event.input, when, playing) {
                    rt.wheel_click();
                }
                if let Some((_, _, _, events)) = &mut self.monitor {
                    if events.len() < 512 {
                        events.push(json!({"device":event.device,"normalized":event.input,
                                "kernel_mono_us":event.kernel_mono_us,"actions":actions,
                                "state_applied_mono_us":input::monotonic_us(),
                                "screen":rt.model.screen,"screen_off":rt.model.screen_off,
                                "focus":rt.model.navigation.focus,"scroll":rt.model.navigation.scroll,
                                "modal_focus":rt.model.navigation.modal_focus,"volume":rt.model.settings.volume,
                                "pending_frame":!actions.is_empty() && !rt.model.screen_off && rt.dirty.render,
                                "present_return_mono_us":null}));
                    }
                }
                if self.input_screen_off != rt.model.screen_off {
                    input.reset_wheel();
                    self.input_screen_off = rt.model.screen_off;
                }
            }
        }
        if self.monitor.as_ref().is_some_and(|m| Instant::now() > m.0) {
            let (_, reply, id, events) = self.monitor.take().unwrap();
            let _ = reply.try_send(Response::ok(
                id,
                json!({"events":events,"count":events.len(),
                        "raw":self.inputs.as_mut().and_then(input::InputManager::finish_capture),
                        "clock":"CLOCK_MONOTONIC","frame_boundary":"renderer present returned"}),
            ));
        }
    }

    /// What the playback worker reports.
    fn playback_events(&mut self, rt: &mut Runtime) {
        rt.expire_held_art(Instant::now());
        for e in rt.listening.playback.take_events() {
            match e {
                playback::PlaybackEvent::Core(event) => {
                    if let Event::Position { generation, ms } = event {
                        // A pending seek's target is the position: a late
                        // report of the held stream would undo it (Previous
                        // after 3 s kept playing on, 8.30 device test).
                        if rt.listening.seek_until.is_some() {
                            continue;
                        }
                        if generation == rt.model.generation && ms != rt.model.position_ms {
                            rt.dirty.mark_position();
                            if ms / 1000 != rt.model.position_ms / 1000
                                && matches!(rt.model.screen, Screen::NowPlaying | Screen::Lyrics)
                                && !rt.model.screen_off
                            {
                                rt.dirty.mark_render();
                            }
                        }
                        rt.model.apply(Event::Position { generation, ms });
                        continue;
                    }
                    let persists = matches!(
                        &event,
                        Event::TrackBoundary { .. }
                            | Event::PlaybackError { .. }
                            | Event::SourceChanged(_)
                            | Event::BluetoothDisconnected(_)
                    );
                    let error = matches!(&event,Event::PlaybackError{generation,..}if *generation==rt.model.generation);
                    if let Event::PlaybackError { message, .. } = &event {
                        if error && rt.listening.playback.output_stopped(rt.model.generation) {
                            // No fault of the song: it waits for Play where it is.
                            let _ = rt.go_on(true);
                            rt.ui.flash(message.clone());
                            rt.dirty.mark_render();
                            continue;
                        }
                    }
                    let ended = matches!(
                        &event,
                        Event::TrackEnded { generation } if *generation == rt.model.generation
                    );
                    let boundary = matches!(
                        &event,
                        Event::TrackBoundary { generation, .. } if *generation == rt.model.generation
                    );
                    if boundary && rt.model.screen == Screen::NowPlaying {
                        rt.model.navigation.modal = None;
                        rt.model.navigation.context_target = None;
                        rt.model.navigation.context_key = None;
                    }
                    if matches!(&event, Event::TrackStarted { generation } if *generation == rt.model.generation)
                    {
                        rt.listening.went_on_to = None;
                    }
                    if ended || boundary {
                        rt.listen_ends(reborn_core::listen::End::Finished);
                    }
                    let paused = rt.model.playback == PlaybackState::Paused;
                    let next = match &event {
                        Event::TrackBoundary { next_entry_id, .. } if boundary => *next_entry_id,
                        _ => None,
                    };
                    let again = next.is_some() && next == rt.model.current_entry_id();
                    if let Some(id) = next {
                        rt.model.bring_next(id, &rt.listening.playback.unopened());
                    }
                    rt.model.apply(event);
                    // Taken out of the queue after the decoder had begun it.
                    let removed = next.is_some_and(|id| rt.model.entry_index(id).is_none());
                    if boundary {
                        // The last song's cover until the new one's comes.
                        rt.hold_art();
                        // The decoder knows `UPCOMING` songs ahead: top it up.
                        rt.upcoming_changed();
                    }
                    rt.dirty.mark_render();
                    if persists {
                        rt.dirty.mark_persistence();
                    }
                    if error {
                        // The output stays open for the song after one passed over.
                        if !rt.passes_over() {
                            rt.listening.went_on_to = None;
                            rt.model.invalidate();
                            rt.listening.playback.stop(rt.model.generation);
                        }
                        let _ =
                            self.log
                                .diagnostic(&rt.root.join("diagnostics"), rt.snapshot(), true);
                    }
                    if again && rt.sleep_at_repeat() {
                        rt.model.position_ms = 0;
                        let _ = rt.go_on(true);
                    }
                    if ended || removed {
                        if let Err(e) = rt.finish_track(paused) {
                            rt.fail("playback", e);
                        }
                        if removed && rt.model.playback == PlaybackState::Stopped {
                            rt.model.invalidate();
                            rt.listening.playback.stop(rt.model.generation);
                        }
                    }
                }
            }
        }
        if let Err(e) = rt.pass_over_unopened() {
            rt.fail("playback", e);
        }
    }

    /// The library scanner's results.
    fn scan_results(&mut self, rt: &mut Runtime) {
        let idle = rt.scanner.idle();
        if let Ok(result) = rt.scanner.results.try_recv() {
            // Whichever way this scan ends, the next one starts unasked; one
            // that still waits for internal storage gives the answer.
            let asked = !rt.scanner.owes() && std::mem::take(&mut rt.scan_asked);
            // A no-op scan must not rematerialize the resident catalog or
            // invalidate its cached navigation rows. Deletions alone count.
            // One that could not be read at the start is read now.
            let unread = !self.initial_library_ready && rt.query.is_none();
            let refresh_catalog = match &result {
                Ok(stats) => unread || stats.rescanned != 0 || stats.removed != 0,
                Err(_) => true,
            };
            // The playlist files the scan met: Playlists need not walk the
            // storages again.
            if let (Ok(stats), Some(worker)) = (&result, &rt.playlist_worker) {
                if !stats.playlists.is_empty() {
                    worker.send(playlists::Job::Known(stats.playlists.clone()));
                }
            }
            match result {
                Ok(stats) if stats.complete => {
                    rt.model
                        .apply(Event::LibraryScanFinished(reborn_core::ScanSummary {
                            discovered: stats.discovered,
                            reused: stats.reused,
                            elapsed_ms: stats.elapsed_ms,
                            unreadable: stats.unreadable,
                            unplayable: stats.unplayable.clone(),
                        }));
                    rt.settle_unread(Some(&stats.unread_files));
                    // Files that could not be read are counted on Settings →
                    // Library, not announced after every start.
                    let songs = stats.discovered.saturating_sub(stats.unreadable);
                    if let Some(text) = scan_toast(songs, stats.rescanned, asked) {
                        rt.ui.flash(text);
                    }
                }
                Ok(stats) => {
                    let error = format!(
                        "scan incomplete; retained existing entries ({} traversal failures)",
                        stats.failures
                    );
                    rt.model.apply(Event::LibraryScanFailed(error.clone()));
                    self.log
                        .health_set("scanner", HealthState::Degraded, true, &error);
                    rt.fail("scanner", error);
                }
                Err(e) => {
                    rt.model.apply(Event::LibraryScanFailed(e.clone()));
                    self.log
                        .health_set("scanner", HealthState::Failed, true, &e);
                    rt.fail("scanner", e);
                }
            }
            // An incomplete scan still publishes validated rows to SQLite,
            // while intentionally refusing pruning. Show those usable rows;
            // keep the failed/incomplete scan state visible and truthful.
            if refresh_catalog {
                rt.query = rt.db.catalog().ok();
            } else {
                rt.look_for_covers_again();
            }
            rt.dirty.mark_render();
        } else if idle && rt.model.library.scanning && rt.scanner.owes() {
            // Nothing runs: all of it waits.
            rt.model.library.scanning = false;
            rt.dirty.mark_render();
        }
        self.follow_owner(rt);
    }

    /// Internal storage is scanned when its songs are the player's.
    fn follow_owner(&mut self, rt: &mut Runtime) {
        let now = uptime();
        self.owner.begun(rt.scanner.internal_scans(), now);
        if self.live.take_owner() {
            self.owner.read();
        }
        let holds = self.owner.holds(now);
        rt.scanner.hold(holds);
        let internal = |s: &Source| s.kind == reborn_core::MediaSource::Internal;
        if self.owner.asks(now) && rt.model.sources.iter().any(internal) {
            rt.scanner.owe();
        }
        let free = rt.scanner.idle() && !rt.sleep_prepared;
        if !holds && free && rt.scanner.owes() && rt.scanner.scan(rt.model.sources.clone()).is_ok()
        {
            rt.model.apply(Event::LibraryScanStarted);
            rt.dirty.mark_render();
        }
    }

    /// Library query results.
    fn query_results(&mut self, rt: &mut Runtime) {
        if let Some(rx) = &rt.query {
            if let Some(value) = catalog_answer(rx) {
                match value {
                    Ok(t) => {
                        if matches!(
                            rt.model.screen,
                            Screen::Tracks
                                | Screen::Album
                                | Screen::Artist
                                | Screen::Folders
                                | Screen::TrackInfo
                        ) {
                            rt.model.navigation.modal = None;
                            rt.model.navigation.context_target = None;
                            rt.model.navigation.context_key = None;
                            if rt.model.screen == Screen::TrackInfo {
                                rt.model.screen = Screen::Tracks;
                                rt.model.navigation.filter.clear();
                            }
                        }
                        rt.follow_moved_songs(&t);
                        rt.ui.library_changes(&mut rt.model, &t);
                        reborn_ui::replace_library(&mut rt.model.library.tracks, t);
                        if rt.listener.library == 0 {
                            rt.listening_seed();
                        }
                        rt.listener.library += 1;
                        rt.settle_unread(None);
                        // A restored queue names its songs: their details now.
                        rt.model.rehydrate_queue();
                        // Playlists are read again with the library (files
                        // copied over USB, the heart's Favorites), but not
                        // while a scan walks the same storage: its own
                        // publish when it ends comes next.
                        if !rt.model.library.scanning {
                            if let Err(e) = rt.playlist(reborn_core::PlaylistRequest::Refresh) {
                                rt.fail("playlists", e);
                            }
                        }
                        if !self.initial_library_ready {
                            self.initial_library_ready = true;
                            self.log.emit(Level::Info, "startup", "library_ready", "Initial library published", None, json!({"elapsed_ms":self.process_started.elapsed().as_millis(),"tracks":rt.model.library.tracks.len()}));
                        }
                        rt.ui.invalidate_catalog();
                        // A cover copied beside the playing song shows now, not at the next song.
                        rt.asked_art = None;
                        rt.look_for_covers_again();
                    }
                    Err(e) => rt.fail("database", e),
                }
                rt.query = None;
                rt.dirty.mark_render();
            }
        }
    }

    /// Wi-Fi events, playlist and radio replies, the radio, scrobbling and history ticks.
    fn wifi_and_replies(&mut self, rt: &mut Runtime) {
        let mut told = Vec::new();
        if let Some(service) = &rt.wifi {
            while let Ok(s) = service.events.try_recv() {
                told.push(s);
            }
        }
        for s in told {
            rt.wifi_told(s);
        }
        // From the current Wi-Fi view every pass, not only when an event arrives
        // (Beta 4 refused a station right after start while Wi-Fi was up).
        let online = rt.ui.online();
        if online && !rt.ui.radio.online {
            if let Some(logos) = &mut rt.radio_logos {
                logos.forget_failures();
            }
        }
        rt.ui.radio.online = online;
        let playlist_replies: Vec<playlists::Reply> = rt
            .playlist_worker
            .as_ref()
            .map(|w| w.replies.try_iter().collect())
            .unwrap_or_default();
        for reply in playlist_replies {
            rt.playlist_reply(reply);
        }
        let radio_replies: Vec<RadioReply> = rt.radio_replies.1.try_iter().collect();
        for reply in radio_replies {
            rt.radio_reply(reply);
        }
        rt.radio_tick();
        rt.whats_new_tick();
        rt.lost_peer_tick();
        rt.scrobble_tick();
        rt.note_history();
        rt.lastfm_tick();
        rt.for_you_tick();
    }

    /// Who started and stopped the stream is seen from its state next to ours.
    fn log_stream(&self, rt: &Runtime, now: &reborn_platform::bluetooth::Status) {
        let AudioOutput::Bluetooth(address) = &rt.model.output else {
            return;
        };
        let (was, now) = (
            rt.bt_state.stream_stopped(address),
            now.stream_stopped(address),
        );
        if was != now {
            self.log.emit(
                Level::Info,
                "bluetooth",
                "stream_state",
                "The Bluetooth stream started or stopped",
                None,
                json!({"running":now.map(|stopped| !stopped),"playback":rt.model.playback,
                    "held":rt.listening.playback.is_held()}),
            );
        }
    }

    /// Bluetooth events, a lost peer, the Bluetooth volume and the automatic output.
    fn bluetooth(&mut self, rt: &mut Runtime) {
        let mut bt_lost: Option<String> = None;
        let mut snapshots = 0u32;
        if let Some(service) = &rt.bluetooth {
            while let Ok(mut s) = service.events.try_recv() {
                snapshots += 1;
                hold_wanted(&mut rt.bt_restoring, &mut s, Instant::now());
                // Each snapshot, not only the last of a pass: a drop and the reconnect
                // that follows it must start the peer's connection over.
                self.auto_output.observe(&s);
                self.auto_output.log_peers(&self.log, &s);
                // Several snapshots can arrive in one tick (after a wake, or a
                // burst when a peer drops): a later one must not hide an earlier
                // disconnect (reports 61caa81e/297f1032: output stayed Bluetooth
                // and every Play failed until a restart). A status without the
                // adapter (Bluetooth restarting, the radio daemon away) is not a
                // disconnect: taking it for one emptied the library (Y2Reborn #92).
                if let AudioOutput::Bluetooth(address) = &rt.model.output {
                    if s.available
                        && rt.bt_state.available
                        && rt
                            .bt_state
                            .devices
                            .iter()
                            .any(|d| &d.address == address && d.connected)
                        && !s
                            .devices
                            .iter()
                            .any(|d| &d.address == address && d.connected)
                    {
                        bt_lost = Some(address.clone());
                    }
                }
                let view = bluetooth_view(&s);
                let facts = s.diagnostic_facts();
                if view != rt.ui.bluetooth || facts != rt.model.platform.bluetooth_facts {
                    rt.ui.bluetooth = view;
                    rt.model.platform.bluetooth_facts = facts;
                    rt.dirty.mark_render();
                }
                let pairing = s.pending.as_ref().map(|p| {
                    let name = s
                        .devices
                        .iter()
                        .find(|d| d.path == p.device)
                        .map(|d| d.name.as_str())
                        .unwrap_or("Bluetooth device");
                    p.asks(name)
                });
                let asked = |s: &bluetooth::Status| s.pending.as_ref().and_then(|p| p.question);
                if pairing != rt.ui.pairing || asked(&s) != asked(&rt.bt_state) {
                    rt.ui.pairing_focus = 1;
                    rt.dirty.mark_render();
                }
                rt.ui.pairing = pairing;
                self.log_stream(rt, &s);
                rt.bt_state = s;
            }
        }
        if snapshots > 1 {
            self.log.emit(
                Level::Info,
                "bluetooth",
                "snapshots_coalesced",
                "Several Bluetooth snapshots arrived in one pass",
                None,
                json!({"snapshots":snapshots}),
            );
        }
        if let Some(address) = bt_lost {
            // The peer's next connection is a new one, even when its reconnect is in this same pass.
            self.auto_output.forget(&address);
            rt.bluetooth_peer_lost("paused");
            if rt.listening.headphones != Some(true) {
                self.auto_output.open_to_all();
            }
        }
        rt.pairings_told();
        rt.sync_bt_volume();
        self.auto_output.log_output(&self.log, rt);
        if rt.listening.pending_reconfiguration.is_none() {
            let stays = rt.audible() || rt.listening.output_by_hand;
            let plugged = rt.listening.headphones == Some(true);
            let ready = if crate::memos::moving() {
                self.auto_output.observe(&rt.bt_state); // Decided once the memo is over.
                None
            } else {
                (self.auto_output).decide(&rt.bt_state, &rt.model.output, stays, plugged)
            };
            let (address, offered) = match ready {
                Some(Newcomer::Takes(address)) => (Some(address), None),
                Some(Newcomer::Offered(address)) => (None, Some(address)),
                None => (None, None),
            };
            if let Some(address) = offered {
                rt.offer_sound(&address);
            }
            if let Some(address) = address {
                // Once per connection when it works; a failure is tried again (`AutoOutput::failed`).
                match rt.follow_device(&address) {
                    Ok(()) => {
                        // Routed once the start holds (`AutoOutput::settle`): it can still roll back.
                        self.auto_output.started(address);
                        self.log.emit(
                            Level::Info,
                            "audio",
                            "output_automatic",
                            "Bluetooth audio peer ready; output follows it",
                            None,
                            json!({"reason":"bluetooth_connected"}),
                        );
                    }
                    Err(error) => {
                        self.auto_output.failed(address);
                        self.log.emit(
                            Level::Warn,
                            "audio",
                            "output_automatic_failed",
                            "Automatic switch to Bluetooth failed",
                            None,
                            json!({"error":error}),
                        );
                    }
                }
                rt.dirty.mark_render();
            }
        }
    }

    /// The audio transport's epoch (a sink that changed underneath).
    fn transport_epoch(&mut self, rt: &mut Runtime) {
        if matches!(rt.model.output, AudioOutput::Bluetooth(_)) && !rt.bt_state.available {
            // Nothing is known while Bluetooth restarts: the stream's own errors tell.
            return;
        }
        match transport_epoch_state(
            &rt.model.output,
            rt.model.playback,
            rt.listening.active_transport_generation,
            &rt.bt_state,
        ) {
            TransportEpochState::Current => {}
            TransportEpochState::Changed => {
                if rt.listening.pending_reconfiguration.is_some() {
                    rt.fail_active_transport(
                        "Bluetooth transport changed while a new sink was opening",
                    );
                    rt.ui
                        .flash("Bluetooth audio transport changed; playback stopped");
                    rt.dirty.mark_render();
                } else if let Err(error) = rt.with_model_action(|runtime| runtime.load()) {
                    rt.ui
                        .flash(format!("Bluetooth audio transport changed: {error}"));
                    rt.dirty.mark_render();
                }
            }
            TransportEpochState::Unavailable => {
                rt.fail_active_transport(
                    "Bluetooth playback PCM disappeared or lost its negotiated identity",
                );
                rt.ui
                    .flash("Bluetooth audio transport changed; playback stopped");
                rt.dirty.mark_render();
            }
        }
    }

    /// Requests on the control socket.
    fn control_requests(&mut self, rt: &mut Runtime) {
        while let Ok(env) = self.server.requests.try_recv() {
            let req = env.request;
            let id = req.id;
            let reply = env.reply;
            if rt.sleep_prepared && !sleep_control_allowed(&req.command) {
                let _ = reply.try_send(Response::error(id, "sleep_operation_in_progress"));
                continue;
            }
            let result: Result<Value, String> = match req.command.clone() {
                Command::Status => Ok(rt.status()),
                Command::SleepPrepare => {
                    let prepared = rt.prepare_sleep();
                    if prepared.is_ok() {
                        self.action_router.fall_asleep();
                    }
                    prepared
                }
                Command::SleepRestore { dark } => rt.restore_sleep(dark),
                Command::Audio => Ok(json!({"audio":rt.listening.playback.audio_state(),
                        "ffmpeg":reborn_media::runtime_components_if_loaded()})),
                Command::Health => Ok(self.log.health()),
                Command::Metrics => Ok(self.log.metrics()),
                Command::Snapshot => Ok(rt.snapshot()),
                Command::Events { last } => Ok(json!(self.log.events(last, None, None, None))),
                Command::Logs {
                    last,
                    subsystem,
                    level,
                    since_ms,
                } => Ok(json!(self.log.events(
                    last,
                    subsystem.as_deref(),
                    level,
                    since_ms
                ))),
                Command::LogLevel { subsystem, level } => {
                    self.log.level(subsystem.as_deref(), level)
                }
                Command::Tests => Ok(
                    json!({"tests":reborn_control::TESTS.iter().map(|(n,a)|json!({"name":n,"audible":a,"bounded":true})).collect::<Vec<_>>()}),
                ),
                Command::Scan => rt
                    .effect(Effect::ScanLibrary)
                    .map(|_| json!({"accepted":true})),
                Command::BluetoothCodec { preference, .. } => rt
                    .on_set_codec_preference(preference)
                    .map(|()| json!({"accepted":true,"negotiated":false})),
                Command::Radio { radio, action } => {
                    use reborn_control::{Radio, RadioAction};
                    // Scan uses exactly the button/UI path, not an independent
                    // diagnostic implementation which could hide UI-worker bugs.
                    let r = match (radio, action) {
                        (Radio::Wifi, RadioAction::Scan) => rt.effect(Effect::WifiScan),
                        (Radio::Bluetooth, RadioAction::Scan) => rt.effect(Effect::BluetoothScan),
                        (Radio::Wifi, RadioAction::On | RadioAction::Off) => {
                            rt.wifi_by_hand();
                            let on = matches!(action, RadioAction::On);
                            rt.send_wifi(wifi::Command::Power(on))
                        }
                        (Radio::Bluetooth, RadioAction::On | RadioAction::Off) => {
                            rt.bluetooth_owner_switch(matches!(action, RadioAction::On));
                            if rt.bluetooth_off_by_user {
                                rt.end_lost_wait();
                            }
                            rt.bluetooth
                                .as_ref()
                                .ok_or("Bluetooth service unavailable".to_string())
                                .and_then(|w| {
                                    w.commands
                                        .try_send(bluetooth::Command::Power(matches!(
                                            action,
                                            RadioAction::On
                                        )))
                                        .map_err(|_| "Bluetooth busy".into())
                                })
                        }
                    };
                    r.map(|_| json!({"accepted":true,"radio":radio,"action":action}))
                }
                Command::Playback { action } => rt.play_control(action).map(|_| rt.status()),
                Command::Jack { plugged } => {
                    // Taken where a kernel report is: the next loop acts on it.
                    if plugged.is_some() {
                        rt.listening.jack_pending = plugged;
                    }
                    Ok(json!({"headphones":rt.listening.headphones,
                            "pending":rt.listening.jack_pending,
                            "speaker_active":rt.model.speaker_active,"speaker":rt.model.settings.speaker,
                            "playback":rt.model.playback,"output":rt.model.output}))
                }
                Command::Action { action } => {
                    // As the router would hand it over (device tests).
                    rt.last_activity = Instant::now();
                    let effect = rt.ui.model_action(&mut rt.model, action);
                    rt.dirty.mark_render();
                    rt.effect(effect).map(|_| {
                            json!({"screen":rt.model.screen,"focus":rt.model.navigation.focus,
                                "modal":rt.model.navigation.modal.is_some(),
                                "modal_focus":rt.model.navigation.modal_focus,
                                "queue_position":rt.model.queue_position,"queue":rt.model.queue.len(),
                                "queued":rt.model.queued_count(),"notice":rt.ui.notice})
                        })
                }
                Command::FastScroll {
                    level,
                    stay_ms,
                    focus,
                } => {
                    if let Some(row) = focus {
                        let row = row.min(rt.model.library.tracks.len());
                        rt.model.navigation.focus = row;
                        rt.model.navigation.scroll = row;
                        rt.dirty.mark_render();
                    }
                    let mut fast = rt.model.settings.fast_scroll;
                    if let Some(level) = level {
                        fast = fast.with_level(level);
                    }
                    if let Some(ms) = stay_ms {
                        fast.letters_stay_ms = ms;
                    }
                    let applied = if fast == rt.model.settings.fast_scroll {
                        Ok(())
                    } else {
                        rt.effect(Effect::SetFastScroll(fast)).map(|_| ())
                    };
                    applied.map(|_| {
                        let f = rt.model.settings.fast_scroll;
                        json!({"level":f.level(),"label":f.start_label(),"gate":f.gate(),
                            "stay_ms":f.stay().as_millis() as u64,"album_views":f.album_views,
                            "screen":rt.model.screen,"focus":rt.model.navigation.focus})
                    })
                }
                Command::Theme { id } => {
                    let applied = match id {
                        Some(id) => rt.effect(Effect::SetTheme(id)),
                        None => rt.effect(Effect::ScanThemes),
                    };
                    applied.map(|_| {
                            json!({"theme":rt.model.settings.theme,
                                "active":rt.ui.skin.as_ref().map(|s| json!({"id":s.id,"name":s.name,"layouts":s.layout_names(),"warnings":s.warnings,"atlas":[s.atlas_width,s.atlas_height]})),
                                "notice":rt.ui.notice,
                                "installed":rt.ui.themes.iter().map(diagnostics::theme).collect::<Vec<_>>()})
                        })
                }
                Command::Store { request } => {
                    let done = request.map_or(Ok(()), |request| rt.store_request(request));
                    done.map(|()| rt.store_state())
                }
                Command::InputMonitor { seconds } => {
                    if self.monitor.is_some() {
                        Err("input monitor busy".into())
                    } else {
                        if let Some(input) = &mut self.inputs {
                            input.begin_capture();
                        }
                        self.monitor = Some((
                            Instant::now() + Duration::from_secs(seconds),
                            reply,
                            id,
                            vec![],
                        ));
                        continue;
                    }
                }
                Command::Diagnose | Command::Test { .. } => {
                    let graphics = if matches!(
                        req.command,
                        Command::Test {
                            name: reborn_control::Test::Baseline | reborn_control::Test::Graphics,
                            ..
                        }
                    ) {
                        match &mut rt.graphics {
                            Some(g) => match g.test() {
                                Ok(()) => {
                                    json!({"passed":true,"renderer":g.info,"offscreen_readback":true})
                                }
                                Err(e) => json!({"passed":false,"error":e}),
                            },
                            None => json!({"passed":false,"error":"graphics unavailable"}),
                        }
                    } else {
                        json!({})
                    };
                    let job = diagnostics::Job {
                        request: req,
                        reply: reply.clone(),
                        snapshot: rt.snapshot(),
                        sources: rt.model.sources.clone(),
                        graphics,
                        output: rt.model.output.clone(),
                        audio_busy: rt.audible(),
                    };
                    if self.diagnostics.sender.try_send(job).is_err() {
                        Err("diagnostic worker busy".into())
                    } else {
                        continue;
                    }
                }
            };
            let response = match result {
                Ok(v) => Response::ok(id, v),
                Err(e) => Response::error(id, e),
            };
            let _ = reply.try_send(response);
        }
    }

    /// The workload meter and the watchdog's battery and media observations.
    fn observations(&mut self, rt: &mut Runtime) {
        if self.workload_tick.elapsed() >= Duration::from_secs(1) {
            self.workload_tick = Instant::now();
            // Not inside the `||`: the guard has to see every count.
            let xrun_heavy = self.xrun_guard.heavy(
                self.log.metric("audio_xruns"),
                self.log.metric("playback_tracks_started"),
                Instant::now(),
            );
            rt.listening
                .playback_hints
                .publish(reborn_platform::workload::playback_class(
                    rt.audible(),
                    rt.crossfade_heavy() || xrun_heavy,
                    false, // The scanner owns its independent scoped lease.
                ));
        }
        if rt.background.update(
            &rt.model.settings.music_directory,
            &rt.model.sources,
            rt.sleep_prepared,
        ) {
            self.observation_pending = None;
        }
        if let Ok(observation) = self.observations.try_recv().and_then(|o| {
            if rt.background.accepts(&o.request) {
                Ok(o)
            } else {
                Err(std::sync::mpsc::TryRecvError::Empty)
            }
        }) {
            self.observation_pending = None;
            if self.performance.enabled() {
                self.performance.record(
                    "background_observation",
                    json!({"elapsed_ms":observation.elapsed_ms}),
                );
            }
            let next_power = observation.power;
            if next_power["supplies"] != rt.power["supplies"] {
                self.log.emit(
                    Level::Debug,
                    "power",
                    "supply_changed",
                    "Power supply state changed",
                    None,
                    next_power.clone(),
                );
            }
            rt.present_battery(power::battery(&next_power));
            rt.power = next_power;
            if let Some((sd, sources)) = observation
                .media
                .filter(|_| observation.request.music == rt.model.settings.music_directory)
            {
                if sd && !self.last_sd && !storage::platform_manages_media() {
                    let _ = storage::mount_sd();
                }
                if !sd && self.last_sd {
                    // Only a song on the card goes with it; internal storage
                    // and stations play on.
                    if rt.model.current_on_sd_card() {
                        rt.pause();
                    }
                    if !storage::platform_manages_media() {
                        let _ = storage::unmount_sd();
                    }
                }
                self.last_sd = sd;
                if sources != rt.model.sources {
                    // A song still starting would finish into the model the
                    // source change rewrites: stop it too, not just roll back.
                    rt.cancel_pending_start();
                    let old = rt.model.sources.clone();
                    for s in &sources {
                        if !old.iter().any(|v| v.id == s.id) {
                            self.log.add("sd_insertions", 1.);
                            self.log.emit(
                                Level::Info,
                                "storage",
                                "source_inserted",
                                "Media source mounted",
                                None,
                                json!({"source":s}),
                            );
                        }
                    }
                    for s in &old {
                        if !sources.iter().any(|v| v.id == s.id) {
                            if matches!(s.kind, reborn_core::MediaSource::SdCard(_)) {
                                rt.ui.flash(if storage::sd_lent() {
                                    "SD card opened on the computer"
                                } else {
                                    "SD card removed"
                                });
                            }
                            self.log.add("sd_removals", 1.);
                            self.log.emit(
                                Level::Info,
                                "storage",
                                "source_removed",
                                "Media source offline",
                                None,
                                json!({"source_id":s.id}),
                            );
                        }
                    }
                    let g = rt.model.generation;
                    rt.model.apply(Event::SourceChanged(sources.clone()));
                    rt.retry_saved_skin();
                    rt.ui.invalidate_catalog();
                    rt.ui.forget_missing_covers();
                    if let Some(worker) = &mut rt.thumbs {
                        worker.forget_failures();
                    }
                    // On a cold start the first request runs before the SD card is mounted,
                    // when its song cannot be read: the cover stayed away until Play.
                    rt.asked_art = None;
                    if g != rt.model.generation {
                        rt.listening.playback.stop(rt.model.generation)
                    }
                    let _ = rt.db.sources(sources);
                    // Publish cached metadata with the new online flags now;
                    // scanner completion reloads only actual row changes.
                    rt.query = rt.db.catalog().ok();
                    rt.model.apply(Event::LibraryScanStarted);
                    if let Err(error) = rt.scanner.scan(rt.model.sources.clone()) {
                        rt.model.apply(Event::LibraryScanFailed(error.clone()));
                        rt.fail("scanner", error);
                    }
                    rt.dirty.mark_render();
                    rt.dirty.mark_persistence();
                }
                let (generation, copying) = storage::usb_changes();
                let now = Instant::now();
                self.usb_refresh.observe(generation, copying, now);
                if self.usb_refresh.ready(
                    rt.model.library.scanning,
                    !rt.model.sources.is_empty(),
                    rt.sleep_prepared,
                    now,
                ) && rt.scanner.scan(rt.model.sources.clone()).is_ok()
                {
                    self.usb_refresh.requested();
                    rt.model.apply(Event::LibraryScanStarted);
                    rt.dirty.mark_render();
                }
            }
        }
        // The screen just lit: battery and media are observed now, not
        // with the next periodic block (they were read seldom in the dark).
        let woke = self.was_dark && !rt.model.screen_off;
        self.was_dark = rt.model.screen_off;
        if self.was_dark {
            rt.ui.power_history = None;
        }
        if woke && self.observation_pending.is_none() {
            rt.background.refresh_pending(&mut self.observation_pending);
            if request_observation(
                &rt.background,
                &self.observation_requests,
                &mut self.observation_pending,
            ) {
                self.observed = Instant::now();
            }
        }
    }

    /// Battery and media, seldom in the dark; a card that went is still seen at the next look, for
    /// the song on it.
    fn observation_due(&self, rests: bool) -> bool {
        !rests
            || self.observed.elapsed() >= dark::OBSERVATION
            || (self.last_sd && !(self.card_here)())
    }

    /// The periodic block and the session checkpoint.
    fn periodic(&mut self, rt: &mut Runtime) {
        if self.periodic.elapsed() > PERIODIC_EVERY {
            rt.loud_listening_tick(self.periodic.elapsed());
            self.periodic = Instant::now();
            rt.automatic_sleep_tick();
            rt.screen_timeout_tick();
            let rests = rt.dark_at_rest();
            if rt.background.update(
                &rt.model.settings.music_directory,
                &rt.model.sources,
                rt.sleep_prepared,
            ) {
                self.observation_pending = None;
            }
            rt.background.refresh_pending(&mut self.observation_pending);
            if self.observation_pending.is_none()
                && self.observation_due(rests)
                && request_observation(
                    &rt.background,
                    &self.observation_requests,
                    &mut self.observation_pending,
                )
            {
                self.observed = Instant::now();
            }
            // Before the screen goes off, so that it wakes on Now Playing.
            let idle = rt.last_activity.elapsed();
            // Somebody follows the search on the lit screen and presses nothing.
            let idle = if rt.near_holds_light() {
                Duration::ZERO
            } else {
                idle
            };
            if rt.ui.return_to_playing(&mut rt.model, idle) {
                rt.dirty.mark_render();
            }
            if !rt.headless && rt.screen_time_is_over() {
                let _ = rt.effect(Effect::ScreenSleep);
            }
            // For the watchdog's bundle and the panic record: little changes in the
            // dark, so once as it begins to rest, then seldom.
            if !rests || !self.snapshot_quiet || self.snapshot_taken.elapsed() >= dark::SNAPSHOT {
                if let Ok(mut s) = self.last_snapshot.lock() {
                    let status = rt.routine_status();
                    *s = rt.snapshot_with(status.clone());
                    self.log.context(status);
                }
                (self.snapshot_taken, self.snapshot_quiet) = (Instant::now(), rests);
            }
            let xruns = self.log.metric("audio_xruns");
            self.dropouts.look(rt, &self.log, xruns);
            if xruns - self.xrun_bundle >= 3. {
                self.xrun_bundle = xruns;
                let _ = self
                    .log
                    .diagnostic(&rt.root.join("diagnostics"), rt.snapshot(), true);
            }
        }
        if self.checkpoint.elapsed() > CHECKPOINT_EVERY && rt.checkpoint_due() {
            rt.checkpoint();
            self.checkpoint = Instant::now();
        } else if self.checkpoint.elapsed() > CHECKPOINT_EVERY {
            if rt.dirty.position_due() {
                rt.checkpoint_position();
            }
            rt.write_marks();
            self.checkpoint = Instant::now();
        }
    }

    /// Idle work in the dark, then the wait for the next pass.
    fn wait(&mut self, rt: &mut Runtime) {
        // Screen off and no scan running: a long library's lists are made
        // now, one a pass, not when the screen is woken (Beta 8.39). Input
        // still comes between the pieces.
        let idle = rt.model.screen_off && !rt.model.library.scanning && !rt.sleep_prepared;
        // The playlists are read then too, if nothing read them yet: the
        // prewarm's last piece matches them to the library.
        if idle
            && rt.playlist_worker.is_some()
            && !rt.ui.playlists.loaded
            && !rt.ui.playlists.loading
        {
            if let Err(e) = rt.playlist(reborn_core::PlaylistRequest::Refresh) {
                rt.fail("playlists", e);
            }
        }
        let prewarming = idle && rt.ui.prewarm(&rt.model, &rt.model.library.tracks);
        let interval = if prewarming {
            Duration::from_millis(20)
        } else {
            main_loop_interval(
                rt.model.screen_off,
                rt.dirty.render,
                rt.ui.gliding(),
                rt.ui.animating(),
                rt.audible(),
                self.render_time.elapsed(),
            )
        };
        let interval = title_interval(interval, rt.ui.titles_sliding(), self.render_time.elapsed());
        let interval = if rt.sound_due() {
            Duration::ZERO
        } else if crate::photos::coming() {
            interval.min(Duration::from_millis(30))
        } else if rt.sleep_fade_near() || !rt.model.screen_off && crate::memos::moving() {
            interval.min(Duration::from_millis(50))
        } else {
            interval.min(rt.power_sleep_wait())
        };
        let quiet = !prewarming
            && self.monitor.is_none()
            && self.inputs.as_ref().is_some_and(|input| !input.held())
            && rt.dark_at_rest();
        self.dark_quiet
            .store(quiet, std::sync::atomic::Ordering::Relaxed);
        let quiet = quiet && rt.dark_and_quiet();
        if let (true, Some(input)) = (quiet, &self.inputs) {
            // Dark and quiet: the next full pass comes with an event or the
            // first timer the loop owes (at most `dark::PASS`); in between, not
            // watched, once a second only what lights the screen or shuts down.
            let now = Instant::now();
            let due = rt
                .checkpoint_due()
                .then(|| self.checkpoint + CHECKPOINT_EVERY);
            let pass = dark::pass_wait(
                now,
                rt.dark_timers().chain(due),
                self.periodic + PERIODIC_EVERY + Duration::from_millis(1),
            );
            // Watched, a missed notice is still seen five seconds after the last look.
            let until = now + self.live.next_look(now).map_or(pass, |look| pass.min(look));
            let shown = rt.model.platform.snapshot.usb;
            // Watched, a state's notice ends the wait.
            let watched = self.live.watched();
            while !reborn_platform::stop_requested() {
                let left = until.saturating_duration_since(Instant::now());
                let slice = dark::slice(watched, left);
                // Not the jack: the kernel reads its detector only while the
                // DAC is powered (screen on or playing), never dark and quiet.
                let others = std::iter::once(self.server.wake_fd()).chain(self.live.fd());
                let ready = input.wait_with(slice, others).unwrap_or_else(|_| {
                    // Not the whole watched wait: input and a stop stay a second away.
                    thread::sleep(slice.min(dark::TICK));
                    false
                });
                if ready || Instant::now() >= until {
                    break;
                }
                if !watched
                    && (power::shutdown_intent().is_some() || {
                        let usb = client::usb_now();
                        usb != shown && usb != reborn_core::platform::UsbTransfer::Unknown
                    })
                {
                    break;
                }
            }
        } else if input::wait_any(
            self.inputs.as_ref(),
            interval,
            std::iter::once(self.server.wake_fd()).chain(self.live.fd()),
        )
        .is_err()
        {
            thread::sleep(interval);
        }
    }
}

/// The Bluetooth client, told the codec choice this player saved: the radio daemon keeps it too, and
/// a choice made before the daemon existed lives only here.
fn bluetooth_service(
    log: &Observer,
    wake: std::os::unix::net::UnixStream,
    model: &AppModel,
) -> Result<bluetooth::Bluetooth, String> {
    let bt = bluetooth::Bluetooth::spawn_notified(log.clone(), wake).map_err(|e| e.to_string())?;
    let _ = bt.commands.try_send(bluetooth::Command::Codec {
        address: String::new(),
        preference: model.settings.codec_preference,
    });
    Ok(bt)
}

impl MainLoop {
    fn captured_frame(&mut self) {
        if let Some((_, _, _, events)) = &mut self.monitor {
            let presented = input::monotonic_us();
            for event in events
                .iter_mut()
                .filter(|event| event["pending_frame"] == true)
            {
                event["present_return_mono_us"] = json!(presented);
                event["pending_frame"] = json!(false);
            }
        }
    }
}

// The guards read this file up to here, so what is only for tests stands below.
#[allow(clippy::items_after_test_module)]
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    mod alarms_tests;
    mod battery_tests;
    mod book_places_tests;
    mod car_tests;
    mod clocks_tests;
    mod cover_tests;
    mod delete_tests;
    mod fm_search_tests;
    mod guest_tests;
    mod heard_tests;
    mod live_late_tests;
    mod live_tests;
    mod lock_tests;
    mod marks_tests;
    mod memos_tests;
    mod menus_tests;
    mod music_owner_tests;
    mod near_tests;
    mod notices_tests;
    mod pairing_tests;
    mod party_tests;
    mod playing_return_tests;
    mod podcasts_tests;
    mod remote_tests;
    mod retry_tests;
    mod rollback_tests;
    mod same_card_tests;
    mod sharing_tests;
    mod shutdown_request_tests;
    mod sleep_page_tests;
    mod station_tests;
    mod sync_tests;
    mod tailnet_tests;
    mod two_devices_tests;
    mod undated_plays_tests;
    mod wifi_alone_tests;
    mod wifi_switch_tests;
    mod zone_tests;

    #[test]
    fn a_library_reader_that_ended_without_answering_is_not_waited_for() {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<u8, String>>(1);
        assert_eq!(catalog_answer(&rx), None, "still reading");
        tx.send(Ok(7)).unwrap();
        assert_eq!(catalog_answer(&rx), Some(Ok(7)));
        drop(tx);
        assert!(matches!(catalog_answer(&rx), Some(Err(_))));
    }

    /// A wired output that plays at real time, in S16LE stereo.
    #[derive(Default)]
    struct Heard {
        queued: f64,
        since: Option<Instant>,
        written: u64,
    }
    impl Heard {
        fn advance(&mut self) {
            let now = Instant::now();
            if let Some(since) = self.since.replace(now) {
                let played = now.duration_since(since).as_secs_f64() * 44_100.;
                self.queued = (self.queued - played).max(0.);
            }
        }
    }
    struct RealTime(Arc<Mutex<Heard>>);
    impl reborn_audio::AudioSink for RealTime {
        fn parameters(&self) -> reborn_audio::Parameters {
            reborn_audio::Parameters {
                rate: 44_100,
                format: reborn_core::PcmFormat::S16LE,
                channels: 2,
                ..Default::default()
            }
        }
        fn write(&mut self, pcm: &[u8]) -> Result<usize, String> {
            loop {
                let mut heard = self.0.lock().unwrap();
                heard.advance();
                let n = (pcm.len() / 4).min((4096. - heard.queued) as usize);
                if n > 0 {
                    heard.queued += n as f64;
                    heard.written += n as u64;
                    return Ok(n);
                }
                drop(heard);
                thread::sleep(Duration::from_millis(5));
            }
        }
        fn discard(&mut self) -> Result<(), String> {
            self.0.lock().unwrap().queued = 0.;
            Ok(())
        }
        fn delay(&self) -> u64 {
            let mut heard = self.0.lock().unwrap();
            heard.advance();
            heard.queued as u64
        }
        fn pause(&mut self, on: bool) -> Result<(), String> {
            if on {
                self.discard()?;
            }
            Ok(())
        }
    }

    fn real_time_spec(speaker: bool) -> reborn_audio::SinkSpec {
        reborn_audio::SinkSpec {
            output: AudioOutput::Wired,
            rate: reborn_audio::WIRED_RATE,
            format: reborn_core::PcmFormat::S16LE,
            physical_bits: 16,
            valid_bits: 16,
            channels: 2,
            layout: "stereo".into(),
            device: "test".into(),
            codec: None,
            transport_object: None,
            transport_device: None,
            transport: None,
            mode: None,
            transport_generation: 0,
            fallback: false,
            fallback_reason: String::new(),
            speaker,
        }
    }

    /// The whole player without a screen, its first song playing.
    pub(crate) struct Player {
        pub(crate) rt: Runtime,
        main: MainLoop,
        heard: Arc<Mutex<Heard>>,
        /// What the watchdog tells the main loop.
        observer: SyncSender<Observation>,
        pub(crate) root: PathBuf,
    }
    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.rt.listening.playback.shutdown(u64::MAX);
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    impl Player {
        /// Songs named by id from 1, of `seconds` each, on headphones; `speaker`: it plays without them.
        pub(crate) fn new(
            name: &str,
            seconds: &[u32],
            crossfade_ms: u32,
            repeat: RepeatMode,
            speaker: bool,
        ) -> Self {
            let root =
                std::env::temp_dir().join(format!("reborn-main-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            Self::start(root, seconds, crossfade_ms, repeat, speaker)
        }
        /// A start of the player with what `root` holds.
        pub(crate) fn start(
            root: PathBuf,
            seconds: &[u32],
            crossfade_ms: u32,
            repeat: RepeatMode,
            speaker: bool,
        ) -> Self {
            for dir in ["state", "cache", "logs", "diagnostics", "music"] {
                fs::create_dir_all(root.join(dir)).unwrap();
            }
            let log = Observer::new(&root.join("logs")).unwrap();
            let db = Database::spawn(root.join("library.db"), log.clone()).unwrap();
            let scanner = Scanner::spawn(db.clone(), log.clone()).unwrap();
            let heard = Arc::new(Mutex::new(Heard::default()));
            let sink = heard.clone();
            let playback = playback::Playback::with_sink(
                log.clone(),
                Box::new(move |_, _, _| Ok(Box::new(RealTime(sink.clone())))),
            )
            .unwrap();
            let mut model = AppModel::default();
            model.settings.music_directory = root.join("music");
            model.settings.crossfade_ms = crossfade_ms;
            model.settings.repeat = repeat;
            model.settings.speaker = speaker;
            let songs: Vec<Track> = (1..)
                .zip(seconds)
                .map(|(id, s)| song(&root.join("music"), id, *s))
                .collect();
            model.library.tracks = songs.clone();
            let background = background::Gate::new(&model.settings.music_directory, &model.sources);
            let server =
                reborn_control::Server::spawn(&root.join("run/s.sock"), log.clone()).unwrap();
            let diagnostics = diagnostics::Diagnostics::spawn(
                log.clone(),
                db.clone(),
                root.clone(),
                root.join("diagnostics"),
            )
            .unwrap();
            let (observation_requests, _) = std::sync::mpsc::sync_channel(1);
            let (observer, observations) = std::sync::mpsc::sync_channel(1);
            let (zone_tx, zone_rx) = std::sync::mpsc::channel();
            let now = Instant::now();
            let mut rt = Runtime::for_tests(
                model,
                playback,
                log.clone(),
                db,
                scanner,
                root.clone(),
                background,
            );
            let main = MainLoop {
                log,
                process_started: now,
                performance: performance::Trace::new(None),
                server,
                diagnostics,
                inputs: None,
                jack: None,
                motor: None,
                player: None,
                observation_requests,
                observations,
                last_snapshot: Arc::new(Mutex::new(json!({}))),
                dark_quiet: Default::default(),
                zone_tx,
                zone_rx,
                first_frame_presented: true,
                first_interactive_presented: true,
                initial_library_ready: true,
                initial_platform_ready: true,
                seek_ticked: None,
                workload_tick: now,
                xrun_guard: reborn_platform::workload::XrunGuard::default(),
                observed: now,
                snapshot_taken: now,
                snapshot_quiet: false,
                was_dark: false,
                periodic: now,
                checkpoint: now,
                render_time: now,
                monitor: None,
                action_router: input::ActionRouter::new(),
                input_screen_off: false,
                last_sd: false,
                card_here: || false,
                usb_refresh: storage::TransferRefresh::since(0),
                observation_pending: None,
                xrun_bundle: 0.,
                dropouts: Default::default(),
                frames: Default::default(),
                shutdown_intent: None,
                player_publish: now,
                player_state: Default::default(),
                platform_refresh: now,
                zone_lookup: || Err("no network in a test".into()),
                zone_found_on: None,
                zone_tried: None,
                zone_in_flight: false,
                download_poll: now,
                last_platform_screen: Screen::Home,
                auto_output: AutoOutput::default(),
                live: live::Live::new(root.join("no-live"), root.join("no-udc"), now),
                owner: live::Owner::new(root.join("no-live")),
                due: Default::default(),
            };
            rt.listening.headphones = Some(true);
            rt.model.replace_queue(songs.clone(), 0).unwrap();
            let (upcoming, _) = rt.model.upcoming(UPCOMING);
            // The headphones are in: they are the open output, whatever the setting says.
            let spec = real_time_spec(false);
            let mut dsp = reborn_media::DspConfig::with_volume(80);
            dsp.crossfade_ms = crossfade_ms;
            let generation = rt.model.generation;
            rt.listening
                .playback
                .load(songs[0].clone(), upcoming, 0, spec, generation, dsp, 1)
                .unwrap();
            rt.model.playback = PlaybackState::Buffering;
            Self {
                rt,
                main,
                heard,
                observer,
                root,
            }
        }
        /// One pass of the main loop, as far as playback goes.
        fn pass(&mut self) {
            self.main.look(&self.rt);
            self.rt.background_ticks();
            self.main.ui_and_jack(&mut self.rt);
            self.main.playback_events(&mut self.rt);
        }
        fn run(&mut self, time: Duration) {
            let until = Instant::now() + time;
            while Instant::now() < until {
                self.pass();
                thread::sleep(Duration::from_millis(20));
            }
        }
        /// Until song `id` is heard at `ms`.
        fn until(&mut self, id: i64, ms: u64) {
            let limit = Instant::now() + Duration::from_secs(20);
            while self.playing() != id || self.rt.model.position_ms < ms {
                assert!(Instant::now() < limit, "song {id} at {ms} ms never came");
                self.pass();
                thread::sleep(Duration::from_millis(10));
            }
        }
        /// Song `id`, of `seconds`, plays to its end while the loop does not look.
        fn ends_unseen(&mut self, id: i64, seconds: u64) {
            self.until(id, 1_000);
            let song = seconds * 44_100;
            let end = self.written().div_ceil(song) * song;
            let limit = Instant::now() + Duration::from_secs(20);
            while self.written() < end {
                assert!(Instant::now() < limit, "song {id} never ended");
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(DARK_GAP);
        }
        fn playing(&self) -> i64 {
            self.rt.model.current().map_or(0, |t| t.id)
        }
        fn written(&self) -> u64 {
            self.heard.lock().unwrap().written
        }
    }

    /// A 16-bit stereo WAV of `seconds`.
    fn song(folder: &Path, id: i64, seconds: u32) -> Track {
        let data = seconds * 44_100 * 4;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(44_100u32.to_le_bytes());
        wav.extend((44_100u32 * 4).to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend(data.to_le_bytes());
        wav.extend((0..data / 2).flat_map(|i| ((i % 199) as i16).to_le_bytes()));
        let path = folder.join(format!("{id}.wav"));
        fs::write(&path, wav).unwrap();
        Track {
            id,
            title: format!("song {id}"),
            source_id: "internal".into(),
            filename: format!("{id}.wav"),
            size: fs::metadata(&path).unwrap().len(),
            path,
            duration_ms: u64::from(seconds) * 1000,
            online: true,
            ..Default::default()
        }
    }

    /// The dark main loop passes twice a second: a song may end 400 ms before it looks.
    const DARK_GAP: Duration = Duration::from_millis(400);

    #[test]
    fn a_pause_as_a_song_ends_stays_paused() {
        let mut p = Player::new("pause-end", &[2, 3], 0, RepeatMode::Track, false);
        p.ends_unseen(1, 2);
        p.rt.effect(Effect::TogglePlayback).unwrap();
        assert_eq!(p.rt.model.playback, PlaybackState::Paused);
        let written = p.written();
        p.run(Duration::from_millis(1_000));
        assert_eq!(
            (p.rt.model.playback, p.written() - written),
            (PlaybackState::Paused, 0),
            "playback after Pause, and the frames it played"
        );
    }

    #[test]
    fn headphones_pulled_as_a_song_ends_do_not_go_on_from_the_speaker() {
        let mut p = Player::new("jack-end", &[2, 3], 0, RepeatMode::Track, true);
        p.ends_unseen(1, 2);
        p.rt.listening.jack_pending = Some(false);
        let written = p.written();
        p.run(Duration::from_millis(1_000));
        assert_eq!(p.rt.listening.headphones, Some(false));
        assert_eq!(
            (
                p.rt.model.playback,
                p.rt.model.speaker_active,
                p.written() - written
            ),
            (PlaybackState::Paused, false, 0),
            "playback, on the speaker, and the frames it played"
        );
    }

    #[test]
    fn headphones_pulled_at_any_moment_around_a_songs_end_pause_there() {
        let pulls = [RepeatMode::Track, RepeatMode::Off].map(|repeat| {
            [1_800, 1_900, 1_950, 2_000, 2_050, 2_200].map(|at| {
                thread::spawn(move || {
                    let case = format!("{repeat:?} at {at} ms");
                    let mut p =
                        Player::new(&format!("pull-{repeat:?}-{at}"), &[2, 3], 0, repeat, true);
                    p.until(1, 1_000);
                    let from = Instant::now() - Duration::from_millis(p.rt.model.position_ms);
                    while from.elapsed() < Duration::from_millis(at) {
                        p.pass();
                        thread::sleep(Duration::from_millis(5));
                    }
                    p.rt.listening.jack_pending = Some(false);
                    p.pass();
                    let id = p.playing();
                    // The block under way still goes out.
                    p.run(Duration::from_millis(100));
                    let written = p.written();
                    p.run(Duration::from_millis(500));
                    let model = &p.rt.model;
                    assert_eq!(
                        (model.playback, model.speaker_active, p.written() - written),
                        (PlaybackState::Paused, false, 0),
                        "{case}: playback, on the speaker, and the frames it played"
                    );
                    assert!(
                        p.playing() == id || (id, p.playing()) == (1, 2),
                        "{case}: song"
                    );
                })
            })
        });
        for pull in pulls.into_iter().flatten() {
            pull.join().unwrap();
        }
    }

    /// Play right after a start whose last output was these headphones, before Bluetooth is up.
    fn play_at_start(name: &str, headphones: Option<bool>) -> Player {
        let mut p = Player::new(name, &[5], 0, RepeatMode::Off, false);
        p.until(1, 100);
        p.rt.pause();
        p.rt.release_hold_with(true);
        p.rt.model.settings.speaker = true;
        p.rt.listening.headphones = headphones;
        p.rt.listening.lost_peer = LostPeer::at_start(Some("AA:BB".into()), true, Instant::now());
        p
    }

    #[test]
    fn play_at_start_waits_for_the_last_headphones_not_the_speaker() {
        let mut p = play_at_start("start-bt", Some(false));
        let written = p.written();
        p.rt.effect(Effect::TogglePlayback).unwrap();
        p.run(Duration::from_millis(300));
        assert_eq!(
            (p.rt.model.playback, p.written() - written),
            (PlaybackState::Paused, 0),
            "playback, and the frames the speaker played"
        );
        assert!(p
            .rt
            .listening
            .lost_peer
            .as_ref()
            .is_some_and(|l| l.play.is_some()));
    }

    #[test]
    fn a_start_notes_once_when_bluetooth_is_up_or_has_failed() {
        for (available, service) in [(true, "ready"), (false, "failed")] {
            let mut p = play_at_start("start-radio", Some(false));
            let radio = |p: &Player| p.rt.listening.lost_peer.as_ref().unwrap().radio;
            p.rt.bt_state.available = false;
            p.rt.bt_state.service = "starting".into();
            p.rt.lost_peer_tick();
            assert!(radio(&p).is_none(), "still starting");
            p.rt.bt_state.available = available;
            p.rt.bt_state.service = service.into();
            p.rt.lost_peer_tick();
            let first = radio(&p);
            assert!(first.is_some(), "{service}");
            p.rt.lost_peer_tick();
            assert_eq!(radio(&p), first, "{service}");
        }
    }

    #[test]
    fn play_at_start_with_wired_headphones_in_does_not_wait() {
        let p = play_at_start("start-wired", Some(true));
        assert!(!p.rt.awaits_lost_peer());
    }

    /// The player that `start` gives, its first song heard at `ms`, close to its end.
    /// A busy machine may look only when that song is over: then it is started again.
    fn near_the_end(ms: u64, start: impl Fn() -> Player) -> Player {
        for _ in 0..5 {
            let mut p = start();
            let limit = Instant::now() + Duration::from_secs(20);
            while p.playing() == 1 && p.rt.model.playback != PlaybackState::Stopped {
                if p.rt.model.position_ms >= ms {
                    return p;
                }
                assert!(Instant::now() < limit, "song 1 at {ms} ms never came");
                p.pass();
                thread::sleep(Duration::from_millis(10));
            }
        }
        panic!("song 1 was over five times before it was looked at from {ms} ms on");
    }

    #[test]
    fn a_pause_at_a_gapless_song_change_stays_paused() {
        let mut p = near_the_end(1_750, || {
            Player::new("pause-gapless", &[2, 4], 0, RepeatMode::Off, false)
        });
        thread::sleep(DARK_GAP);
        p.rt.effect(Effect::TogglePlayback).unwrap();
        assert_eq!(p.rt.model.playback, PlaybackState::Paused);
        p.run(Duration::from_millis(1_000));
        assert!(p.rt.listening.playback.is_held(), "nothing sounds");
        let held = p.rt.model.playback;
        // The held pause runs out: only a paused player may sleep.
        p.rt.listening.held_since = Instant::now().checked_sub(HOLD_LIMIT);
        p.run(Duration::from_millis(200));
        assert_eq!(
            (held, p.rt.model.playback),
            (PlaybackState::Paused, PlaybackState::Paused),
            "while held, and after the output closed"
        );
    }

    #[test]
    fn play_next_during_a_crossfade_is_not_dropped() {
        let mut p = Player::new("next-late", &[8, 6, 6, 6], 4_000, RepeatMode::Off, false);
        p.until(1, 5_500);
        p.rt.effect(Effect::PlayNext(3)).unwrap();
        let queued = p.rt.model.queue_entry_ids[1];
        assert!(p.rt.model.is_queued(queued), "announced as next");
        p.run(Duration::from_millis(3_000));
        assert_ne!(p.playing(), 1);
        let to_come = p.rt.model.upcoming(9).1;
        assert!(
            p.rt.model.current_entry_id() == Some(queued) || to_come.contains(&queued),
            "song {} plays, to come {to_come:?}: {queued:?}, queued as next, is gone",
            p.playing()
        );
    }

    #[test]
    fn shuffle_during_a_crossfade_skips_no_song() {
        let mut seconds = vec![8];
        seconds.extend([6; 30]);
        let mut p = Player::new("shuffle-late", &seconds, 4_000, RepeatMode::Off, false);
        p.until(1, 5_500);
        p.rt.effect(Effect::SetShuffle(ShuffleMode::Songs)).unwrap();
        // Looked at as the song changes: a busy machine may run on into the one after.
        let limit = Instant::now() + Duration::from_secs(20);
        while p.playing() == 1 {
            assert!(Instant::now() < limit, "the second song never came");
            p.run(Duration::from_millis(20));
        }
        assert_eq!(
            p.rt.model.queue.len() - p.rt.model.queue_position - 1,
            29,
            "songs to come after the second of 31"
        );
    }

    #[test]
    fn a_song_removed_during_a_crossfade_never_plays_under_another_name() {
        let mut p = Player::new("remove-late", &[8, 6, 6], 4_000, RepeatMode::Off, false);
        p.until(1, 5_500);
        p.rt.effect(Effect::QueueRemove(1)).unwrap();
        p.run(Duration::from_millis(3_500));
        // Song 1 is over by now, whatever follows it.
        assert_ne!(p.playing(), 1, "at {} ms", p.rt.model.position_ms);
    }

    #[test]
    fn the_end_of_song_sleep_timer_pauses_with_repeat_one() {
        let mut p = Player::new("sleep-one", &[2], 0, RepeatMode::Track, false);
        p.until(1, 500);
        p.rt.effect(Effect::SetSleepTimer(reborn_core::SleepChoice::EndOfItem))
            .unwrap();
        p.run(Duration::from_millis(3_000));
        assert_eq!(p.rt.model.playback, PlaybackState::Paused);
    }

    /// Play, and the ms of sound it gave: until over half a second, or until it stopped again.
    /// A busy machine may take over a second to open the song.
    fn heard_after_play(p: &mut Player) -> u64 {
        let written = p.written();
        p.rt.effect(Effect::TogglePlayback).unwrap();
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            p.run(Duration::from_millis(20));
            let ms = (p.written() - written) * 1000 / 44_100;
            if ms > 500 || p.rt.model.playback == PlaybackState::Stopped || Instant::now() >= limit
            {
                return ms;
            }
        }
    }

    #[test]
    fn play_after_the_last_song_ended_is_heard() {
        let mut p = near_the_end(1_750, || {
            Player::new("replay", &[2], 0, RepeatMode::Off, false)
        });
        p.run(Duration::from_millis(600));
        assert_eq!(p.rt.model.playback, PlaybackState::Stopped);
        let ms = heard_after_play(&mut p);
        assert!(
            ms > 500,
            "Play gave {ms} ms of sound, then {:?}",
            p.rt.model.playback
        );
    }

    /// The end of the song while the main loop looks at nothing: in the dark it passes twice a
    /// second, so the last position and the end of the song come in one pass.
    fn end_unseen(p: &mut Player) {
        let limit = Instant::now() + Duration::from_secs(20);
        while p.rt.listening.playback.audio_state()["state"] != "stopped" {
            assert!(Instant::now() < limit, "the song never ended");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn play_after_a_last_song_that_ended_between_two_passes_starts_it_over() {
        let mut p = Player::new("replay-dark", &[2], 0, RepeatMode::Off, false);
        p.until(1, 100);
        end_unseen(&mut p);
        p.pass();
        p.pass();
        assert_eq!(p.rt.model.playback, PlaybackState::Stopped);
        let at = p.rt.model.position_ms;
        let ms = heard_after_play(&mut p);
        assert!(
            ms > 500,
            "stopped at {at} ms; Play gave {ms} ms of sound, then {:?}",
            p.rt.model.playback
        );
    }

    #[test]
    fn a_seek_in_a_song_of_unknown_length_does_not_go_to_its_start() {
        let mut p = Player::new("seek-unknown", &[8], 0, RepeatMode::Off, false);
        p.rt.model.queue[0].duration_ms = 0;
        p.until(1, 1_000);
        p.rt.seek_by(3_000);
        assert!(
            p.rt.model.position_ms >= 4_000,
            "{}",
            p.rt.model.position_ms
        );
    }

    #[test]
    fn a_missing_song_is_passed_over_without_gapless() {
        let mut p = near_the_end(1_500, || {
            let mut p = Player::new("missing", &[2, 2, 3], 0, RepeatMode::Off, false);
            p.rt.model.settings.gapless_enabled = false;
            p.rt.listening
                .playback
                .set_upcoming(p.rt.model.generation, vec![], vec![]);
            fs::remove_file(p.root.join("music/2.wav")).unwrap();
            p
        });
        p.until(3, 1);
    }

    #[test]
    fn a_damaged_song_is_passed_over_without_gapless_and_damaged_ones_end() {
        for (name, repeat) in [("bad", RepeatMode::Off), ("bad-all", RepeatMode::All)] {
            let mut p = near_the_end(1_500, || {
                let mut p = Player::new(name, &[2, 2, 3], 0, repeat, false);
                p.rt.model.settings.gapless_enabled = false;
                p.rt.listening
                    .playback
                    .set_upcoming(p.rt.model.generation, vec![], vec![]);
                fs::write(p.root.join("music/2.wav"), b"not a song").unwrap();
                p
            });
            p.until(3, 1);
            for song in ["1.wav", "3.wav"] {
                fs::write(p.root.join("music").join(song), b"not a song").unwrap();
            }
            let limit = Instant::now() + Duration::from_secs(20);
            while p.rt.passes_over()
                || !matches!(
                    p.rt.model.playback,
                    PlaybackState::Stopped | PlaybackState::Error
                )
            {
                assert!(Instant::now() < limit, "{name}: never ended");
                p.pass();
                thread::sleep(Duration::from_millis(10));
            }
            let generation = p.rt.model.generation;
            p.run(Duration::from_millis(1_000));
            assert_eq!(p.rt.model.generation, generation, "{name}: still trying");
        }
    }

    #[test]
    fn an_empty_song_with_repeat_one_does_not_start_over_without_end() {
        let mut p = Player::new("empty-one", &[0], 0, RepeatMode::Track, false);
        let first = p.rt.model.generation;
        p.run(Duration::from_millis(3_000));
        let starts = p.rt.model.generation - first;
        assert!(
            starts < 5,
            "{starts} starts in 3 s, {:?}",
            p.rt.model.playback
        );
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fixtures")
            .join(name)
    }

    #[test]
    fn a_book_that_could_not_be_read_is_asked_for_again_at_its_next_opening() {
        let mut p = Player::new("chapters-again", &[2], 0, RepeatMode::Off, false);
        let path = p.root.join("music/book.m4b");
        let part = Track {
            path: path.clone(),
            filename: "book.m4b".into(),
            book: true,
            ..p.rt.model.library.tracks[0].clone()
        };
        p.rt.model.library.tracks = vec![part];
        let book = reborn_core::books::books(&p.rt.model.library.tracks).remove(0);
        p.rt.listening.chapter_reader = Some(books::ChapterReader::spawn().unwrap());
        let answered = |p: &mut Player| {
            for _ in 0..500 {
                p.rt.receive_chapters();
                let marks = p.rt.model.library.chapters.get(&path).map(Vec::len);
                if marks.is_some() || p.rt.listening.chapters_asked.is_empty() {
                    return marks;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("no answer from the chapter reader");
        };
        p.rt.request_chapters(&book);
        assert_eq!(answered(&mut p), None);
        fs::copy(fixture("book-chapters.m4b"), &path).unwrap();
        p.rt.request_chapters(&book);
        assert_eq!(answered(&mut p), Some(3));
    }

    /// Seconds of processor time one main-loop pass takes when a chapter answer
    /// of a book in `n` files is in.
    fn chapter_pass(n: usize) -> f64 {
        let mut p = Player::new(&format!("bible-{n}"), &[2], 0, RepeatMode::Off, false);
        let one = p.rt.model.library.tracks[0].clone();
        let parts: Vec<Track> = (0..n)
            .map(|i| Track {
                id: i as i64 + 1,
                path: p.root.join(format!("music/{i:04}.mp3")),
                filename: format!("{i:04}.mp3"),
                book: true,
                ..one.clone()
            })
            .collect();
        let book = reborn_core::books::books(&parts).remove(0);
        p.rt.model.replace_queue(parts.clone(), 0).unwrap();
        p.rt.model.book = Some(reborn_core::books::Listening::new(&book, &parts, 1.));
        let reader = books::ChapterReader::spawn().unwrap();
        let mut best = f64::MAX;
        for part in &parts[..5] {
            fs::copy(fixture("book-chapters.m4b"), &part.path).unwrap();
            reader.want(vec![part.path.clone()]);
        }
        p.rt.listening.chapter_reader = Some(reader);
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(10));
            let before = p.rt.model.library.chapters.len();
            let ((), took) = crate::cpu_time::cpu_time(|| p.rt.receive_chapters());
            if p.rt.model.library.chapters.len() > before {
                best = best.min(took);
            }
        }
        assert_eq!(p.rt.model.library.chapters.len(), 5);
        assert!(p.rt.model.book.as_ref().unwrap().chapters.len() > n);
        best
    }

    #[test]
    fn chapter_marks_of_a_book_in_many_files_do_not_hold_the_screen() {
        let time = |n| (0..2).map(|_| chapter_pass(n)).fold(f64::MAX, f64::min);
        let (small, large) = (time(300), time(1_200));
        assert!(
            large < small * 11.,
            "4 times the files took {:.0} times as long",
            large / small
        );
    }

    /// Starts one effect in a library of 40,000 songs.
    fn long_list(effect: Effect) -> Player {
        let mut p = Player::new("long-list", &[2], 0, RepeatMode::Off, false);
        let one = p.rt.model.library.tracks[0].clone();
        p.rt.model.library.tracks = vec![one; 40_000];
        p.rt.ui.notice.clear();
        p.rt.effect(effect).unwrap();
        assert_eq!(p.rt.model.queue.len(), 20_000);
        p
    }
    fn play_long(selected: usize, shuffle: ShuffleMode, whole: bool) -> Effect {
        Effect::PlayCollection {
            selected,
            members: (0..40_000).collect(),
            shuffle,
            whole,
            source: String::new(),
            origin: None,
        }
    }

    #[test]
    fn more_songs_than_the_queue_holds_play_and_queue_as_many_as_fit_and_say_so() {
        for shuffle in [ShuffleMode::Off, ShuffleMode::Songs] {
            let p = long_list(play_long(0, shuffle, true));
            assert_eq!(p.rt.ui.notice, "Playing 20000 of 40000 songs");
        }
        let mut p = long_list(play_long(0, ShuffleMode::Off, true));
        let all: Vec<usize> = (0..40_000).collect();
        let full = p.rt.queue_songs(all.clone(), true).unwrap_err();
        assert_eq!(friendly_error(&full), "The queue is full.");
        p.rt.play_members(0, vec![0, 1], ShuffleMode::Off, String::new(), None)
            .unwrap();
        p.rt.queue_songs(all.clone(), true).unwrap();
        assert_eq!(p.rt.model.queue.len(), 20_000);
        assert_eq!(p.rt.ui.notice, "The first 19998 of 40000 songs play next");
        p.rt.model.queue.clear();
        p.rt.model.queue_entry_ids.clear();
        p.rt.queue_songs(all, false).unwrap();
        assert_eq!(p.rt.model.queue.len(), 20_000);
        assert_eq!(
            p.rt.ui.notice,
            "The first 20000 of 40000 songs added to queue"
        );
    }

    #[test]
    fn a_song_picked_in_a_long_list_plays_without_a_notice() {
        for pick in [
            Effect::Play(7_000),
            play_long(7_000, ShuffleMode::Off, false),
        ] {
            assert_eq!(long_list(pick).rt.ui.notice, "");
        }
    }

    #[test]
    fn plays_stay_with_a_card_that_is_out_when_the_library_was_made_anew() {
        let mut p = Player::new("new-library", &[2], 0, RepeatMode::Off, false);
        let mut on_card = p.rt.model.library.tracks[0].clone();
        on_card.duration_ms = 200_000;
        on_card.path = "/none/card".into();
        on_card.path.push(&on_card.filename);
        p.rt.model.play_stats.record(&on_card);
        let mut copy = on_card.clone();
        copy.path = "/none/internal".into();
        copy.path.push(&copy.filename);
        p.rt.model.library.last_scan = Some(Default::default());
        for before in [vec![], vec![copy.clone()]] {
            p.rt.model.library.tracks = before;
            p.rt.follow_moved_songs(std::slice::from_ref(&copy));
        }
        assert_eq!(p.rt.model.play_stats.plays(&on_card), 1);
        assert_eq!(p.rt.model.play_stats.plays(&copy), 0);
    }

    #[test]
    fn play_counts_follow_songs_moved_between_scans() {
        let mut p = Player::new("moved-plays", &[2], 0, RepeatMode::Off, false);
        let mut t = p.rt.model.library.tracks[0].clone();
        t.duration_ms = 200_000;
        p.rt.model.play_stats.record(&t);
        t.path = "/none/Sorted".into();
        t.path.push(&t.filename);
        p.rt.follow_moved_songs(std::slice::from_ref(&t));
        assert_eq!(p.rt.model.play_stats.plays(&t), 1);
        let saved = p.root.join(scrobbling::PLAY_STATS);
        assert_eq!(
            reborn_core::play_stats::PlayStats::load(&saved).plays(&t),
            1
        );
    }

    /// What the copies of `state/NAME` hold.
    fn copies_of(p: &Player, name: &str) -> Vec<String> {
        let found = fs::read_dir(p.root.join("state/copies")).unwrap().flatten();
        let own = found.filter(|e| e.file_name().to_string_lossy().starts_with(name));
        own.map(|e| fs::read_to_string(e.path()).unwrap()).collect()
    }

    #[test]
    fn no_copy_brings_back_what_the_listener_cleared() {
        let mut p = Player::new("cleared", &[2, 2, 2], 0, RepeatMode::Off, false);
        let session = p.root.join("state/session.json");
        let sessions = |p: &Player| -> Vec<AppModel> {
            let texts = copies_of(p, "session.json").into_iter();
            texts
                .map(|t| AppModel::read(t.as_bytes()).unwrap())
                .collect()
        };
        for effect in [
            Effect::ClearQueue,
            Effect::ClearQueued,
            Effect::ResetSettings,
        ] {
            let queued = p.rt.model.library.tracks[1].clone();
            p.rt.model.insert_queue_entry(1, queued).unwrap();
            p.rt.model.queue_queued = p.rt.model.queue_entry_ids[1..2].iter().copied().collect();
            p.rt.model.settings.scrobble_log = true;
            reborn_core::copies::forget(&session);
            p.rt.model.checkpoint(&session).unwrap();
            let (before, reset) = (p.rt.model.queue.len(), effect == Effect::ResetSettings);
            assert!(sessions(&p)[0].queue.len() == before && sessions(&p)[0].settings.scrobble_log);
            p.rt.effect(effect.clone()).unwrap();
            for m in sessions(&p) {
                let old = if reset {
                    m.settings.scrobble_log
                } else {
                    m.queue.len() == before
                };
                assert!(!old, "{effect:?}");
            }
        }
    }

    #[test]
    fn no_copy_brings_back_a_forgotten_book_or_station() {
        let mut p = quiet_player("forgotten");
        let book = Track {
            book: true,
            online: true,
            path: "/m/Audiobooks/Momo/01.mp3".into(),
            filename: "01.mp3".into(),
            duration_ms: 600_000,
            ..Default::default()
        };
        p.rt.model.library.tracks.push(book);
        let library = &mut p.rt.model.library;
        let momo = reborn_core::books::books(&library.tracks).remove(0);
        library
            .shelf
            .record(&momo, &library.tracks, 0, 61_000, 1., 1);
        p.rt.write_shelf();
        assert!(copies_of(&p, "books.json")[0].contains("Momo"));
        p.rt.effect(Effect::ForgetBook(momo.key)).unwrap();
        assert!(!copies_of(&p, "books.json").concat().contains("Momo"));
        let station = reborn_core::RadioStation {
            name: "Jazz".into(),
            url: "http://jazz.example/".into(),
            ..Default::default()
        };
        p.rt.toggle_favorite(station.clone()).unwrap();
        assert!(copies_of(&p, "radio.json")[0].contains("Jazz"));
        p.rt.toggle_favorite(station).unwrap();
        assert!(!copies_of(&p, "radio.json").concat().contains("Jazz"));
    }

    #[test]
    fn a_restored_file_is_told_once_with_the_screen_on() {
        let mut p = quiet_player("told");
        let path = p.root.join(scrobbling::PLAY_STATS);
        p.rt.model.play_stats.save(&path).unwrap();
        fs::write(&path, "{").unwrap();
        reborn_core::play_stats::PlayStats::load(&path);
        p.rt.model.screen_off = true;
        p.pass();
        assert_eq!(p.rt.ui.notice, "", "not in the dark");
        p.rt.model.screen_off = false;
        p.pass();
        assert!(p.rt.ui.notice.contains("damaged"), "{}", p.rt.ui.notice);
        p.rt.ui.notice.clear();
        p.pass();
        assert_eq!(p.rt.ui.notice, "");
    }

    #[test]
    fn a_damaged_session_starts_with_the_copys_queue_and_its_own_newer_settings() {
        let p = Player::new("damaged-session", &[2, 2], 0, RepeatMode::Off, false);
        let path = p.root.join("state/session.json");
        let mut model = p.rt.model.clone();
        model.settings.volume = 20;
        model.settings.theme = "classic".into();
        model.checkpoint(&path).unwrap();
        // Later settings, and a queue that does not read.
        fs::write(
            &path,
            r#"{"schema":3,"model":{"queue":7,"settings":{"brightness":35}}}"#,
        )
        .unwrap();
        let back = open_session(&path, &p.main.log);
        assert_eq!((back.queue.len(), back.settings.brightness), (2, 35));
        assert_eq!(
            (back.settings.volume, &*back.settings.theme),
            (20, "classic")
        );
        // One value a later Reborn wrote: its own queue and place, not the copy's.
        model.queue.truncate(1);
        model.queue_entry_ids.truncate(1);
        (model.queue_position, model.position_ms) = (0, 42_000);
        let mut later = serde_json::json!({"schema": 3, "model": model});
        later["model"]["queue_origin"] = serde_json::json!({"screen": "podcasts"});
        later["model"]["settings"]["repeat"] = "podcast".into();
        fs::write(&path, later.to_string()).unwrap();
        let back = open_session(&path, &p.main.log);
        assert_eq!((back.queue.len(), back.position_ms), (1, 42_000));
        assert_eq!((back.settings.volume, back.queue_origin), (20, None));
        let next = AppModel::restore(&path).unwrap();
        assert_eq!((next.queue.len(), next.position_ms), (1, 42_000));
        // A reset removes the file: nothing comes back, now or later.
        fs::remove_file(&path).unwrap();
        assert!(open_session(&path, &p.main.log).queue.is_empty());
        fs::write(&path, "{").unwrap();
        assert!(open_session(&path, &p.main.log).queue.is_empty());
    }

    #[test]
    fn a_session_that_cannot_be_opened_is_left_as_it_is() {
        let p = Player::new("unread-session", &[2, 2], 0, RepeatMode::Off, false);
        let path = p.root.join("state/session.json");
        let mut model = p.rt.model.clone();
        model.settings.volume = 20;
        model.checkpoint(&path).unwrap();
        let (good, saved) = (path.with_extension("good"), fs::read(&path).unwrap());
        // A link to itself fails to open for root too.
        fs::rename(&path, &good).unwrap();
        std::os::unix::fs::symlink(&path, &path).unwrap();
        let back = open_session(&path, &p.main.log);
        assert_eq!(
            (back.queue.len(), back.settings.volume),
            (2, 20),
            "the copy"
        );
        AppModel::default().checkpoint(&path).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        fs::rename(&good, &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), saved);
    }

    #[test]
    fn a_locked_button_does_nothing_and_is_no_activity() {
        use reborn_core::{NormalizedInput as N, PhysicalControl as C};
        let mut p = quiet_player("locked");
        assert!(!p.rt.locked_out(N::Press(C::Select)));
        p.rt.ui.locked = true;
        let before = p.rt.last_activity;
        for input in [
            N::Press(C::VolumeUp),
            N::WheelClockwise(3),
            N::LongPress(C::Back),
        ] {
            p.rt.ui.notice.clear();
            p.rt.dirty.render = false;
            assert!(p.rt.locked_out(input), "{input:?}");
            assert!(p.rt.ui.notice.is_empty() && p.rt.last_activity == before);
        }
        p.rt.model.screen_off = true;
        p.rt.ui.lock_page = None;
        p.rt.dirty.render = false;
        assert!(p.rt.locked_out(N::Press(C::Next)) && p.rt.ui.notice.is_empty());
        assert!(!p.rt.dirty.render && p.rt.last_activity == before);
        assert!(p.rt.ui.lock_page.is_none());
        assert!(!p.rt.locked_out(N::LongPress(C::Power)), "never locked");
    }

    #[test]
    fn a_press_belongs_to_the_side_of_the_lock_it_began_on() {
        use reborn_core::{Action, NormalizedInput as N, PhysicalControl as C};
        let mut p = quiet_player("lock-held");
        let mut router = reborn_platform::input::ActionRouter::default();
        let mut send = |p: &mut Player, input: N| -> Option<Vec<Action>> {
            let event = reborn_platform::input::InputEvent {
                device: "test".into(),
                kernel_mono_us: None,
                input,
            };
            (!p.rt.locked_out(input)).then(|| router.route(&event, true))
        };
        // Held as the lock goes on: its hold and its release still arrive, the next press does not.
        for key in [C::Next, C::Previous, C::VolumeUp, C::PlayPause] {
            p.rt.ui.locked = false;
            send(&mut p, N::Press(key)).unwrap();
            p.rt.ui.locked = true;
            assert!(send(&mut p, N::LongPress(key)).is_some(), "{key:?} hold");
            assert!(send(&mut p, N::Repeat(key)).is_some(), "{key:?} repeat");
            assert!(send(&mut p, N::Release(key)).is_some(), "{key:?} release");
            assert_eq!(send(&mut p, N::Press(key)), None, "{key:?} again");
            // Pressed while locked: nothing of it acts, also when it ends unlocked.
            p.rt.ui.locked = false;
            for input in [N::Repeat(key), N::LongPress(key), N::Release(key)] {
                assert_eq!(send(&mut p, input), None, "{input:?}");
            }
            assert!(send(&mut p, N::Press(key)).is_some(), "{key:?} fresh");
            assert!(send(&mut p, N::Cancel(key)).is_some());
        }
        // A button whose press was never seen is locked; the wheel has no press.
        p.rt.ui.locked = true;
        assert_eq!(send(&mut p, N::Release(C::Back)), None);
        assert_eq!(send(&mut p, N::WheelClockwise(1)), None);
    }

    fn quiet_player(name: &str) -> Player {
        Player::new(name, &[2], 0, RepeatMode::Off, false)
    }

    /// The skin "Mine", which names the picture `bar.png`; `whole`: with that picture.
    fn install_skin(p: &Player, whole: bool) {
        let dir = p.root.join("music/Skins/Mine");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("skin.json"),
            json!({"format": 1, "name": "Mine", "palette": {"bg": "#FFFFFF", "text": "#000000"},
                "images": {"bar": "bar.png"},
                "screens": {"toast": [{"type": "image", "w": 10, "h": 10, "image": "bar"}]}})
            .to_string(),
        )
        .unwrap();
        if whole {
            let picture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../skins/classic/images/battery.png");
            fs::copy(picture, dir.join("bar.png")).unwrap();
        }
    }
    fn mine(p: &Player) -> &reborn_ui::skin::SkinInfo {
        p.rt.ui.themes.iter().find(|t| t.id == "Mine").unwrap()
    }

    #[test]
    fn a_skin_that_does_not_load_leaves_the_current_look() {
        let mut p = quiet_player("skin-refused");
        let light = reborn_ui::theme::REBORN_LIGHT;
        p.rt.effect(Effect::SetTheme(light.into())).unwrap();
        install_skin(&p, false);
        p.rt.effect(Effect::ScanThemes).unwrap();
        p.rt.effect(Effect::SetTheme("Mine".into())).unwrap();
        assert!(mine(&p).problem.is_some(), "refused, with the reason");
        assert_eq!(p.rt.model.settings.theme, light);
        assert!(p.rt.ui.light, "Reborn Light stays");
        // One that loads replaces it, and Reborn Light can be chosen again.
        install_skin(&p, true);
        p.rt.effect(Effect::SetTheme("Mine".into())).unwrap();
        assert!(!p.rt.ui.light && p.rt.ui.skin.is_some());
        p.rt.effect(Effect::SetTheme(light.into())).unwrap();
        assert!(p.rt.ui.light && p.rt.ui.skin.is_none());
    }

    #[test]
    fn resetting_the_settings_brings_reborns_own_look_back() {
        let mut p = quiet_player("skin-reset");
        install_skin(&p, true);
        for id in [reborn_ui::theme::REBORN_LIGHT, "Mine"] {
            p.rt.effect(Effect::SetTheme(id.into())).unwrap();
            assert_eq!(p.rt.model.settings.theme, id);
            p.rt.effect(Effect::ResetSettings).unwrap();
            assert_eq!(p.rt.model.settings.theme, "");
            assert!(!p.rt.ui.light && p.rt.ui.skin.is_none(), "after {id}");
        }
    }

    #[test]
    fn a_repaired_skin_can_be_picked_without_a_restart() {
        let mut p = quiet_player("skin-repaired");
        install_skin(&p, false);
        p.rt.effect(Effect::ScanThemes).unwrap();
        p.rt.effect(Effect::SetTheme("Mine".into())).unwrap();
        assert!(mine(&p).problem.is_some());
        install_skin(&p, true);
        p.rt.effect(Effect::ScanThemes).unwrap();
        assert_eq!(mine(&p).problem, None);
        p.rt.effect(Effect::SetTheme("Mine".into())).unwrap();
        assert!(p.rt.ui.skin.is_some());
    }

    #[test]
    fn a_chosen_skin_that_is_gone_leaves_a_usable_look_and_comes_back() {
        let mut p = quiet_player("skin-gone");
        p.rt.model.settings.theme = "Mine".into();
        assert!(p.rt.apply_theme("Mine", false).is_err());
        assert!(p.rt.ui.skin.is_none(), "Reborn's own look");
        assert_eq!(p.rt.model.settings.theme, "Mine", "the choice stays");
        install_skin(&p, true);
        p.rt.retry_saved_skin();
        assert!(p.rt.ui.skin.is_some());
        // Taken away while in use, it stays on screen.
        fs::remove_dir_all(p.root.join("music/Skins")).unwrap();
        p.rt.retry_saved_skin();
        assert!(p.rt.ui.skin.is_some());
    }

    #[test]
    fn clearing_the_cache_keeps_the_playing_songs_cover() {
        let mut p = quiet_player("art-clear");
        p.rt.art = true;
        p.rt.art_owner = crate::runtime::art_owner_of(&p.rt.model);
        assert!(p.rt.art_owner.is_some());
        p.rt.effect(Effect::ClearCache).unwrap();
        assert!(p.rt.art, "Now Playing keeps its cover");
        // A station's logo has no owner: it is read from the cache again.
        p.rt.art_owner = None;
        p.rt.effect(Effect::ClearCache).unwrap();
        assert!(!p.rt.art);
    }

    #[test]
    fn a_scan_replaces_the_covers_that_changed_and_no_others() {
        let mut p = quiet_player("art-added");
        let music = p.root.join("music");
        let sources = vec![reborn_core::Source {
            id: "internal".into(),
            kind: reborn_core::MediaSource::Internal,
            root: music.clone(),
            online: true,
            mount: "fixture".into(),
            mount_id: None,
        }];
        p.rt.model.sources = sources.clone();
        p.rt.db.sources(sources.clone()).unwrap();
        p.rt.thumbs = Some(artwork::Worker::spawn().unwrap());
        let scan = |p: &mut Player| {
            p.rt.scanner.scan(sources.clone()).unwrap();
            p.rt.model.apply(Event::LibraryScanStarted);
            let limit = Instant::now() + Duration::from_secs(60);
            while p.rt.model.library.scanning || p.rt.query.is_some() {
                assert!(Instant::now() < limit, "the scan never ended");
                p.main.scan_results(&mut p.rt);
                p.main.query_results(&mut p.rt);
                thread::sleep(Duration::from_millis(5));
            }
        };
        scan(&mut p);
        let track = p.rt.model.library.tracks[0].clone();
        let key = reborn_ui::art_key(&track);
        let job = |p: &Player, key| track_art::job(&p.rt.model, &track, key, p.root.join("cache"));
        let replies = |p: &mut Player| p.rt.thumbs.as_ref().unwrap().when_idle();
        let ask = |p: &mut Player| {
            let job = job(p, key);
            p.rt.thumbs.as_mut().unwrap().want(vec![job]);
            replies(p)
        };
        // No cover yet; it is not looked for again on every pass, but after a scan.
        assert!(matches!(&ask(&mut p)[..], [none] if none.rgba.is_none()));
        p.rt.thumbs.as_mut().unwrap().record_failure(key);
        p.rt.ui.mark_cover_missing(key);
        assert!(ask(&mut p).is_empty(), "failed before");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/covers");
        let cover = music.join("cover.jpg");
        fs::copy(fixtures.join("baseline.jpg"), &cover).unwrap();
        scan(&mut p);
        let added = ask(&mut p).remove(0).rgba;
        assert!(added.is_some(), "the cover added");
        // Cover Flow's centre shows it at full resolution too.
        let centre = job(&p, key);
        p.rt.thumbs.as_mut().unwrap().want_cover(centre);
        assert!(
            matches!(&replies(&mut p)[..], [one] if one.slot == artwork::Slot::Centre && one.rgba.is_some())
        );
        p.rt.ui.collection_art.set(Some(key));
        scan(&mut p);
        assert_eq!(p.rt.ui.collection_art.get(), Some(key), "still shown");
        assert!(
            replies(&mut p).is_empty(),
            "nothing changed, nothing made again"
        );
        fs::copy(fixtures.join("cmyk.jpg"), &cover).unwrap();
        scan(&mut p);
        assert_eq!(
            p.rt.ui.collection_art.get(),
            Some(key),
            "shown until the new one is"
        );
        let mut new = replies(&mut p);
        new.sort_by_key(|reply| reply.slot != artwork::Slot::Thumb);
        assert_eq!(new.len(), 2, "the thumbnail and the large one");
        assert!(new[0].slot == artwork::Slot::Thumb);
        assert!(new[1].slot == artwork::Slot::Centre && new[1].rgba.is_some());
        assert!(new[0].rgba.is_some() && new[0].rgba != added, "replaced");
        fs::remove_file(&cover).unwrap();
        scan(&mut p);
        let gone = replies(&mut p);
        assert!(gone.len() == 2 && gone.iter().all(|r| r.rgba.is_none()));
    }
}

#[cfg(test)]
impl Runtime {
    /// A player without a screen, a sound card or a radio.
    pub(crate) fn for_tests(
        model: AppModel,
        playback: playback::Playback,
        log: Observer,
        db: Database,
        scanner: Scanner,
        root: PathBuf,
        background: background::Gate,
    ) -> Runtime {
        let undated = reborn_platform::scrobble::Lines::new(root.join(scrobbling::UNDATED));
        Runtime {
            app_store: Default::default(),
            apps_reply: None,
            cable_known_until: None,
            skin_store: Default::default(),
            card: Default::default(),
            deleting: vec![],
            skin_on_trial: false,
            queued_platform: None,
            bt_restoring: None,
            update_idle_since: None,
            zone_lookup_again: false,
            scan_asked: false,
            listening: Listening::new(playback),
            bluetooth_off_by_user: false,
            interaction_hints: reborn_platform::workload::Hints::default(),
            model,
            ui: Ui::default(),
            platform: None,
            platform_refresh_pending: false,
            platform_observed: false,
            announced_setup: false,
            asked_reports: false,
            boot_fade: 0,
            thumbs: None,
            log,
            db,
            scanner,
            wifi: None,
            bluetooth: None,
            wifi_state: Default::default(),
            bt_state: Default::default(),
            graphics: None,
            graphics_recovery: graphics_recovery::Recovery::default(),
            woke_at: None,
            power: Value::Null,
            kernel_events: Arc::new(Mutex::new(Vec::new())),
            background,
            lyrics: Default::default(),
            art: false,
            art_square: Vec::new(),
            history_seen: None,
            history_track: None,
            dirty: DirtyState {
                render: true,
                persistence: false,
                position: false,
            },
            root: root.clone(),
            radio_favorites: reborn_platform::radio::load_favorites(&root.join("state/radio.json")),
            radio_current: None,
            radio_sequence: 0,
            whats_new_reply: None,
            whats_new_asked: false,
            radio_replies: std::sync::mpsc::channel(),
            radio_directory: Arc::new(Mutex::new(None)),
            radio_live: None,
            radio_list: vec![],
            scrobbles: reborn_core::scrobble::Tracker::default(),
            scrobbles_undated: undated.load(),
            undated_file: undated,
            undated_failed: false,
            scrobble_queue: reborn_platform::scrobble::Queue::new(
                root.join("state/scrobbles.jsonl"),
            ),
            clock_status: root.join("time-status.json"),
            clock_trusted: None,
            clock_dates: false,
            marks_retry: Default::default(),
            session_retry: Default::default(),
            not_saved: None,
            lastfm: scrobbling::LastFm::load(&root),
            radio_logos: None,
            radio_art: None,
            radio_art_pending: None,
            asked_art: None,
            films_written: 0,
            large_picture: Default::default(),
            last_action: String::new(),
            listener: for_you::Listener::new(&root, true),
            art_owner: None,
            art_held: None,
            playlist_worker: None,
            headless: true,
            last_activity: Instant::now(),
            query: None,
            input_resume: false,
            sleep_prepared: false,
            sleep_prepared_since: None,
            dark_since: None,
            sleep_attempt: None,
            sleep_refusals: 0,
            sleep_try_prepared: false,
            sleep_block_told: false,
            sleepless_off_asked: false,
            unused: Default::default(),
            sleep_refused_for_charger: false,
            sleep_requested_at: None,
            power_sleep_at: None,
            wifi_idle_off: false,
            idle_note: None,
            // No test may turn off the computer it runs on.
            request_shutdown: |_| Err("no power daemon in a test".into()),
            wifi_idle_failed: false,
            reached_from_afar: || false,
            wifi_glance: false,
            wifi_alone: Default::default(),
            wifi_alone_untold: false,
            near: Default::default(),
            unpairing: None,
            bt_idle_off: false,
            awake_published: None,
            timeout_published: None,
            parties: Default::default(),
        }
    }
}
