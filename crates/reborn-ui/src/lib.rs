#![forbid(unsafe_code)]

mod accent;
pub mod alarms;
mod app_drawer;
mod app_store_page;
mod apps_page;
pub mod art;
mod boot;
mod buttons_page;
mod canvas;
pub mod car_lists;
mod catalog;
pub mod charge;
pub mod clocks;
mod clusters;
mod components;
mod cover_turn;
mod customize;
mod date_time;
pub mod diagnostics;
mod fast_scrolling;
mod flow;
mod folders;
mod follow;
mod fontdata;
mod glyph_cache;
mod skin_store;
pub use skin_store::SHIPPED as SHIPPED_PICTURE;
mod views_app_store;
mod views_apps;
mod views_places;
mod views_store;
pub use app_drawer::LAUNCH;
pub use glyph_cache::{
    available as cjk_font_available, set_budget as set_glyph_budget, GLYPHS_PER_FRAME,
};
pub mod keyboard;
mod light;
mod lock_page;
pub mod lyrics;
mod maskdata;
mod morph;
mod motion;
pub mod pages;
mod place_details;
mod play_options;
mod playing_return;
pub mod playlist_index;
mod playlists_ui;
pub mod podcasts;
pub mod qr;
mod quick_menu;
mod ratings;
mod reorder;
pub use playlists_ui::{is_favorites as playlists_is_favorites, PlaylistsView};
mod actions;
mod context_menus;
mod drawing;
pub mod for_you;
mod list_actions;
mod navigation;
mod not_saved;
mod rows;
mod screens;
mod scrub;
mod search;
mod search_flow;
mod selects;
mod settings_help;
mod shelves;
pub mod skin;
mod sleep_page;
mod smart_ui;
pub use sleep_page::SLEEP;
pub mod photos;
mod storage_use;
mod text;
pub mod theme;
pub mod time_zone;
mod titles;
mod ui_state;
mod up_next;
mod views_books;
mod views_buttons;
mod views_coverflow;
mod views_library;
mod views_playing;
mod views_playlists;
mod views_queue;
mod views_quick;
mod views_radio;
mod views_search;
mod views_settings;
mod views_storage;
mod views_system;
pub mod views_videos;
mod visual;
mod visual_patterns;
mod visualizer;
pub use visualizer::visualizer_names;
pub mod voice_memos;
pub mod whats_new;

use reborn_core::{
    platform::{ChargingState, LowBattery, UsbTransfer, WifiProblem},
    Action, AppModel, AudioOutput, CodecPreference, ConfirmAction, Modal, NavigationFrame,
    PlatformTask, RadioRequest, RadioScan, RepeatMode, Screen, ShuffleMode, Track, WrapAround,
};
use reborn_graphics::Quad;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

pub use boot::{
    black_frame, boot_failure_screen, boot_label_frame, boot_mark_frame, boot_screen,
    boot_transition, closing_label, failure_line_y, failure_reason_y, shutdown_frame,
    shutdown_plan, with_overlay, BootFailure, BootPhase, ShutdownPlan, BAR_FILL, BAR_H, BAR_TRACK,
    BAR_W, BAR_X, BAR_Y, BOOT_FADE_FRAMES, BOOT_FAILURES, BOOT_FAILURE_LABELS, BOOT_FAILURE_TOKENS,
    BOOT_FINAL_LABEL, BOOT_PHASES, FAILURE_LINE_PITCH, LABEL_Y, SAVING_LABEL,
};
pub use components::art_key;
pub use reborn_core::Effect;

/// Count the semantic focus markers emitted by the presentation layer. The
/// marker is metadata only; the native renderer ignores it, while preview and
/// state tests use it to enforce the one-focus invariant.
pub fn focus_target_count(quads: &[Quad]) -> usize {
    quads.iter().filter(|quad| quad.focus_target).count()
}

/// Library size stamp and the artist, album and song counts for it.
type CountsCache = Option<(LibraryStamp, ListedArtists, [usize; 6])>;
/// Which artists are listed: `Settings::artists_list`, `compilation_artists`.
type ListedArtists = (reborn_core::ArtistsList, bool);
/// Library identity and its files by kind per source (Storage).
type KindsCache = Option<(
    LibraryStamp,
    std::collections::HashMap<String, storage_use::Kinds>,
)>;
/// Library identity, album filter key and its detail line.
type DetailCache = Option<(LibraryStamp, String, AlbumTotal)>;
/// A group menu's song count: (library, group key, songs).
type GroupCount = Option<(LibraryStamp, String, usize)>;
/// Songs and milliseconds per (album artist, album), for a library.
type AlbumTotals = Option<(LibraryStamp, HashMap<(String, String), AlbumTotal>)>;
/// The same of one genre's songs only, for a library and genre.
type GenreTotals = Option<(LibraryStamp, String, HashMap<(String, String), AlbumTotal>)>;
/// Library stamp and whether it holds a book and a film on the player.
type ShelvesCache = Option<(LibraryStamp, reborn_core::home::Shelves)>;
/// Library stamp, the playing song's id and source, and its library index.
type PlayingIndex = Option<(LibraryStamp, i64, String, Option<usize>)>;

/// One album's songs, length and year (the earliest of its songs'; 0 unknown), counted once.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AlbumTotal {
    pub songs: usize,
    pub ms: u64,
    pub year: u16,
    /// How many of the songs an app keeps here.
    pub from_apps: usize,
}

impl AlbumTotal {
    /// `t` is one of the album's songs.
    fn count(&mut self, t: &Track) {
        self.songs += 1;
        self.ms += t.duration_ms;
        self.year = earliest_year(self.year, t.year);
        self.from_apps += usize::from(t.app().is_some());
    }
    /// Every song is one an app keeps here.
    pub(crate) fn is_from_apps(self) -> bool {
        self.songs > 0 && self.from_apps == self.songs
    }
}

/// The earlier of two years, 0 meaning unknown.
pub(crate) fn earliest_year(a: u16, b: u16) -> u16 {
    match (a, b) {
        (0, y) | (y, 0) => y,
        (a, b) => a.min(b),
    }
}

/// How a settings-style row presents its value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowKind {
    /// A value or nothing at the right.
    #[default]
    Plain,
    /// An on/off switch.
    Toggle(bool),
    /// A choice in a picker; the current one carries a check mark.
    Check(bool),
    /// Opens another page.
    Chevron,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub key: String,
    pub secondary: String,
    pub enabled: bool,
    pub kind: RowKind,
    /// Index of the library track whose cover represents this row.
    pub art: Option<usize>,
    /// How far a book, an episode or a film was heard or seen, in thousandths.
    pub progress: Option<u16>,
}

impl Item {
    pub fn new(label: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            key: key.into(),
            secondary: String::new(),
            enabled: true,
            kind: RowKind::Plain,
            art: None,
            progress: None,
        }
    }

    pub fn with_secondary(mut self, secondary: impl Into<String>) -> Self {
        self.secondary = secondary.into();
        self
    }

    pub fn with_kind(mut self, kind: RowKind) -> Self {
        self.kind = kind;
        self
    }
}

/// Select Songs (Beta 8.33): the list it was started on and the row keys
/// chosen there (songs `track:`, Up Next entries `queue:`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub screen: Screen,
    pub filter: String,
    pub keys: Vec<String>,
}

