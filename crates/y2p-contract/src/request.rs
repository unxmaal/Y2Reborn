//! What Reborn may ask the platform to do, as one fixed list: Reborn sends a [`Request`]
//! to [`SOCKET`], and a root daemon runs its command line. The sender is not trusted: a command
//! line is made of fixed words and integers only, and anything not on the list is refused.
// SPDX-License-Identifier: MIT
use crate::sleep::AwakeReason;
use serde::de::{value::MapAccessDeserializer, IntoDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, time::Duration};

/// Where the platform listens.
pub const SOCKET: &str = "/run/y2/request.sock";
/// The longest request in bytes.
pub const MAX_REQUEST: usize = 1024;

/// Whose releases updates come from: the ids of the shipped channel's sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateFrom {
    Fork,
    Upstream,
}

impl UpdateFrom {
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateFrom::Fork => "fork",
            UpdateFrom::Upstream => "upstream",
        }
    }
}

/// The switch of the daily check: `on` is refused until `yes` (on, and agreed to) was sent once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateDaily {
    On,
    Yes,
    Off,
}

/// Where a report is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveTo {
    Internal,
    Sd,
}

impl SaveTo {
    fn as_str(self) -> &'static str {
        match self {
            SaveTo::Internal => "internal",
            SaveTo::Sd => "sd",
        }
    }
}

/// What the owner says went wrong, a label on the report that is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTopic {
    Sound,
    Display,
    Battery,
    Bluetooth,
    Wifi,
    Crash,
    Other,
}

impl ReportTopic {
    fn as_str(self) -> &'static str {
        match self {
            ReportTopic::Sound => "sound",
            ReportTopic::Display => "display",
            ReportTopic::Battery => "battery",
            ReportTopic::Bluetooth => "bluetooth",
            ReportTopic::Wifi => "wifi",
            ReportTopic::Crash => "crash",
            ReportTopic::Other => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LdacQuality {
    Mobile,
    Standard,
    High,
}

impl LdacQuality {
    fn as_str(self) -> &'static str {
        match self {
            LdacQuality::Mobile => "mobile",
            LdacQuality::Standard => "standard",
            LdacQuality::High => "high",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AacQuality {
    Standard,
    High,
}

impl AacQuality {
    fn as_str(self) -> &'static str {
        match self {
            AacQuality::Standard => "standard",
            AacQuality::High => "high",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnOff {
    On,
    Off,
}

impl OnOff {
    fn as_str(self) -> &'static str {
        match self {
            OnOff::On => "on",
            OnOff::Off => "off",
        }
    }
}

/// One codec setting and its new value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodecSetting {
    #[serde(deserialize_with = "word")]
    LdacQuality(LdacQuality),
    #[serde(deserialize_with = "word")]
    AacQuality(AacQuality),
    #[serde(deserialize_with = "word")]
    SbcAbr(OnOff),
    #[serde(deserialize_with = "word")]
    AacAbr(OnOff),
    #[serde(deserialize_with = "word")]
    LdacAbr(OnOff),
}

impl CodecSetting {
    fn option(self) -> [&'static str; 2] {
        match self {
            CodecSetting::LdacQuality(value) => ["--ldac-quality", value.as_str()],
            CodecSetting::AacQuality(value) => ["--aac-quality", value.as_str()],
            CodecSetting::SbcAbr(value) => ["--sbc-abr", value.as_str()],
            CodecSetting::AacAbr(value) => ["--aac-abr", value.as_str()],
            CodecSetting::LdacAbr(value) => ["--ldac-abr", value.as_str()],
        }
    }
}

/// The name of an audio output: at most 32 printable ASCII characters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Output(String);

impl TryFrom<String> for Output {
    type Error = &'static str;

    fn try_from(name: String) -> Result<Output, Self::Error> {
        if name.len() > 32 || !name.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err("an output is at most 32 printable ASCII characters");
        }
        Ok(Output(name))
    }
}

/// Read by the `Deserialize` below, which closes what the derive leaves open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "snake_case",
    deny_unknown_fields,
    remote = "Self"
)]
pub enum Request {
    #[serde(deserialize_with = "no_fields")]
    Status,
    #[serde(deserialize_with = "no_fields")]
    StatusWifi,
    #[serde(deserialize_with = "no_fields")]
    Capabilities,
    #[serde(deserialize_with = "no_fields")]
    Health,
    #[serde(deserialize_with = "no_fields")]
    ReportStatus,
    #[serde(deserialize_with = "no_fields")]
    ReportNewId,
    #[serde(deserialize_with = "no_fields")]
    ReportEnable,
    #[serde(deserialize_with = "no_fields")]
    ReportDisable,
    ReportWeekly {
        on: bool,
    },
    ReportSend {
        #[serde(
            default,
            deserialize_with = "maybe_word",
            skip_serializing_if = "Option::is_none"
        )]
        topic: Option<ReportTopic>,
    },
    ReportSave {
        #[serde(deserialize_with = "word")]
        to: SaveTo,
    },
    #[serde(deserialize_with = "no_fields")]
    UpdateCheck,
    UpdateStage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sequence: Option<i64>,
        /// The owner was shown what the release has not (`Download::loses`) and wants it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        accept_loss: bool,
    },
    #[serde(deserialize_with = "no_fields")]
    UpdateApply,
    #[serde(deserialize_with = "no_fields")]
    UpdateCancel,
    #[serde(deserialize_with = "no_fields")]
    UpdateRollback,
    UpdateSource {
        #[serde(deserialize_with = "word")]
        from: UpdateFrom,
    },
    UpdateDaily {
        #[serde(deserialize_with = "word")]
        set: UpdateDaily,
    },
    #[serde(deserialize_with = "no_fields")]
    ExportState,
    #[serde(deserialize_with = "no_fields")]
    ExportDiagnostics,
    Codec {
        setting: CodecSetting,
    },
    #[serde(deserialize_with = "no_fields")]
    Sleep,
    #[serde(deserialize_with = "no_fields")]
    InternalMediaSetup,
    #[serde(deserialize_with = "no_fields")]
    MediaRepair,
    MediaWrite {
        release: bool,
    },
    UsbSdDisk {
        on: bool,
    },
    #[serde(deserialize_with = "no_fields")]
    BenchStorage,
    #[serde(deserialize_with = "no_fields")]
    BenchLibrary,
    TimeSet {
        epoch: i64,
    },
    /// The clock chip wakes the player after so many seconds; 0 clears it.
    RtcAlarm {
        seconds: i64,
    },
    #[serde(deserialize_with = "no_fields")]
    TailnetStatus,
    /// Until it is switched off, or for so many minutes.
    TailnetOn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minutes: Option<i64>,
    },
    #[serde(deserialize_with = "no_fields")]
    TailnetOff,
    #[serde(deserialize_with = "no_fields")]
    TailnetLogin,
    #[serde(deserialize_with = "no_fields")]
    TailnetLogout,
    Awake {
        #[serde(deserialize_with = "word")]
        reason: AwakeReason,
        output: Output,
    },
    #[serde(deserialize_with = "no_fields")]
    Ready,
    #[serde(deserialize_with = "no_fields")]
    StopDownload,
}

