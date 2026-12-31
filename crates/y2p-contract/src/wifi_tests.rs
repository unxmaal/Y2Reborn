// SPDX-License-Identifier: MIT
use super::*;
use serde_json::{json, Value};

fn name(bytes: &[u8]) -> Name {
    Name::try_from(bytes.to_vec()).expect("a valid name")
}

fn password(text: &str) -> Password {
    Password::try_from(text.to_owned()).expect("a valid password")
}

/// Each request, its JSON, its commands and its limit in seconds.
fn list() -> Vec<(Request, Value, Vec<&'static str>, u64)> {
    use Request::*;
    let set_name = SetName {
        id: 3,
        name: name(b"a\"\n\xff"),
    };
    let set_password = SetPassword {
        id: 3,
        password: password("made-up \"1\""),
    };
    vec![
        (Ping, json!({"op": "ping"}), vec!["PING"], 3),
        (Status, json!({"op": "status"}), vec!["STATUS"], 3),
        (Scan, json!({"op": "scan"}), vec!["SCAN"], 2),
        (
            ScanAfresh,
            json!({"op": "scan_afresh"}),
            vec!["SCAN only_new=1"],
            2,
        ),
        (
            ScanResults,
            json!({"op": "scan_results"}),
            vec!["SCAN_RESULTS"],
            2,
        ),
        (
            ListNetworks,
            json!({"op": "list_networks"}),
            vec!["LIST_NETWORKS"],
            2,
        ),
        (
            NetworkName { id: 3 },
            json!({"op": "network_name", "id": 3}),
            vec!["GET_NETWORK 3 ssid"],
            2,
        ),
        (
            AddNetwork,
            json!({"op": "add_network"}),
            vec!["ADD_NETWORK"],
            2,
        ),
        (
            set_name,
            json!({"op": "set_name", "id": 3, "name": [97, 34, 10, 255]}),
            vec!["SET_NETWORK 3 ssid 61220aff"],
            2,
        ),
        (
            SetHidden { id: 3 },
            json!({"op": "set_hidden", "id": 3}),
            vec!["SET_NETWORK 3 scan_ssid 1"],
            2,
        ),
        (
            SetOpen { id: 3 },
            json!({"op": "set_open", "id": 3}),
            vec!["SET_NETWORK 3 key_mgmt NONE"],
            2,
        ),
        (
            set_password,
            json!({"op": "set_password", "id": 3, "password": "made-up \"1\""}),
            vec![
                "SET_NETWORK 3 psk \"made-up \"1\"\"",
                "SET_NETWORK 3 key_mgmt WPA-PSK",
            ],
            2,
        ),
        (
            Select { id: 3 },
            json!({"op": "select", "id": 3}),
            vec!["SELECT_NETWORK 3"],
            2,
        ),
        (
            Remove { id: 3 },
            json!({"op": "remove", "id": 3}),
            vec!["REMOVE_NETWORK 3"],
            2,
        ),
        (
            EnableAll,
            json!({"op": "enable_all"}),
            vec!["ENABLE_NETWORK all"],
            2,
        ),
        (
            Disconnect,
            json!({"op": "disconnect"}),
            vec!["DISCONNECT"],
            2,
        ),
        (
            Save,
            json!({"op": "save"}),
            vec!["SET update_config 1", "SAVE_CONFIG"],
            2,
        ),
        (Watch, json!({"op": "watch"}), vec!["ATTACH"], 2),
    ]
}

fn read(value: &Value) -> Result<Request, serde_json::Error> {
    serde_json::from_str(&value.to_string())
}

#[test]
fn every_request_has_its_json_its_commands_and_its_limit() {
    for (request, json, commands, limit) in list() {
        assert_eq!(serde_json::to_value(&request).unwrap(), json);
        assert_eq!(read(&json).unwrap(), request);
        assert_eq!(request.commands(), commands, "{json}");
        assert_eq!(request.limit(), Duration::from_secs(limit), "{json}");
    }
}

#[test]
fn an_extra_or_a_missing_field_is_refused_in_every_request() {
    for (_, json, ..) in list() {
        for extra in [Value::Null, json!(1), json!({"id": 1})] {
            let mut more = json.clone();
            more["x"] = extra;
            assert!(read(&more).is_err(), "{more}");
        }
        let fields = json.as_object().unwrap();
        for field in fields.keys() {
            let others = fields.iter().filter(|(name, _)| *name != field);
            let less: Value = others.map(|(k, v)| (k.clone(), v.clone())).collect();
            assert!(read(&less).is_err(), "{less}");
        }
    }
}