/// Connection progress of the joined network, in user terms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WifiStatus {
    #[default]
    Disconnected,
    Connecting(String),
    GettingAddress(String),
    Connected(String),
    NoInternet(String),
}
impl WifiStatus {
    pub fn network(&self) -> Option<&str> {
        match self {
            Self::Disconnected => None,
            Self::Connecting(n)
            | Self::GettingAddress(n)
            | Self::Connected(n)
            | Self::NoInternet(n) => Some(n),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkView {
    pub ssid: String,
    /// 0–3 signal bars.
    pub bars: u8,
    pub security: reborn_core::platform::NetworkSecurity,
    pub saved_id: Option<u32>,
    pub visible: bool,
}

/// How the owner's last join went (Y2Reborn #20: tried before it is saved).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiJoinOutcome {
    Checking,
    Joined,
    WrongPassword,
    NotFound,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiJoin {
    pub attempt: u64,
    pub ssid: String,
    pub outcome: WifiJoinOutcome,
    pub unsaved: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiView {
    pub available: bool,
    pub powered: bool,
    pub scan: RadioScan,
    pub status: WifiStatus,
    pub problem: Option<WifiProblem>,
    /// The saved network the problem belongs to (its password failed).
    pub problem_network: Option<String>,
    pub join: Option<WifiJoin>,
    /// Joined network first, then saved, then others; already de-duplicated.
    pub networks: Vec<NetworkView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothDeviceView {
    pub path: String,
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub bonded: bool,
    pub connected: bool,
    pub audio_ready: bool,
    /// Actually negotiated codec, never the preference.
    pub codec: Option<String>,
    /// A Connect waiting for another Bluetooth operation to finish.
    pub connecting: bool,
    /// Connects by itself when it comes back (Y2Reborn #78: off for a TV that is always on).
    pub auto_connect: bool,
}

impl BluetoothDeviceView {
    fn saved_pairing(&self) -> bool {
        self.paired && self.bonded
    }
    fn usable_audio(&self) -> bool {
        self.saved_pairing() && self.connected && self.audio_ready
    }
    fn operation(&self) -> &'static str {
        if !self.saved_pairing() {
            "pair"
        } else if self.connected {
            "disconnect"
        } else {
            "connect"
        }
    }
    /// Its state, and whether it is the one that gets the sound.
    fn description_with(&self, output: &AudioOutput) -> String {
        match self.description() {
            text if !self.usable_audio() => text,
            text if output.is_on(&self.address) => format!("{text} · Plays here"),
            text => format!("{text} · No sound"),
        }
    }
    /// The device's state in the list: Connected, Paired or Not paired (UI
    /// v4); its codec is on Sound > Output.
    fn description(&self) -> String {
        if !self.saved_pairing() {
            if self.connected {
                "Finishing pairing…".into()
            } else {
                "Not paired".into()
            }
        } else if self.usable_audio() {
            "Connected".into()
        } else if self.connected {
            "Connecting audio…".into()
        } else if self.connecting {
            "Connecting…".into()
        } else {
            "Paired".into()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothView {
    pub available: bool,
    pub powered: bool,
    pub scan: RadioScan,
    pub devices: Vec<BluetoothDeviceView>,
    /// Policy-enabled codecs the connected peer can use; empty hides the row.
    pub codec_choices: Vec<CodecPreference>,
    /// SBC quality is useful even when SBC is the peer's only usable codec.
    pub sbc_quality_available: bool,
    pub problem: Option<String>,
    /// The name other devices list the player by; none hides its rows (#217).
    pub name: Option<String>,
}

/// Settings > Last.fm as the player knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastFmView {
    /// This build carries the app's Last.fm key.
    pub available: bool,
    /// Last.fm answers questions of this key: suggestions and the import can work.
    pub reads: bool,
    /// The account plays go to.
    pub user: Option<String>,
    /// Plays waiting to be sent.
    pub waiting: usize,
    /// A sign-in in progress: the address its QR code holds, and the code.
    pub approval: Option<String>,
    pub code: Option<qr::Code>,
    /// A request is running (sign-in step or sending).
    pub busy: bool,
}

/// FM radio as the Radio screens show it. Hidden without a tuner and when the listener switched it
/// off (hold Select on it in Radio).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FmView {
    #[default]
    Hidden,
    /// The tuner's two files from the owner's system.img are missing.
    NeedsFirmware,
    /// Tuner ready, no search yet.
    NotScanned,
    Scanning {
        progress: u8,
    },
    Ready {
        stations: usize,
    },
}

/// The filter of `Screen::SettingsLibrary` that is the Wi-Fi Share page.
pub const SHARE: &str = "share";
/// The filter of `Screen::SettingsDisplay` that is the Battery Saver picker.
pub const BATTERY_SAVER: &str = "battery_saver";

/// Settings → Music & Storage → Wi-Fi Share as the player knows it: empty while it is not running.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareView {
    /// What a browser opens (`http://192.168.1.23`), and the code it asks for.
    pub address: String,
    pub code: String,
    /// Files received since sharing started, and whether one is arriving now.
    pub received: u64,
    pub busy: bool,
    pub error: Option<String>,
}

/// The filter of `Screen::Wifi` that is the Tailscale page.
pub const TAILNET: &str = "tailnet";
/// Its row in Settings, below Wi-Fi.
pub const TAILNET_ROW: usize = 2;

/// Where the owner lets the player into their network. Whoever has it could answer for them, so
/// it prints as nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct SignInAddress(pub String);
impl std::fmt::Debug for SignInAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("SignInAddress")
    }
}

/// Settings → Tailscale; `Hidden` where the platform does not offer it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TailnetView {
    #[default]
    Hidden,
    Off,
    /// Asked for, not answered yet.
    Working(reborn_core::TailnetRequest),
    NoWifi,
    Starting,
    /// Without the address while it is fetched.
    SignIn(Option<SignInAddress>),
    Approval,
    Online {
        name: String,
        address: String,
        /// Minutes until it switches itself off.
        left: Option<i64>,
    },
    /// Signed out here; the network could not be told.
    LeftUntold,
    /// The platform's word for it.
    Failed(String),
}

/// The filter of `Screen::SettingsLibrary` that is the Sync Music page.
pub const SYNC: &str = "sync";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncStep {
    Checking,
    /// Songs already on the card, with the computer's.
    Comparing {
        done: u64,
        of: u64,
    },
    Copying {
        done: u64,
        of: u64,
        bytes: u64,
    },
    /// With photos the computer may be busy for a while before the first comes.
    Finishing {
        photos: bool,
    },
    Photos {
        done: u64,
        of: u64,
    },
    Cancelling,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncDone {
    pub added: u64,
    pub removed: u64,
    /// Files changed on the card, and songs that played: both left as they were.
    pub kept: u64,
    pub deferred: u64,
    pub stale: bool,
    pub scanning: bool,
    /// The star ratings were wanted and did not go through.
    pub stars_failed: bool,
    /// More star ratings came than could be read.
    pub stars_cut: bool,
    /// Added and removed.
    pub photos: (u64, u64),
    pub photos_failed: bool,
}

/// Settings → Library → Sync Music; `Hidden` where the sync program is not installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncView {
    #[default]
    Hidden,
    Ready {
        last: Option<String>,
    },
    Working(SyncStep),
    ManyRemovals {
        count: u64,
        of: u64,
    },
    NewCard,
    Done(SyncDone),
    /// The program's word, or `no_wifi`, `no_clock`, `no_card`; needed and free bytes.
    Failed {
        why: String,
        numbers: [u64; 2],
    },
}

/// The filter of `Screen::Radio` that shows the internet stations' menu below Radio's two kinds.
pub const RADIO_INTERNET: &str = "Internet Radio";

/// Internet radio lists as the player last received them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RadioView {
    /// Title of the station list on screen.
    pub title: String,
    pub stations: Vec<reborn_core::RadioStation>,
    /// Countries or genres of the directory.
    pub categories: Vec<RadioCategory>,
    pub genres: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// `RadioStation::key` of every favorite.
    pub favorites: Vec<String>,
    /// Wi-Fi is online: the directory and stations are reachable.
    pub online: bool,
    /// Repeats the last list request ("Try Again").
    pub last_request: Option<reborn_core::RadioRequest>,
    /// The station playing now (Radio's On Air card, Now Playing).
    pub now: Option<reborn_core::RadioStation>,
    /// The song the station announces: (title, artist), artist possibly empty.
    pub song: Option<(String, String)>,
    /// The station whose details Station Info shows.
    pub info: Option<reborn_core::RadioStation>,
    /// The list starts with this many stations ranked by popularity (the
    /// directory's order); the rest follow A to Z.
    pub ranked: usize,
    /// The player's own tuner.
    pub fm: FmView,
}
impl RadioView {
    /// A list kept in the given order (FM stations by frequency).
    pub fn set_stations_in_order(&mut self, stations: Vec<reborn_core::RadioStation>) {
        self.stations = stations;
        self.ranked = 0;
    }
    pub fn is_favorite(&self, station: &reborn_core::RadioStation) -> bool {
        self.favorites.iter().any(|k| k == station.key())
    }
    /// A station list, A to Z by name (case, accents and "The" aside).
    pub fn set_stations(&mut self, mut stations: Vec<reborn_core::RadioStation>) {
        sort_stations(&mut stations);
        self.stations = stations;
        self.ranked = 0;
    }
    /// A list in the directory's popularity order: its first `top` stay on
    /// top, ranked, and every other station follows A to Z.
    pub fn set_stations_ranked(
        &mut self,
        mut stations: Vec<reborn_core::RadioStation>,
        top: usize,
    ) {
        let top = top.min(stations.len());
        let mut rest = stations.split_off(top);
        sort_stations(&mut rest);
        stations.extend(rest);
        self.stations = stations;
        self.ranked = top;
    }
    /// Countries or genres, A to Z; genre names capitalised ("Hip Hop").
    pub fn set_categories(&mut self, mut categories: Vec<RadioCategory>) {
        if self.genres {
            for c in &mut categories {
                c.name = reborn_core::capitalise(&c.name);
            }
        }
        categories.sort_by_cached_key(|c| {
            reborn_core::sort::sort_key(&c.name, reborn_core::sort::SortAs::Title)
        });
        self.categories = categories;
    }
    /// The station announces "Artist - Title" (most do); split it.
    pub fn set_song(&mut self, line: Option<&str>) {
        self.song = line.map(|line| match line.split_once(" - ") {
            Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
                (title.trim().to_owned(), artist.trim().to_owned())
            }
            _ => (line.trim().to_owned(), String::new()),
        });
    }
}

