//! The music's spectrum and waveform as heard now, for a skin's `visual` element.

pub const BANDS: usize = 19;
pub const POINTS: usize = 76;

/// `bands` from bass to highs, each 0 (quiet) to 1 (loud); `wave` the newest samples, -1 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spectrum {
    pub bands: [f32; BANDS],
    pub wave: [f32; POINTS],
}

impl Default for Spectrum {
    fn default() -> Self {
        Self {
            bands: [0.; BANDS],
            wave: [0.; POINTS],
        }
    }
}
