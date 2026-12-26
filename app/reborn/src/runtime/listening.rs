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
    /// A jack change still to act on: it waits while an output start is
    /// pending (a reconfiguration takes one change at a time).
    pub(crate) jack_pending: Option<bool>,
    /// Headphones in the jack, as the kernel last reported (#28 speaker);
    /// None until it has read the detector.
    pub(crate) headphones: Option<bool>,
    /// The player has the sound, or one guest; none yet.
    pub(crate) sound: reborn_platform::sound::Sound,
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
            jack_pending: None,
            headphones: None,
            sound: Default::default(),
        }
    }
}