/// Stations A to Z by name, as library lists sort.
pub fn sort_stations(stations: &mut [reborn_core::RadioStation]) {
    stations.sort_by_cached_key(|s| {
        reborn_core::sort::sort_key(&s.name, reborn_core::sort::SortAs::Title)
    });
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RadioCategory {
    pub id: String,
    pub name: String,
    pub stations: u32,
}

/// Presentation-owned transient state. Playback, queue, navigation, settings,
/// and screen state remain authoritative in `AppModel`; services are reached
/// only through the typed `Effect` returned by `action`.
#[derive(Default)]
pub struct Ui {
    pub lyrics: lyrics::View,
    /// Reborn Light: Reborn's own look in light colours (Y2Linux #112, `light`).
    pub light: bool,
    pub whats_new: whats_new::View,
    pub memos: voice_memos::Memos,
    pub notice: String,
    pub notice_until: Option<Instant>,
    pub sound_offer: Option<ui_state::SoundOffer>,
    pub wifi: WifiView,
    pub bluetooth: BluetoothView,
    pub radio: RadioView,
    pub lastfm: LastFmView,
    pub share: ShareView,
    pub sync: SyncView,
    pub podcasts: podcasts::PodcastsView,
    pub tailnet: TailnetView,
    /// Read while Battery > Sleep is open.
    pub power_history: Option<reborn_core::platform::PowerHistory>,
    /// What would keep the player awake with the screen off (the power record's key).
    pub kept_awake_by: Option<&'static str>,
    pub pairing: Option<String>,
    pub pairing_focus: usize,
    /// The Brightness card follows the wheel until Select or Back.
    pub(crate) adjusting_brightness: bool,
    /// Every button but Power is locked (Quick Menu > Lock). Never saved: a start unlocks.
    pub locked: bool,
    /// Until when the lock screen is up.
    pub lock_page: Option<Instant>,
    /// The lock screen came up in the dark, which returns after it.
    pub lock_glance: bool,
    pub clocks: clocks::Clocks,
    /// The buttons that are down, and whether the lock took their press.
    pub(crate) lock_presses: HashMap<reborn_core::PhysicalControl, bool>,
    /// The Fast Scrolling card that follows the wheel until Select or Back.
    pub(crate) adjusting_fast: Option<fast_scrolling::Slider>,
    /// Draft audiobook playback speed (in percent, 50..=200) while `Modal::BookSpeed` is open.
    pub(crate) speed_draft: Option<u16>,
    /// The song `Modal::Rating` is about.
    pub(crate) rating: Option<Track>,
    /// The own smart playlist whose name is typed.
    pub(crate) smart_named: Option<String>,
    /// A Home place carried in Customize > Home Menu (Y2Reborn #53).
    pub(crate) home_moving: Option<reorder::Carry>,
    /// The full-screen keyboard, while it is open.
    pub keyboard: Option<keyboard::Keyboard>,
    /// The network and password of the join being checked, in memory only:
    /// a wrong password reopens the keyboard with it, to fix one letter.
    wifi_typed: Option<selects::TypedJoin>,
    /// The last join outcome already said.
    wifi_join_seen: u64,
    /// Playlist files as read, and what the Playlist screens are doing.
    pub playlists: playlists_ui::PlaylistsView,
    /// Which library song each playlist entry names.
    playlist_index: RefCell<playlist_index::Index>,
    playlist_rows_cache: RefCell<Option<(playlists_ui::RowsKey, Vec<Item>)>>,
    playlist_facts: RefCell<
        std::collections::HashMap<
            std::path::PathBuf,
            (playlists_ui::FactsKey, std::rc::Rc<playlists_ui::Facts>),
        >,
    >,
    /// The last station search, offered again when reopened (a library
    /// search starts empty, #44).
    radio_query: String,
    catalog: std::cell::RefCell<catalog::Catalog>,
    /// Accent colour taken from the current cover (0 = the default accent).
    pub accent: u32,
    /// The volume line is shown until this moment.
    pub volume_until: Option<Instant>,
    /// The last volume change came from the wheel, not the volume buttons (skins' `volume_wheel`,
    /// Y2Reborn #143).
    pub volume_wheel: bool,
    /// Now Playing's seek screen while it shows (`scrub`).
    scrub: Option<scrub::Scrub>,
    /// The skin's last frame showed something that moves all the time, so the next one differs.
    pub(crate) skin_animated: std::cell::Cell<bool>,
    pub(crate) skin_visual: std::cell::Cell<bool>,
    pub(crate) rest: skin::rest::Rest,
    /// A title slid in the last frame (`titles`).
    pub(crate) title_slides: std::cell::Cell<bool>,
    /// When a sprite sheet of the skin's last frame shows its next picture (Y2Reborn #141).
    pub(crate) skin_next_picture: std::cell::Cell<Option<Instant>>,
    /// The playing position last read and when: a skin's spinning cover turns smoothly between
    /// the position updates (`spin`, Y2Linux #170).
    pub(crate) spin_clock: std::cell::Cell<Option<(u64, Instant)>>,
    /// When the Power button reached the turn-off hold.
    pub power_hold: Option<Instant>,
    /// Fast list scrolling shows the current letter until this moment.
    pub fast_scroll_until: Option<Instant>,
    /// The last letter jump and its direction (forward): letters keep `LETTER_PACE` apart.
    pub(crate) letter_step_at: Option<(Instant, bool)>,
    /// The last wheel or arrow step in a list, even one held at its end: a
    /// long list wraps around only after the wheel rested there (`WRAP_REST`).
    last_step: Option<Instant>,
    /// The library's audiobooks, kept until the library changes.
    books: RefCell<Option<views_books::BookCache>>,
    /// The settings row a "more about" page explains (hold Select on it; Settings v2), for its
    /// Restore Default. Not saved: a restored session shows the text without the button.
    pub(crate) more_about: Option<String>,
    /// Customize > Buttons: the draft, the trial after Save, a refused save's reason.
    buttons: buttons_page::ButtonsUi,
    /// The file the question "Delete this file?" is about.
    pub(crate) delete_target: Option<std::path::PathBuf>,
    /// The rows of a page of Audiobooks, Podcasts or Videos, kept until the library, a book's progress, the chapters known or the
    /// playing book change (Y2Reborn #27: rebuilt several times a frame they made the list crawl).
    shelf_rows: RefCell<Option<shelves::RowsCache>>,
    /// The open book page's chapters.
    book_page: RefCell<views_books::PageCache>,
    /// The playing film's picture and subtitle, as the app last uploaded them.
    pub video: views_videos::VideoPicture,
    pub photos: photos::Photos,
    /// A film's title and time line show until this moment (a button was pressed).
    video_controls_until: Option<Instant>,
    /// A film's pictures are arriving: the screen is drawn at the panel's rate.
    pub film_running: bool,
    /// Taps on the version row; the service menu opens after a deliberate run.
    version_taps: u8,
    resident: HashSet<u64>,
    /// Thumbnails found to have no cover: a skin's `no_cover` picture stands in for them
    /// (Y2Reborn #289), where a cover still loading keeps the calm placeholder.
    covers_missing: HashSet<u64>,
    /// Those of them that a scan may have found a cover for: looked for again as they are shown.
    covers_doubted: HashSet<u64>,
    wanted: RefCell<Vec<(u64, usize)>>,
    /// Station logos the last frame wanted: thumbnail key and logo address.
    wanted_logos: RefCell<Vec<(u64, String)>>,
    icons: RefCell<std::collections::HashSet<u64>>,
    wanted_icons: RefCell<Vec<(u64, std::path::PathBuf)>>,
    /// The app that is opening (`app_drawer`).
    launch: Option<app_drawer::Launch>,
    /// The skin in use when Skins was opened (`pages::theme`).
    gallery_lead: Option<String>,
    /// The small picture of each skin that came with Reborn; the large one lies beside it.
    pub skin_pictures: std::collections::BTreeMap<String, std::path::PathBuf>,
    /// The app being moved in the drawer.
    app_moving: Option<reorder::Carry>,
    counts: RefCell<CountsCache>,
    /// How many album artists there are, where they differ from the artists.
    pub(crate) album_artists: std::cell::Cell<Option<usize>>,
    /// Whether the library holds a book and a film, looked for once per library: Home asks on
    /// every frame while the playing wave moves, and finding out reads every song of a library
    /// with neither.
    shelves: std::cell::Cell<ShelvesCache>,
    /// The songs whose covers Home shows as recently added (`Ui::recent_covers`).
    recent_covers: RefCell<Option<(LibraryStamp, Vec<usize>)>>,
    /// The playing song's library index, looked for once per song and library: Now Playing
    /// asks on every frame (its heart, a skin's `favorite`, the rows of its menu).
    playing_index: RefCell<PlayingIndex>,
    storage_use: RefCell<KindsCache>,
    /// A dialog the player raises by itself (Bluetooth failure, low battery).
    pub alert: Option<Alert>,
    alert_focus: usize,
    /// The device a pair/connect request is waiting on: path, name, operation, start.
    bt_busy: Option<(String, String, String, Instant)>,
    usb_state: Option<UsbTransfer>,
    /// A computer connected (#28): the runtime owes one haptic tick.
    connect_tick: bool,
    /// The one-step update is running (Beta 7.1): download, check and the
    /// restart to install follow each other on one screen that cannot be
    /// left; Cancel stops it while it downloads.
    pub update_run: bool,
    /// The update is installed: the platform restarts the player now.
    pub update_restarting: bool,
    /// UI motion (Beta 7.2): gliding focus, scrolling, screen slides,
    /// sheets, the Now Playing wave. The player turns it on; previews and
    /// tests draw still, exact frames.
    pub ui_motion: bool,
    motion: motion::Motion,
    /// The screen last drawn (screen, filter, depth) and its frame, for
    /// the slide to the next screen.
    seen: RefCell<Option<Seen>>,
    slide: RefCell<Option<Slide>>,
    /// Where the frame being drawn put what Home and Now Playing share (`morph`).
    parts: RefCell<morph::Parts>,
    /// The search's keys folding away into its page (Beta 8.32): when it
    /// began, and the keys as they were.
    folding: RefCell<Option<(Instant, keyboard::Keyboard)>>,
    /// Up Next's history rows and library lookups (Beta 8.33).
    up_next_cache: RefCell<up_next::Cache>,
    /// The Up Next entry being moved with the wheel.
    queue_moving: std::cell::Cell<Option<reborn_core::QueueEntryId>>,
    /// Up Next's focused row and its key as last seen: the focus follows
    /// that song when the rows move under it.
    up_next_focus: RefCell<Option<(usize, String)>>,
    /// The music's loudness as heard now (the player measures it) and the
    /// smoothed levels the wave last showed, when.
    heard: Option<Levels>,
    shown_levels: RefCell<Option<(Levels, Instant)>>,
    pub(crate) visual: RefCell<visual::Visual>,
    pub(crate) fire: RefCell<visual_patterns::Fire>,
    /// A settings page's first row shown, as last drawn (its own window:
    /// the rows fit under its text differ from page to page).
    group_scroll: RefCell<Option<(Screen, String, usize)>>,
    /// Select Songs: the rows chosen on one list.
    pub selection: Option<Selection>,
    /// The playing position as last reported, and when: Now Playing moves
    /// on between reports.
    position_seen: std::cell::Cell<Option<(u64, Instant)>>,
    /// The song and the play state Now Playing last showed: a change fades
    /// the new song in and pulses the button (Beta 7.2).
    np_seen: std::cell::Cell<Option<(i64, bool)>>,
    battery_acked: u8,
    /// The battery percentage last seen: once the critical alert is dismissed, each step down
    /// shows "Battery low" briefly instead of a banner that never leaves (Y2Reborn #238).
    battery_seen: Option<u8>,
    /// Work that shows a spinner runs (a scan, a Bluetooth request, a download).
    spinning: bool,
    /// The frame last drawn shows a spinner: it asked `spin_phase` or `download_fill`. While
    /// `spinning`, only such a frame asks for the next; Home or a list on screen during a scan
    /// is no longer drawn again about 29 times a second.
    spinner_drawn: std::cell::Cell<bool>,
    /// The update's download or check is on screen (Beta 7.6): its bar,
    /// sweep and count run at the panel's full frame rate, like motion.
    download_shown: bool,
    /// Freeze spinners at this phase (previews and tests).
    pub spin_fixed: Option<f32>,
    /// The update download bar as drawn: fill, step (check), last frame.
    download_bar: std::cell::Cell<(f32, bool, Option<Instant>)>,
    /// Freeze the clock at this instant, unix seconds (previews and tests).
    pub clock_fixed: Option<i64>,
    /// The status-bar clock as last drawn; a new minute redraws.
    clock_shown: Option<String>,
    /// The clock and date texts for (zone, minute): the zone's rule is looked
    /// up and the texts made once a minute, not on every pass of the main loop.
    clock_cache: RefCell<Option<(String, i64, Option<time_zone::Clock>)>>,
    /// The time zone picker's rows for (zone, minute): several hundred
    /// zones parsed and sorted once, not on every frame.
    zone_rows: RefCell<Option<(String, i64, Vec<Item>)>>,
    /// The date and time being set by hand (Settings > Display > Date & Time).
    date_draft: Option<reborn_core::clock::Local>,
    /// Cover Flow's scroll position and the cover's flight to the album page.
    flow: RefCell<flow::Flow>,
    transition: std::cell::Cell<Option<flow::Transition>>,
    /// The covers around the one last shown in the middle, and the turned one's songs as drawn.
    around: RefCell<cover_turn::Around>,
    turned_card: RefCell<Vec<Quad>>,
    /// Freeze Cover Flow motion at its target (previews and tests).
    pub motion_fixed: bool,
    /// The cover now in the collection-art texture (full resolution).
    pub collection_art: std::cell::Cell<Option<u64>>,
    /// The centre cover the last frame wants at full resolution.
    cover_request: std::cell::Cell<Option<(u64, usize)>>,
    /// The last album detail line.
    detail: RefCell<DetailCache>,
    /// Every album's songs and length, counted once per library: Cover
    /// Flow names each album it passes (Beta 8.39).
    album_totals: RefCell<AlbumTotals>,
    /// A genre's albums counted with that genre's songs (#50), once per library and genre: its
    /// grid and Cover Flow name each album they pass, and counted alone each took a pass over the
    /// library.
    genre_totals: RefCell<GenreTotals>,
    /// The song count a group's menu shows, for (library, group).
    group_count: RefCell<GroupCount>,
    /// How far `prewarm` got, for which library.
    prewarmed: std::cell::Cell<(Option<LibraryStamp>, usize)>,
    /// The skin in use; `None` is Reborn's own look.
    pub skin: Option<std::rc::Rc<skin::Skin>>,
    /// Installed skins, as last scanned for the picker.
    pub themes: Vec<skin::SkinInfo>,
    /// The skin store's list and the skins on the player (docs/SKIN-STORE.md).
    pub store: reborn_core::skin_store::SkinStore,
    pub app_store: reborn_core::apps::AppStore,
    /// Headphone profile files, as last scanned for the profile list.
    pub eq_profiles: Vec<reborn_core::eq::ProfileFile>,
}

/// A dialog the player raises by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alert {
    /// A Bluetooth pair/connect request failed.
    BluetoothFailed {
        path: String,
        name: String,
        operation: String,
    },
    /// The battery crossed a warning level.
    BatteryLow,
    /// The wheel's click and the haptics, offered once on Home.
    Feel,
    /// This start found Internal Storage full or read-only.
    NotSaved {
        read_only: bool,
    },
    /// The timer ended after this long.
    TimerOver {
        length: String,
    },
    /// An alarm rings; `last`: no more snoozing.
    AlarmRings {
        time: String,
        last: bool,
    },
    AlarmMissed {
        time: String,
    },
}

