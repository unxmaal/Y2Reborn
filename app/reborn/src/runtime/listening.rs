//! What plays and where it is heard: the sound side's part of `Runtime`.
use crate::*;

pub(crate) struct Listening {
    pub(crate) playback: playback::Playback,
    pub(crate) bt_volume: BtVolume,
    pub(crate) pending_reconfiguration: Option<PendingReconfiguration>,
    pub(crate) action_depth: usize,
    pub(crate) action_before: Option<AppModel>,
    pub(crate) action_dirty_before: Option<DirtyState>,
    pub(crate) reconfiguration_attempted: bool,
    pub(crate) sink_release_started: bool,
    pub(crate) transition_generation: Option<u64>,
    pub(crate) active_transport_generation: Option<u64>,
    /// The gain-relevant sound settings of the last load: a load that plays
    /// louder than it (`dsp_rise_fades`) fades in.
    pub(crate) loaded_dsp: Option<LoadedDsp>,
    /// The wired output's plan for wheel clicks (#77), made at the first click.
    pub(crate) click_spec: Option<reborn_audio::SinkSpec>,
    pub(crate) playback_hints: reborn_platform::workload::Hints,
    /// The Bluetooth headphones just lost; they usually return (F51).
    pub(crate) lost_peer: Option<LostPeer>,
    /// The listener chose the output: no device takes it by connecting.
    pub(crate) output_by_hand: bool,
    /// A jack change still to act on: it waits while an output start is
    /// pending (a reconfiguration takes one change at a time).
    pub(crate) jack_pending: Option<bool>,
    /// Headphones in the jack, as the kernel last reported (#28 speaker);
    /// None until it has read the detector.
    pub(crate) headphones: Option<bool>,
    /// The player has the sound, or one guest; none yet.
    pub(crate) sound: reborn_platform::sound::Sound,
    /// The end of the timer, until its alert is closed.
    pub(crate) ring: Option<clocks::Ring>,
    pub(crate) tone_open: playback::tone::Open,
    pub(crate) alarm: alarms::Keeper,
    /// Paused in place since (the open pipeline is held, see `Playback::hold`).
    pub(crate) held_since: Option<Instant>,
    /// Playback restarts once at the model's song and place at this moment
    /// (and only when no start is in progress): seeking with held
    /// Previous/Next, skipping while a song is still starting.
    pub(crate) seek_until: Option<Instant>,
    /// First and latest step of the current held seek (`seek_step`).
    pub(crate) seek_run: Option<(Instant, Instant)>,
    /// The entry the player went on to by itself, and how many before it could not be opened.
    pub(crate) went_on_to: Option<(QueueEntryId, usize)>,
    /// When playback was last paused (a book rewinds after a long pause).
    pub(crate) paused_at: Option<Instant>,
    /// When the current pause with Bluetooth headphones connected began.
    pub(crate) headset_paused: Option<Instant>,
    pub(crate) progress: runtime::progress::Progress,
    /// Reads chapter marks of audiobook files in the background.
    pub(crate) chapter_reader: Option<books::ChapterReader>,
    /// Book files whose chapter marks were asked for (each once).
    pub(crate) chapters_asked: HashSet<PathBuf>,
    /// The audiobook shelf as last written to `state/books.json`.
    pub(crate) shelf_written: reborn_core::books::Shelf,
    /// How many places there were when none more could be forgotten.
    pub(crate) shelf_tried: usize,
    /// The sleep timer has lowered the playback volume.
    pub(crate) sleep_fading: bool,
    /// The sleep timer's minutes left as last drawn (they change on screen).
    pub(crate) sleep_minutes_shown: Option<u64>,
}

impl Listening {
    pub(crate) fn new(playback: playback::Playback) -> Self {
        Listening {
            playback,
            bt_volume: BtVolume::default(),
            pending_reconfiguration: None,
            action_depth: 0,
            action_before: None,
            action_dirty_before: None,
            reconfiguration_attempted: false,
            sink_release_started: false,
            transition_generation: None,
            active_transport_generation: None,
            loaded_dsp: None,
            click_spec: None,
            playback_hints: reborn_platform::workload::Hints::default(),
            lost_peer: None,
            output_by_hand: false,
            jack_pending: None,
            headphones: None,
            sound: Default::default(),
            ring: None,
            tone_open: playback::tone::alsa(),
            alarm: alarms::Keeper::default(),
            held_since: None,
            seek_until: None,
            seek_run: None,
            went_on_to: None,
            paused_at: None,
            headset_paused: None,
            progress: Default::default(),
            chapter_reader: None,
            chapters_asked: HashSet::new(),
            shelf_written: Default::default(),
            shelf_tried: 0,
            sleep_fading: false,
            sleep_minutes_shown: None,
        }
    }
}