#[test]
fn only_an_object_is_a_request() {
    for (_, json, ..) in list() {
        let op = json["op"].clone();
        let fields: Vec<Value> = json.as_object().unwrap().values().cloned().collect();
        for other in [
            op.clone(),
            json!([op]),
            json!(fields),
            json!({op.as_str().unwrap(): null}),
            json!({"op": {op.as_str().unwrap(): null}}),
            json!({"op": [op]}),
        ] {
            assert!(read(&other).is_err(), "{other}");
        }
    }
}

#[test]
fn no_byte_of_a_name_leaves_its_place() {
    let all: Vec<u8> = (0..=255).collect();
    for bytes in all.chunks(32) {
        let request = json!({"op": "set_name", "id": 7, "name": bytes});
        let commands = read(&request).unwrap().commands();
        let [command] = &commands[..] else {
            panic!("{commands:?}");
        };
        let hex = command.strip_prefix("SET_NETWORK 7 ssid ").unwrap();
        assert_eq!(hex.len(), 64);
        for (pair, byte) in hex.as_bytes().chunks(2).zip(bytes) {
            assert_eq!(std::str::from_utf8(pair).unwrap(), format!("{byte:02x}"));
        }
    }
    for wrong in [
        json!([]),
        json!([256]),
        json!([-1]),
        json!("abc"),
        json!(vec![0; 33]),
    ] {
        assert!(read(&json!({"op": "set_name", "id": 7, "name": wrong})).is_err());
    }
}

#[test]
fn no_byte_of_a_password_leaves_its_place() {
    let printable: String = (' '..='~').collect();
    let mut good: Vec<String> = printable
        .as_bytes()
        .chunks(48)
        .map(|part| String::from_utf8(part.to_vec()).unwrap())
        .collect();
    good.extend(
        [
            "\"\"\"\"\"\"\"\"",
            "\\\\\\n\\\"\\x0a",
            "pässwörd €",
            "\" psk \"x",
        ]
        .map(Into::into),
    );
    for text in good {
        let request = json!({"op": "set_password", "id": 7, "password": text});
        let commands = read(&request).unwrap().commands();
        let expected = [
            format!("SET_NETWORK 7 psk \"{text}\""),
            "SET_NETWORK 7 key_mgmt WPA-PSK".into(),
        ];
        assert_eq!(commands, expected);
        assert!(!commands[0].chars().any(char::is_control));
    }
    let controls = (0..0x20).chain(0x7f..0xa0).filter_map(char::from_u32);
    for control in controls {
        for text in [format!("1234{control}5678"), format!("12345678{control}")] {
            let request = json!({"op": "set_password", "id": 7, "password": text});
            assert!(read(&request).is_err(), "{:?}", control);
        }
    }
}

#[test]
fn only_a_whole_number_is_an_id() {
    let highest = read(&json!({"op": "remove", "id": u32::MAX})).unwrap();
    assert_eq!(highest.commands(), ["REMOVE_NETWORK 4294967295"]);
    for wrong in [
        json!(-1),
        json!(4_294_967_296_u64),
        json!(1.5),
        json!("1"),
        json!("all"),
        json!("0 engine 1"),
        json!([1]),
        Value::Null,
    ] {
        for (_, mut json, ..) in list() {
            if json.get("id").is_some() {
                json["id"] = wrong.clone();
                assert!(read(&json).is_err(), "{json}");
            }
        }
    }
}

#[test]
fn a_password_is_in_no_debug_and_no_error() {
    let secret = "made-up-secret";
    let request = Request::SetPassword {
        id: 1,
        password: password(secret),
    };
    assert!(!format!("{request:?}{request:#?}").contains(secret));
    let long = secret.repeat(5);
    let control = format!("{secret}\n");
    for wrong in [
        json!({"op": "set_password", "id": 1, "password": long}),
        json!({"op": "set_password", "id": 1, "password": control}),
        json!({"op": "set_password", "id": secret, "password": secret}),
        json!({"op": "set_password", "id": 1, "password": {secret: 1}}),
        json!({"op": "set_password", "id": 1, "password": secret, secret: 1}),
        json!({"op": secret}),
        json!(secret),
        json!([secret]),
    ] {
        let error = read(&wrong).unwrap_err();
        assert!(!format!("{error} {error:?}").contains(secret), "{error}");
    }
}

#[test]
fn an_answer_has_a_text_or_a_reason() {
    // In a request, so that this too waits for the list.
    assert!(read(&json!({"op": "ping"})).is_ok());
    let good = Answer {
        ok: true,
        text: Some("OK\n".into()),
        reason: None,
    };
    let bad = Answer {
        ok: false,
        text: None,
        reason: Some("rejected".into()),
    };
    for (answer, line) in [
        (good, r#"{"ok":true,"text":"OK\n"}"#),
        (bad, r#"{"ok":false,"reason":"rejected"}"#),
    ] {
        assert_eq!(serde_json::to_string(&answer).unwrap(), line);
        assert_eq!(serde_json::from_str::<Answer>(line).unwrap(), answer);
    }
}