pub(crate) const FEEL_TITLE: &str = "Feel the Buttons?";
pub(crate) const FEEL_BODY: &str =
    "A soft tick for each step of the wheel while no music plays, and \
     a light buzz for each button. Settings > Buttons & Wheel changes them, and can add ticks \
     over music.";

/// Library lists at least this long may use cadence-based wheel acceleration.
const ACCELERATED_LIST_MINIMUM: usize = 40;
/// A list longer than this that reaches an end stops there; one more step
/// after the wheel rested this long continues at the other end, so a fast
/// spin through a long library never flies past its end.
const WRAP_REST: Duration = Duration::from_millis(350);
/// Volume change per wheel detent on Now Playing.
const WHEEL_VOLUME_STEP: i8 = 2;
/// Taps on the version row that open the service menu.
const VERSION_TAPS: u8 = 7;
/// How long the volume line stays, and how long it takes to fade at the end.
const VOLUME_LINE: Duration = Duration::from_millis(1300);
/// How long a film's title and time line stay after a button.
const VIDEO_CONTROLS: Duration = Duration::from_secs(3);
const VOLUME_FADE: Duration = Duration::from_millis(300);
/// The Power hold: it starts when the input layer reports the long press and
/// fills the ring over this long; releasing before the end cancels it.
pub const POWER_HOLD: Duration = Duration::from_millis(1200);