impl Serialize for Request {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        Request::serialize(self, to)
    }
}

impl<'de> Deserialize<'de> for Request {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Request, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = Request;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a request object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Request, A::Error> {
                Request::deserialize(MapAccessDeserializer::new(map))
            }
        }
        // A map only: the derive also takes `["time_set", 5]`.
        from.deserialize_map(Object)
    }
}

/// A request without fields: serde would ignore any it is sent with.
pub(crate) fn no_fields<'de, D: Deserializer<'de>>(from: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Nothing {}
    Nothing::deserialize(from).map(|Nothing {}| ())
}

/// A word of a closed list, as a string only: serde would also take `{"sd": null}`.
fn word<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(from)?.into_deserializer())
}

/// The same where the word may be left out; `null` is not a word.
fn maybe_word<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    from: D,
) -> Result<Option<T>, D::Error> {
    word(from).map(Some)
}

impl Request {
    /// The arguments for `y2-platform`; none for what the daemon does itself.
    pub fn command(&self) -> Option<Vec<String>> {
        let number;
        let words: &[&str] = match self {
            Request::Status => &["status", "--reborn", "--pss"],
            Request::StatusWifi => &["status", "wifi"],
            Request::Capabilities => &["capabilities"],
            Request::Health => &["health"],
            Request::ReportStatus => &["report", "status"],
            Request::ReportNewId => &["report", "new-id"],
            Request::ReportEnable => &["report", "enable"],
            Request::ReportDisable => &["report", "disable"],
            Request::ReportWeekly { on: true } => &["report", "weekly-on"],
            Request::ReportWeekly { on: false } => &["report", "weekly-off"],
            Request::ReportSend { topic: None } => &["report", "send"],
            Request::ReportSend { topic: Some(topic) } => {
                &["report", "send", "--topic", topic.as_str()]
            }
            Request::ReportSave { to } => &["report", "save", "--to", to.as_str()],
            Request::UpdateCheck => &["update", "check"],
            Request::UpdateStage {
                sequence: None,
                accept_loss,
            } => match accept_loss {
                true => &["update", "stage", "--accept-loss"],
                false => &["update", "stage"],
            },
            Request::UpdateStage {
                sequence: Some(n),
                accept_loss,
            } => {
                number = n.to_string();
                match accept_loss {
                    true => &["update", "stage", "--sequence", &number, "--accept-loss"],
                    false => &["update", "stage", "--sequence", &number],
                }
            }
            Request::UpdateApply => &["update", "apply"],
            Request::UpdateCancel => &["update", "cancel"],
            Request::UpdateRollback => &["update", "rollback"],
            Request::UpdateSource { from } => &["update", "source", "--source", from.as_str()],
            Request::UpdateDaily { set } => match set {
                UpdateDaily::On => &["update", "daily-on"],
                UpdateDaily::Yes => &["update", "daily-yes"],
                UpdateDaily::Off => &["update", "daily-off"],
            },
            Request::ExportState => &["export-state", "--include-database"],
            Request::ExportDiagnostics => &["export-diagnostics"],
            Request::Codec { setting } => {
                let [name, value] = setting.option();
                &["codec-settings", name, value]
            }
            Request::Sleep => &["sleep", "request"],
            Request::InternalMediaSetup => &["internal-media", "setup", "--confirm-shown"],
            Request::MediaRepair => &["media", "repair"],
            Request::MediaWrite { release: false } => {
                &["media", "write", "--holder", "reborn", "--seconds", "60"]
            }
            Request::MediaWrite { release: true } => &[
                "media",
                "write",
                "--holder",
                "reborn",
                "--seconds",
                "60",
                "--release",
            ],
            Request::UsbSdDisk { on: true } => &["usb-sd-disk", "on"],
            Request::UsbSdDisk { on: false } => &["usb-sd-disk", "off"],
            Request::BenchStorage => &[
                "bench-storage",
                "--volume",
                "/data",
                "--size-mib",
                "16",
                "--operations",
                "64",
                "--seconds",
                "60",
            ],
            Request::BenchLibrary => &["bench-library", "--volume", "/data", "--tracks", "1000"],
            Request::TimeSet { epoch } => {
                number = epoch.to_string();
                &["time-set", &number]
            }
            Request::RtcAlarm { seconds } => {
                number = seconds.to_string();
                &["rtc-alarm", &number]
            }
            Request::TailnetStatus => &["tailnet", "status"],
            Request::TailnetOn { minutes: None } => &["tailnet", "on"],
            Request::TailnetOn { minutes: Some(n) } => {
                number = n.to_string();
                &["tailnet", "on", "--minutes", &number]
            }
            Request::TailnetOff => &["tailnet", "off"],
            Request::TailnetLogin => &["tailnet", "login"],
            Request::TailnetLogout => &["tailnet", "logout"],
            Request::Awake { .. } | Request::Ready | Request::StopDownload => return None,
        };
        Some(words.iter().map(|word| word.to_string()).collect())
    }

