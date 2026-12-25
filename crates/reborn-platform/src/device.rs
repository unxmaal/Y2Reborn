//! The hardware the player runs on, by the names Y2Linux's kernel gives it.

pub(crate) struct Device {
    pub(crate) fm: Fm,
    pub(crate) jack: Jack,
}

pub(crate) struct Fm {
    /// The tuner's sysfs directory.
    pub(crate) tuner: &'static str,
    /// Where the kernel loads the tuner's firmware from, and the files it needs there.
    pub(crate) firmware: &'static str,
    pub(crate) firmware_files: [&'static str; 2],
    /// The tuner's ALSA capture, as /proc/asound/pcm names it.
    pub(crate) capture: &'static str,
}

pub(crate) struct Jack {
    /// The input device that reports SW_HEADPHONE_INSERT.
    pub(crate) input: &'static str,
    /// End of the detector chip's I2C device name; its bus is 0 or 1, by probe order.
    pub(crate) detector: &'static str,
    /// The kernel's poll state, below the detector's device.
    pub(crate) state: &'static str,
}

const Y2: Device = Device {
    fm: Fm {
        tuner: "/sys/devices/platform/18070000.connectivity/fm",
        firmware: "/lib/firmware/mediatek/mt6582",
        firmware_files: ["mt6627_fm_v1_patch.bin", "mt6627_fm_v1_coeff.bin"],
        capture: "Y2 FM Capture",
    },
    jack: Jack {
        input: "Y2Audio Headphone",
        detector: "-0030",
        state: "y2_hp/jack",
    },
};

pub(crate) const DEVICE: Device = Y2;