impl Ui {}

/// The screen last drawn: screen, filter, history depth, its frame and parts.
type Seen = (Screen, String, usize, Vec<Quad>, morph::Parts);

/// A screen slide in progress: the frame being left and the direction.
struct Slide {
    started: Instant,
    push: bool,
    old: Vec<Quad>,
    /// Between Home and Now Playing the shared elements travel instead.
    morph: Option<Morph>,
}

/// The parts of the frame being left, and which way.
struct Morph {
    old: morph::Parts,
    to_playing: bool,
}

/// How long a screen slide takes.
const SLIDE_S: f32 = 0.2;
/// How long the search's keys take to fold away.
const FOLD_S: f32 = 0.18;

/// The lists of Music that are another list's screen with a filter.
fn shelf(key: &str) -> Option<(Screen, &str)> {
    match key {
        COMPOSERS => Some((Screen::Artists, key)),
        COMPILATIONS => Some((Screen::Albums, key)),
        clocks::STOPWATCH | clocks::TIMER | alarms::LIST => Some((Screen::DateTime, key)),
        _ => None,
    }
}
fn route(key: &str) -> Option<Screen> {
    Some(match key {
        "music" => Screen::Music,
        "now_playing" => Screen::NowPlaying,
        "queue" => Screen::Queue,
        "settings" => Screen::Settings,
        "albums" => Screen::Albums,
        "artists" => Screen::Artists,
        "genres" => Screen::Genres,
        "tracks" => Screen::Tracks,
        "folders" => Screen::Folders,
        "wifi" => Screen::Wifi,
        "bluetooth" => Screen::Bluetooth,
        "pc_transfer" => Screen::PcTransfer,
        "audio" => Screen::SettingsAudio,
        "equalizer" => Screen::Equalizer,
        "playback" => Screen::SettingsPlayback,
        "crossfade" => Screen::Crossfade,
        "balance" => Screen::Balance,
        "screen_timeout" => Screen::ScreenTimeout,
        "output_page" => Screen::Output,
        "hp_level" => Screen::HeadphoneLevel,
        "dac_filter" => Screen::DacFilter,
        "theme" => Screen::Theme,
        "library" => Screen::SettingsLibrary,
        "display" => Screen::SettingsDisplay,
        "customize" => Screen::Customize,
        "audiobooks" => Screen::Audiobooks,
        "videos" => Screen::Videos,
        "home_menu" => Screen::HomeMenu,
        "system" => Screen::SettingsSystem,
        "battery" => Screen::Battery,
        "sleep" => Screen::Sleep,
        "storage" => Screen::Storage,
        "update" => Screen::Update,
        "about" => Screen::About,
        "maintenance" => Screen::Maintenance,
        "diagnostics" => Screen::Diagnostics,
        "radio" => Screen::Radio,
        "voice_memos" => Screen::VoiceMemos,
        "lastfm" => Screen::LastFm,
        "error_reports" => Screen::ErrorReports,
        _ => return None,
    })
}

