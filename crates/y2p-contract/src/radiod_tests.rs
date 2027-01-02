// SPDX-License-Identifier: MIT
use super::*;
use serde_json::json;

#[test]
fn a_rename_is_one_line_with_its_name() {
    let request = Request::DeviceName {
        name: "Kitchen Y2".into(),
    };
    let line = serde_json::to_value(&request).unwrap_or_default();
    assert_eq!(line, json!({"op": "device_name", "name": "Kitchen Y2"}));
    let back: Result<Request, _> = serde_json::from_value(line);
    assert_eq!(back.ok(), Some(request));
}

#[test]
fn a_state_without_the_name_still_reads() {
    // What a daemon from before the rename sends (and what one sends without an adapter).
    let mut written = serde_json::to_value(Bluetooth::default()).unwrap_or_default();
    assert!(written.get("name").is_none(), "no name, no key");
    written["name"] = json!("Kitchen Y2");
    let named: Result<Bluetooth, _> = serde_json::from_value(written);
    assert_eq!(
        named.ok().and_then(|b| b.name).as_deref(),
        Some("Kitchen Y2")
    );
}

#[test]
fn a_pairing_question_reads_with_and_without_its_newer_fields() {
    let older = json!({"device": "/d", "display": "Confirm 000001"});
    let pairing: Result<Pairing, _> = serde_json::from_value(older.clone());
    let pairing = pairing.unwrap_or_default();
    assert_eq!((pairing.question, pairing.without_code), (None, false));
    assert_eq!(serde_json::to_value(&pairing).ok(), Some(older));
    for (answer, line) in [
        (None, json!({"op": "confirm", "accept": true})),
        (
            Some(7),
            json!({"op": "confirm", "accept": true, "question": 7}),
        ),
    ] {
        let request = Request::Confirm {
            accept: true,
            question: answer,
        };
        assert_eq!(serde_json::to_value(&request).ok(), Some(line.clone()));
        assert_eq!(serde_json::from_value(line).ok(), Some(request));
    }
}

#[test]
fn a_device_with_any_name_is_one_line_and_reads_back() {
    let long = "\u{1f3b5}".repeat(62);
    for name in [
        "",
        " ",
        "Bob's \"5G\" \\ headphones",
        "two\nlines\r\n\t\0\u{1b}[2J",
        "\u{202e}right to left\u{2028}\u{85}",
        "\u{fffd}\u{fffd}",
        long.as_str(),
    ] {
        let mut state = State::default();
        state.bluetooth.devices.push(Device {
            name: name.into(),
            ..Device::default()
        });
        let sent = Message::State(Box::new(state));
        let line = serde_json::to_string(&sent).unwrap_or_default();
        assert!(!line.is_empty() && !line.contains(['\n', '\r']), "{line}");
        assert_eq!(serde_json::from_str::<Message>(&line).ok(), Some(sent));
    }
}

#[test]
fn a_line_cut_anywhere_never_reads_as_a_message() {
    for message in [
        Message::State(Box::default()),
        Message::Reply(Reply::refused("busy")),
    ] {
        let line = serde_json::to_string(&message).unwrap_or_default();
        for end in 0..line.len() {
            assert!(serde_json::from_str::<Message>(&line[..end]).is_err());
        }
    }
}

#[test]
fn a_volume_outside_a_byte_is_no_request() {
    for volume in ["-1", "256", "4294967296", "1.5", "\"5\"", "null"] {
        let line = format!(r#"{{"op":"volume","address":"A","volume":{volume}}}"#);
        assert!(serde_json::from_str::<Request>(&line).is_err(), "{line}");
    }
}

#[test]
fn strengths_are_sent_only_while_asked_for() {
    let request = Request::Strengths { on: true };
    let line = serde_json::to_value(&request).unwrap_or_default();
    assert_eq!(line, json!({"op": "strengths", "on": true}));
    let quiet = serde_json::to_value(Bluetooth {
        devices: vec![Device::default()],
        ..Bluetooth::default()
    })
    .unwrap_or_default();
    assert!(quiet.get("strengths").is_none() && quiet["devices"][0].get("heard").is_none());
    let mut heard = quiet;
    heard["strengths"] = json!(true);
    heard["devices"][0]["heard"] = json!({"dbm": -61, "boottime_s": 812});
    let read: Bluetooth = serde_json::from_value(heard).unwrap_or_default();
    let last = Heard {
        dbm: -61,
        boottime_s: 812,
    };
    assert!(read.strengths && read.devices[0].heard == Some(last));
}
