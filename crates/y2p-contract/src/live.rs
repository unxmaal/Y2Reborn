//! Live states the player waits for: `/run/y2-live/<name>.json`, written only when they changed.
// SPDX-License-Identifier: MIT
use serde::{Deserialize, Serialize};

/// The name of [`MusicOwner`]'s file.
pub const MUSIC_OWNER: &str = "music-owner";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MusicOwnerState {
    /// The songs are being given to the player; one may not be readable yet.
    Running,
    Ready,
    /// It ended, but not everything could be done.
    Incomplete,
}

/// How far the music belongs to the player's user. No file: no repair has begun.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicOwner {
    pub state: MusicOwnerState,
    /// When this repair began, in seconds since the start of the system.
    pub boottime_s: f64,
    /// Owners changed by all repairs so far; `Running` has the number from before it. One that was
    /// cut off counts as one more, since what it changed is not known.
    pub changed: u64,
}