/// Shared by the check before download and the install error.
pub const UPDATE_CHARGE_HINT: &str = "Connect a charger or charge to at least 50%";

/// The platform installs with the charger connected or at least half a
/// battery (`update.battery_gate`); asked before the download, not after it.
pub(crate) fn update_charge_ok(m: &AppModel) -> bool {
    let b = &m.platform.battery;
    matches!(b.charging, ChargingState::Charging | ChargingState::Full)
        || b.percent.is_some_and(|p| p >= 50)
}

/// The running download can still be stopped: nothing changed on the player.
pub(crate) fn update_cancellable(m: &AppModel) -> bool {
    m.platform.busy.is_some_and(PlatformTask::is_update_stage)
        && !m.platform.download.as_ref().is_some_and(|l| l.verifying)
}

fn platform_task(name: &str) -> PlatformTask {
    use PlatformTask::*;
    match name {
        "health" => Health,
        "update_check" => UpdateCheck,
        "update_stage" => UpdateStage(None),
        "update_apply" => UpdateApply,
        "update_cancel" => UpdateCancel,
        "update_rollback" => UpdateRollback,
        "export" => Export,
        "diagnostics_export" => DiagnosticsExport,
        "sleep" => SleepRequest,
        "storage_benchmark" => StorageBenchmark,
        "library_benchmark" => LibraryBenchmark,
        "network" => NetworkCheck,
        "internal_setup" => InternalStorageSetup,
        "sd_repair" => SdRepair,
        _ => Refresh,
    }
}

fn confirm_action(name: &str) -> Option<ConfirmAction> {
    Some(match name {
        "reboot" => ConfirmAction::Reboot,
        "power_off" => ConfirmAction::PowerOff,
        "rebuild_library" => ConfirmAction::RebuildLibrary,
        "reset_settings" => ConfirmAction::ResetSettings,
        "forget_wifi" => ConfirmAction::ForgetAllWifi,
        "forget_bluetooth" => ConfirmAction::ForgetAllBluetooth,
        "tailnet_sign_out" => ConfirmAction::SignOutTailnet,
        "clear_cache" => ConfirmAction::ClearCache,
        "clear_history" => ConfirmAction::ClearHistory,
        "update_apply" | "update_cancel" | "update_rollback" | "storage_benchmark"
        | "library_benchmark" | "internal_setup" | "sd_repair" => {
            ConfirmAction::Platform(platform_task(name))
        }
        "report_new_id" => ConfirmAction::Platform(PlatformTask::ReportNewId),
        _ => return None,
    })
}

/// Red (cannot be undone): everything except platform checks; erasing the old
/// storage and repairing the SD card (it may shorten damaged files) are red.
pub(crate) fn confirm_is_danger(action: ConfirmAction) -> bool {
    !matches!(action, ConfirmAction::Platform(task)
        if !matches!(task, PlatformTask::InternalStorageSetup
            | PlatformTask::SdRepair | PlatformTask::UpdateSource(_)
            | PlatformTask::UpdateStageAccepted(_)))
        && action != ConfirmAction::KeepButtons
}

fn confirm_label(action: ConfirmAction) -> &'static str {
    match action {
        ConfirmAction::ClearQueue => "Clear",
        ConfirmAction::RebuildLibrary => "Rebuild",
        ConfirmAction::ForgetBluetooth | ConfirmAction::ForgetWifi => "Forget",
        ConfirmAction::ForgetAllWifi => "Forget All",
        ConfirmAction::SignOutTailnet => "Sign Out",
        ConfirmAction::ForgetAllBluetooth => "Remove All",
        ConfirmAction::ResetSettings => "Reset",
        ConfirmAction::ClearCache | ConfirmAction::ClearHistory => "Clear",
        ConfirmAction::DeletePlaylist | ConfirmAction::DeleteFile => "Delete",
        ConfirmAction::ClearPlaylist => "Clear",
        ConfirmAction::PowerOff => "Power Off",
        ConfirmAction::Reboot => "Restart",
        ConfirmAction::Platform(PlatformTask::UpdateApply) => "Restart and Install",
        ConfirmAction::Platform(PlatformTask::UpdateCancel) => "Cancel Update",
        ConfirmAction::Platform(PlatformTask::UpdateRollback) => "Restore",
        ConfirmAction::Platform(PlatformTask::UpdateSource(_)) => "Change",
        ConfirmAction::Platform(PlatformTask::UpdateDaily(_)) => "Turn On",
        ConfirmAction::Platform(PlatformTask::UpdateStage(_)) => "Try Again",
        ConfirmAction::Platform(PlatformTask::UpdateStageAccepted(_)) => "Update Without Them",
        ConfirmAction::Platform(PlatformTask::InternalStorageSetup) => "Erase and Set Up",
        ConfirmAction::Platform(PlatformTask::SdRepair) => "Repair Card",
        ConfirmAction::Platform(PlatformTask::ReportNewId) => "Create ID",
        ConfirmAction::ReportsQuestion => "Send Reports",
        ConfirmAction::LoudVolume => "Raise Volume",
        ConfirmAction::KeepButtons => "Keep",
        ConfirmAction::Platform(_) => "Run",
    }
}

