//! The hardware the player runs on, by the names Y2Linux's kernel gives it. What the platform names
//! itself is in `crate::hardware`.

pub(crate) struct Device {
    /// The FM tuner's ALSA capture, as /proc/asound/pcm names it.
    pub(crate) fm_capture: &'static str,
}

pub(crate) const DEVICE: Device = Device {
    fm_capture: "Y2 FM Capture",
};
