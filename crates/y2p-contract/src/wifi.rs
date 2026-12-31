//! What Reborn may ask of `wpa_supplicant`, as one fixed list: Reborn sends a [`Request`] to
//! [`SOCKET`], and a root daemon writes the command. The sender is not trusted: whoever may write
//! to the supplicant's own sockets can make a root process open files of its choice.
// SPDX-License-Identifier: MIT
use crate::request::no_fields;
use serde::de::{value::MapAccessDeserializer, Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, time::Duration};

/// Where the platform listens.
pub const SOCKET: &str = "/run/y2/wifi.sock";
/// The longest request in bytes, with its newline. Answers may be longer.
pub const MAX_REQUEST: usize = 4096;
/// The most networks there may be.
pub const MAX_NETWORKS: usize = 128;

/// The name of a network: 1 to 32 bytes of any value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<u8>")]
pub struct Name(Vec<u8>);

impl TryFrom<Vec<u8>> for Name {
    type Error = &'static str;

    fn try_from(name: Vec<u8>) -> Result<Name, Self::Error> {
        if !(1..=32).contains(&name.len()) {
            return Err("a name is 1 to 32 bytes");
        }
        Ok(Name(name))
    }
}

/// The password of a network: 8 to 63 bytes without control characters. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Password(String);

impl TryFrom<String> for Password {
    type Error = &'static str;

    fn try_from(password: String) -> Result<Password, Self::Error> {
        if !(8..=63).contains(&password.len()) || password.chars().any(char::is_control) {
            return Err("a password is 8 to 63 bytes without control characters");
        }
        Ok(Password(password))
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Password(..)")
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
    Ping,
    #[serde(deserialize_with = "no_fields")]
    Status,
    #[serde(deserialize_with = "no_fields")]
    Scan,
    /// A scan after which the results hold nothing older: without it what is gone stays for the
    /// kernel's 30 s.
    #[serde(deserialize_with = "no_fields")]
    ScanAfresh,
    #[serde(deserialize_with = "no_fields")]
    ScanResults,
    #[serde(deserialize_with = "no_fields")]
    ListNetworks,
    NetworkName {
        id: u32,
    },
    #[serde(deserialize_with = "no_fields")]
    AddNetwork,
    SetName {
        id: u32,
        name: Name,
    },
    SetHidden {
        id: u32,
    },
    SetOpen {
        id: u32,
    },
    SetPassword {
        id: u32,
        password: Password,
    },
    Select {
        id: u32,
    },
    Remove {
        id: u32,
    },
    #[serde(deserialize_with = "no_fields")]
    EnableAll,
    #[serde(deserialize_with = "no_fields")]
    Disconnect,
    #[serde(deserialize_with = "no_fields")]
    Save,
    #[serde(deserialize_with = "no_fields")]
    Watch,
}

impl Serialize for Request {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        Request::serialize(self, to)
    }
}

impl<'de> Deserialize<'de> for Request {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Request, D::Error> {
        // The same visitor as in request.rs, `Deserialize for Request`: a map only.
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
        // serde's own text would repeat what it was sent, a password too.
        from.deserialize_map(Object)
            .map_err(|_| D::Error::custom("not a request on the list"))
    }
}

impl Request {
    /// What the supplicant is sent, one after the other.
    pub fn commands(&self) -> Vec<String> {
        let set = |id: &u32, what: &str| format!("SET_NETWORK {id} {what}");
        match self {
            Request::Ping => vec!["PING".into()],
            Request::Status => vec!["STATUS".into()],
            Request::Scan => vec!["SCAN".into()],
            Request::ScanAfresh => vec!["SCAN only_new=1".into()],
            Request::ScanResults => vec!["SCAN_RESULTS".into()],
            Request::ListNetworks => vec!["LIST_NETWORKS".into()],
            Request::NetworkName { id } => vec![format!("GET_NETWORK {id} ssid")],
            Request::AddNetwork => vec!["ADD_NETWORK".into()],
            Request::SetName { id, name } => {
                let hex: String = name.0.iter().map(|byte| format!("{byte:02x}")).collect();
                vec![set(id, &format!("ssid {hex}"))]
            }
            Request::SetHidden { id } => vec![set(id, "scan_ssid 1")],
            Request::SetOpen { id } => vec![set(id, "key_mgmt NONE")],
            // The supplicant reads up to the last quote and knows no escapes.
            Request::SetPassword { id, password } => vec![
                set(id, &format!("psk \"{}\"", password.0)),
                set(id, "key_mgmt WPA-PSK"),
            ],
            Request::Select { id } => vec![format!("SELECT_NETWORK {id}")],
            Request::Remove { id } => vec![format!("REMOVE_NETWORK {id}")],
            Request::EnableAll => vec!["ENABLE_NETWORK all".into()],
            Request::Disconnect => vec!["DISCONNECT".into()],
            // With a settings file that was empty at the start, saving is off.
            Request::Save => vec!["SET update_config 1".into(), "SAVE_CONFIG".into()],
            Request::Watch => vec!["ATTACH".into()],
        }
    }

    /// How long the answer to each command may take.
    pub fn limit(&self) -> Duration {
        Duration::from_secs(match self {
            // A status may wait for the driver's statistics, which take 2.1 s.
            Request::Ping | Request::Status => 3,
            _ => 2,
        })
    }
}

/// The answer to a request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub ok: bool,
    /// What the supplicant said, unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Why there is no text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What a connection carries after the answer to [`Request::Watch`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub event: String,
}

#[cfg(test)]
#[path = "wifi_tests.rs"]
mod wifi_tests;