fn confirm_copy(action: ConfirmAction) -> (&'static str, &'static str) {
    match action {
        ConfirmAction::DeleteFile => (
            "Delete this file?",
            "will be permanently deleted from this player.",
        ),
        ConfirmAction::DeletePlaylist => (
            "Delete this playlist?",
            "This deletes the playlist file. Your songs stay on the player.",
        ),
        ConfirmAction::ClearPlaylist => (
            "Clear this playlist?",
            "This removes all songs from the playlist. You keep the empty playlist and your \
                 music files.",
        ),
        ConfirmAction::ClearQueue => (
            "Clear upcoming songs?",
            "The current song will keep playing. This removes everything after it from the queue.",
        ),
        ConfirmAction::RebuildLibrary => (
            "Rebuild the music library?",
            "The player will scan all your music again. You can keep browsing during the \
                 scan. Your files won't change.",
        ),
        ConfirmAction::ForgetBluetooth => (
            "Forget this device?",
            "You'll need to pair this device again to reconnect.",
        ),
        ConfirmAction::ForgetWifi => (
            "Forget this network?",
            "This removes the saved Wi-Fi password from the player.",
        ),
        ConfirmAction::ForgetAllWifi => (
            "Forget all Wi-Fi networks?",
            "This removes all saved networks and their passwords.",
        ),
        ConfirmAction::SignOutTailnet => (
            "Sign Out of Tailscale?",
            "The player leaves your network. To come back, it must be signed in again.",
        ),
        ConfirmAction::ForgetAllBluetooth => (
            "Forget all Bluetooth devices?",
            "You'll need to pair each device again.",
        ),
        ConfirmAction::ResetSettings => (
            "Reset Reborn settings?",
            "This restores playback, sound and display defaults. Your music, queue and paired \
                 devices stay.",
        ),
        ConfirmAction::ClearCache => (
            "Clear artwork and lyrics?",
            "This removes saved copies of covers and lyrics found online. They'll load again \
                 when you need them. Your music won't change.",
        ),
        ConfirmAction::ClearHistory => (
            "Clear your listening history?",
            "Your mixes, Most Played and Recently Played start over. Your music, playlists and \
                 Wishlist stay.",
        ),
        ConfirmAction::PowerOff => (
            "Turn off the player?",
            "The player will save your queue and \
             playback position.",
        ),
        ConfirmAction::Reboot => (
            "Restart the player?",
            "The player will save your queue and \
             playback position.",
        ),
        ConfirmAction::Platform(PlatformTask::UpdateApply) => (
            "Restart and install the update?",
            "Connect a charger or charge to at least 50%. The player will restart and install \
                 the update automatically.",
        ),
        ConfirmAction::Platform(PlatformTask::UpdateSource(_)) => (
            "Get Updates from Upstream?",
            "Nothing changes until you install one. After that, coming back needs a computer.",
        ),
        ConfirmAction::Platform(PlatformTask::UpdateCancel) => {
            ("Cancel this update?", "You'll keep the current version.")
        }
        ConfirmAction::Platform(PlatformTask::UpdateRollback) => (
            "Restore the previous version?",
            "The player will restart with the version you used before the last update.",
        ),
        ConfirmAction::Platform(PlatformTask::InternalStorageSetup) => (
            "Erase internal storage?",
            "All files on Old Storage will be erased. Copy them to a computer first. The \
                 player will restart with 5.4 GB for music.",
        ),
        ConfirmAction::Platform(PlatformTask::SdRepair) => (
            "Repair the SD card?",
            "Repair may shorten or remove damaged files. Other files stay on the card. Keep \
                 the player charging or above 30% during repair.",
        ),
        ConfirmAction::Platform(PlatformTask::ReportNewId) => (
            "Create a new install ID?",
            "Future reports won't be linked to earlier reports through this ID.",
        ),
        ConfirmAction::ReportsQuestion => (
            "Send error reports?",
            "Send logs over Wi-Fi if an error occurs. Music, names and accounts are excluded. \
                 Change this in Settings › System › Error Reports.",
        ),
        ConfirmAction::KeepButtons => (
            "Keep this button layout?",
            "Use the new controls to choose Keep within 15 seconds. Otherwise, the previous \
                 layout will return.",
        ),
        ConfirmAction::LoudVolume => (
            "Raise the volume?",
            "Listening at high volume for long periods can damage your hearing. This warning \
                 returns after 20 hours of loud listening.",
        ),
        ConfirmAction::Platform(_) => (
            "Run this check?",
            "The check uses separate temporary storage. It won't change your music.",
        ),
    }
}

pub(crate) fn next_repeat(mode: RepeatMode) -> RepeatMode {
    match mode {
        RepeatMode::Off => RepeatMode::All,
        RepeatMode::All => RepeatMode::Track,
        RepeatMode::Track => RepeatMode::Off,
    }
}

/// The letter a row of `screen` files under in A to Z order (the fast-scroll
/// overlay): "The Postal Service" is under P on Artists.
pub(crate) fn initial(label: &str, screen: Screen) -> char {
    use reborn_core::sort::{natural_key, sort_initial, sort_key, SortAs};
    let key = match screen {
        Screen::Artists => sort_key(label, SortAs::Artist),
        // Folders sort by the whole name, "The" included.
        Screen::Folders => natural_key(label),
        _ => sort_key(label, SortAs::Title),
    };
    sort_initial(&key)
}

/// The coverage-mask atlases the native renderer needs.
pub fn atlases() -> reborn_graphics::Atlases<'static> {
    reborn_graphics::Atlases {
        font_pages: [
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/fonts/reborn-regular.a8"
            )),
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/fonts/reborn-semibold.a8"
            )),
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/fonts/reborn-fallback.a8"
            )),
        ],
        masks: include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/icons/reborn-masks.a8"
        )),
        mask_size: maskdata::MASK_SIZE,
    }
}

pub(crate) fn track_title(t: &Track) -> &str {
    if t.is_video() && (t.title.is_empty() || t.title == t.filename) {
        // Most films have no title (the scan puts the file's name there); how the file ends says nothing to a viewer.
        t.filename
            .rsplit_once('.')
            .map_or(&t.filename, |(name, _)| name)
    } else if t.title.is_empty() {
        &t.filename
    } else {
        &t.title
    }
}
/// Who a song is by; for a film or an episode without that, the folder it lies in.
pub(crate) fn track_by(t: &Track) -> std::borrow::Cow<'_, str> {
    let folder = t.path.parent().and_then(|p| p.file_name());
    match folder {
        Some(folder) if (t.is_video() || t.podcast) && t.artist.is_empty() => {
            folder.to_string_lossy()
        }
        _ => names_or_unknown(&t.artist),
    }
}
fn display_or_unknown(value: &str) -> &str {
    if value.is_empty() {
        "Unknown"
    } else {
        value
    }
}
pub use reborn_core::{Levels, Spectrum};