    /// How long it may take.
    pub fn limit(&self) -> Duration {
        Duration::from_secs(match self {
            Request::Awake { .. } | Request::Ready | Request::StopDownload => 2,
            Request::Capabilities
            | Request::ReportStatus
            | Request::ReportNewId
            | Request::ReportWeekly { .. }
            | Request::Codec { .. }
            | Request::UsbSdDisk { .. }
            | Request::UpdateSource { .. }
            | Request::UpdateDaily { .. }
            | Request::TailnetStatus
            | Request::TimeSet { .. }
            | Request::RtcAlarm { .. } => 10,
            Request::MediaWrite { .. } => 15,
            // On: 5 s to start and 5 s to look. Off: 10 s for the programs to end, and a look.
            Request::TailnetOn { .. } | Request::TailnetOff => 20,
            // 12 s for the address or 10 s for the farewell, with the looks and the end around it.
            Request::TailnetLogin | Request::TailnetLogout => 35,
            Request::Status | Request::StatusWifi => 25,
            Request::Health | Request::ReportEnable | Request::ReportDisable | Request::Sleep => 30,
            Request::BenchStorage => 90,
            Request::UpdateCheck => 100,
            Request::ExportState | Request::ExportDiagnostics | Request::BenchLibrary => 120,
            // The platform's own 120 s to prepare, and 15 s before it for a rollback.
            Request::UpdateApply | Request::UpdateCancel => 130,
            Request::UpdateRollback => 150,
            Request::ReportSave { .. } => 180,
            Request::ReportSend { .. } => 240,
            Request::InternalMediaSetup => 300,
            // 1800 s for the repairer, 460 s around it and a margin: media_repair_limit_tests.rs.
            Request::MediaRepair => 2500,
            Request::UpdateStage { .. } => 14400,
        })
    }
}

/// The answer to a request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// The command's exit code, if it ran to its end.
    pub exit: Option<i32>,
    /// Why there is no result.
    pub failure: Option<String>,
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod request_tests;