/// Customize > Cover Flow is on: Albums and the lists of audiobooks show their covers in
/// a row (8.36; Albums only before).
pub(crate) fn cover_flow(m: &AppModel) -> bool {
    m.settings.album_view == reborn_core::AlbumView::CoverFlow
        && (m.screen != Screen::Audiobooks || shelves::has_covers(m))
}
/// An artist tag as shown: names joined by ";" read with commas (#40).
fn names_or_unknown(value: &str) -> std::borrow::Cow<'_, str> {
    if value.is_empty() {
        "Unknown".into()
    } else {
        reborn_core::joined_names(value)
    }
}
/// Identifies one published library: a new scan publishes a new list, so
/// caches built from the songs (search, playlists, catalog) start again.
/// A folder's name; a storage's root by what it is ("SD Card", not "sd").
pub(crate) fn folder_name(m: &AppModel, folder: &str) -> String {
    let path = std::path::Path::new(folder);
    match m.sources.iter().find(|s| s.root == path).map(|s| &s.kind) {
        Some(reborn_core::MediaSource::Internal) => "Internal Storage".into(),
        Some(reborn_core::MediaSource::SdCard(_)) => "SD Card".into(),
        None => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Folders".into()),
    }
}
pub(crate) fn library_stamp(tracks: &[Track]) -> LibraryStamp {
    let replaced = LIBRARY_REPLACED.get();
    (tracks.as_ptr() as usize, tracks.len(), replaced)
}
/// The library's address, length, and how often it was replaced: a new list may get an old address.
pub(crate) type LibraryStamp = (usize, usize, u64);
std::thread_local! {
    static LIBRARY_REPLACED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
/// Puts a newly read library in place, on the thread that draws. Rows kept for the old one go.
pub fn replace_library(kept: &mut Vec<Track>, tracks: Vec<Track>) {
    *kept = tracks;
    LIBRARY_REPLACED.set(LIBRARY_REPLACED.get() + 1);
}
/// A music track (never an audiobook part) shown under `filter`.
fn track_matches(track: &Track, filter: &str) -> bool {
    if !track.is_music() {
        return false;
    }
    let filter = match artist_genre(filter) {
        Some(genre) if !in_genre(track, genre) => return false,
        Some(_) => filter
            .split_once(IN_GENRE)
            .map_or(filter, |(names, _)| names),
        None => filter,
    };
    if let Some(value) = filter.strip_prefix("artist:") {
        // One of its artists (#38); the whole tag still matches, as a page
        // saved before the split restores it.
        return track.artist == value
            || (track.artist.contains(value) && track.artists().contains(&value));
    }
    if let Some(value) = filter.strip_prefix("albumartist:") {
        // One of its album artists (Y2Reborn #300), or the whole tag of a page saved before.
        return track.album_artist == value || track.album_artists().contains(&value);
    }
    if part_name(filter).is_some() {
        return in_part(track, filter);
    }
    if filter == COMPILATIONS {
        return track.compilation;
    }
    if filter.starts_with("album:") {
        return match album_parts(filter) {
            Some((artist, album, part)) => {
                track.album_artist == artist
                    && track.album == album
                    && part.is_none_or(|p| in_part(track, p))
            }
            None => filter.strip_prefix("album:") == Some(track.album.as_str()),
        };
    }
    if let Some(value) = filter.strip_prefix("folder:") {
        return track
            .path
            .parent()
            .is_some_and(|parent| parent.starts_with(value));
    }
    true
}
/// The Artists screen's composers and the Albums screen's compilations, as filters: an older
/// Reborn refuses a session on a screen it does not know.
pub(crate) const COMPOSERS: &str = "composers";
pub(crate) const COMPILATIONS: &str = "compilations";
/// What a part of the library, "genre:GENRE" or "composer:NAME", is called.
pub(crate) fn part_name(filter: &str) -> Option<&str> {
    filter
        .strip_prefix("genre:")
        .map(genre_label)
        .or_else(|| filter.strip_prefix("composer:"))
}
/// Whether the song is in such a part.
pub(crate) fn in_part(track: &Track, part: &str) -> bool {
    match part.strip_prefix("composer:") {
        Some(name) => track.composer.contains(name) && track.composers().contains(&name),
        None => part
            .strip_prefix("genre:")
            .is_some_and(|genre| in_genre(track, genre)),
    }
}
/// One of the song's genres (#40), or its whole tag as before the split.
fn in_genre(track: &Track, value: &str) -> bool {
    track.genre == value || (track.genre.contains(value) && track.genres().contains(&value))
}
/// The album artist a song is listed under when Artists shows album artists
/// (Customize > Artists): its album artist, else its first artist.
pub(crate) fn album_artist_of(track: &Track) -> &str {
    if track.album_artist.is_empty() {
        track.artists()[0]
    } else {
        &track.album_artist
    }
}
/// An album filter: "album:ARTIST\u{1f}ALBUM", and opened from a genre or a composer that part
/// ("\u{1f}genre:GENRE") after it (only its songs, #50).
pub(crate) fn album_parts(filter: &str) -> Option<(&str, &str, Option<&str>)> {
    let mut parts = filter.strip_prefix("album:")?.splitn(3, '\u{1f}');
    let artist = parts.next()?;
    let album = parts.next()?;
    let part = parts.next().filter(|p| part_name(p).is_some());
    Some((artist, album, part))
}
/// The artist an Artist page shows, from its filter ("artist:NAME", opened from a genre
/// "\u{1f}genre:GENRE" after it, as an album's).
pub(crate) fn artist_of_filter(filter: &str) -> Option<&str> {
    let name = filter
        .strip_prefix("artist:")
        .or_else(|| filter.strip_prefix("albumartist:"))?;
    Some(name.split_once(IN_GENRE).map_or(name, |(name, _)| name))
}
/// The genre an artist's page was opened from: it shows that genre's albums only.
pub(crate) fn artist_genre(filter: &str) -> Option<&str> {
    artist_of_filter(filter)?;
    filter.split_once(IN_GENRE).map(|(_, genre)| genre)
}
const IN_GENRE: &str = "\u{1f}genre:";
pub(crate) fn genre_label(genre: &str) -> &str {
    if genre.is_empty() {
        "No Genre"
    } else {
        genre
    }
}
/// What Up Next calls a collection played from the screen showing it.
/// The page on screen as the origin of what it plays (#25, #60).
pub(crate) fn page_origin(m: &AppModel) -> Option<reborn_core::QueueOrigin> {
    Some(reborn_core::QueueOrigin {
        screen: m.screen,
        filter: m.navigation.filter.clone(),
    })
}
pub(crate) fn source_label(m: &AppModel) -> String {
    let filter = &m.navigation.filter;
    match m.screen {
        Screen::Album => album_parts(filter)
            .map(|(_, album, _)| display_or_unknown(album).to_owned())
            .unwrap_or_else(|| "Album".into()),
        Screen::Artist => artist_of_filter(filter)
            .map(|artist| display_or_unknown(artist).to_owned())
            .unwrap_or_else(|| "Artist".into()),
        Screen::Search => format!("Search “{}”", catalog::search_parts(filter).0.trim()),
        Screen::Tracks => part_name(filter)
            .map(str::to_owned)
            .or_else(|| smart_ui::title(m, filter))
            .unwrap_or_else(|| screens::screen_title(m)),
        _ => screens::screen_title(m),
    }
}
fn album_filter(track: &Track) -> String {
    format!("album:{}\u{1f}{}", track.album_artist, track.album)
}
/// The page of a track's (first) artist.
fn artist_filter(track: &Track) -> String {
    format!("artist:{}", track.artists()[0])
}
/// The sleep timer for Now Playing's menu: "Off", "23 min", "End of Chapter".
pub(crate) fn sleep_label(m: &AppModel, book: bool) -> String {
    match m.sleep_timer {
        None => "Off".into(),
        Some(t) => match (t.choice, t.until) {
            (reborn_core::SleepChoice::EndOfItem, _) if book => "End of Chapter".into(),
            (reborn_core::SleepChoice::EndOfItem, _) => "End of Song".into(),
            (reborn_core::SleepChoice::EndOfQueue, _) if book => "End of Book".into(),
            (reborn_core::SleepChoice::EndOfQueue, _) => "End of Queue".into(),
            (_, Some(_)) => minutes_label(sleep_minutes_left(m).unwrap_or(1)),
            _ => "Off".into(),
        },
    }
}

/// A sleep timer choice as the picker names it: "45 min", "1 h 15 min".
pub(crate) fn sleep_choice_label(choice: reborn_core::SleepChoice, book: bool) -> String {
    match choice {
        reborn_core::SleepChoice::Off => "Off".into(),
        reborn_core::SleepChoice::EndOfItem if book => "End of Chapter".into(),
        reborn_core::SleepChoice::EndOfItem => "End of Song".into(),
        reborn_core::SleepChoice::EndOfQueue if book => "End of Book".into(),
        reborn_core::SleepChoice::EndOfQueue => "End of Queue".into(),
        reborn_core::SleepChoice::Minutes(n) => minutes_label(u64::from(n)),
    }
}

/// Minutes as a sleep timer says them: "45 min", "2 h", "1 h 59 min".
pub(crate) fn minutes_label(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The minutes a timed sleep has left, at least 1; none for the end of an item.
pub(crate) fn sleep_minutes_left(m: &AppModel) -> Option<u64> {
    let until = m.sleep_timer?.until?;
    Some(
        until
            .saturating_duration_since(Instant::now())
            .as_secs()
            .div_ceil(60)
            .max(1),
    )
}

/// "1.25", "2", "0.75": a speed without trailing zeros.
pub(crate) fn speed_label(speed: f32) -> String {
    let s = format!("{speed:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub(crate) fn repeat_label(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "Off",
        RepeatMode::Track => "One",
        RepeatMode::All => "All",
    }
}
fn crossfade_label(ms: u32) -> String {
    if ms == 0 {
        "Off".into()
    } else {
        format!("{} sec", ms / 1000)
    }
}
pub(crate) fn timeout_label(seconds: u32) -> String {
    match seconds {
        0 => "Never".into(),
        s if s < 60 => format!("{s} sec"),
        60 => "1 min".into(),
        s => format!("{} min", s / 60),
    }
}

#[cfg(test)]
#[path = "../../../app/reborn/tests/common/cpu_time.rs"]
mod cpu_time;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod lock_page_tests;
#[cfg(test)]
mod monkey_tests;
#[cfg(test)]
mod shelf_tests;
#[cfg(test)]
mod tests;
