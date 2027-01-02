//! The player's view of the radio daemon: playable only when ready, one status from each state, and
//! requests that name devices by address.
use super::*;

fn connected() -> Status {
    Status {
        bluealsa: true,
        devices: vec![Device {
            path: "/org/bluez/hci0/dev_12_34_56_78_90_AB".into(),
            address: "12:34:56:78:90:AB".into(),
            connected: true,
            audio: true,
            ..Default::default()
        }],
        pcms: vec![BluetoothPcm {
            device: "/org/bluez/hci0/dev_12_34_56_78_90_AB".into(),
            transport: "A2DP-source".into(),
            mode: "sink".into(),
            format: Some(0x8210),
            rate: Some(44100),
            channels: Some(2),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn selects_negotiated_rate_for_exact_peer_and_direction() {
    let mut s = connected();
    assert_eq!(s.playback_rate("12:34:56:78:90:ab").unwrap(), 44100);
    s.pcms[0].rate = Some(48000);
    assert_eq!(s.playback_rate("12:34:56:78:90:AB").unwrap(), 48000);
    s.pcms[0].device = "/org/bluez/hci0/dev_other".into();
    assert!(s.playback_rate("12:34:56:78:90:AB").is_err());
    s = connected();
    s.pcms[0].mode = "source".into();
    assert!(s.playback_rate("12:34:56:78:90:AB").is_err());
    s = connected();
    s.pcms[0].transport = "HFP-AG".into();
    assert!(s.playback_rate("12:34:56:78:90:AB").is_err());
}

#[test]
fn unavailable_settling_and_unsupported_pcm_never_play() {
    for (rate, channels) in [(Some(96000), Some(2)), (Some(44100), Some(1))] {
        let mut s = connected();
        s.pcms[0].rate = rate;
        s.pcms[0].channels = channels;
        assert!(s.playback_rate("12:34:56:78:90:AB").is_err());
    }
    let mut s = connected();
    s.pcms.clear();
    assert!(s.playback_rate("12:34:56:78:90:AB").is_err());
    s = connected();
    s.devices[0].connected = false;
    assert!(s.playback_rate("12:34:56:78:90:AB").is_err());
    s = connected();
    s.devices[0].settling = true;
    assert_eq!(
        s.playback_pcm("12:34:56:78:90:AB").err().as_deref(),
        Some("Bluetooth headphones are still connecting")
    );
}

#[test]
fn bluealsa_pcm_format_is_typed_and_unknown_is_not_sbc() {
    let mut s = connected();
    assert_eq!(
        s.pcms[0].negotiated_format().unwrap(),
        reborn_core::PcmFormat::S16LE
    );
    s.pcms[0].format = Some(0x8418);
    assert_eq!(
        s.pcms[0].negotiated_format().unwrap(),
        reborn_core::PcmFormat::S24LE
    );
    s.pcms[0].format = None;
    assert!(s.pcms[0].negotiated_format().is_err());
}

fn observer() -> Observer {
    let dir = std::env::temp_dir().join(format!(
        "reborn-bt-client-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    Observer::new(&dir).unwrap()
}

fn daemon_state() -> radiod::Bluetooth {
    radiod::Bluetooth {
        service: radiod::Service::Ready,
        available: true,
        powered: true,
        bluealsa: true,
        devices: vec![radiod::Device {
            path: "/org/bluez/hci0/dev_12_34_56_78_90_AB".into(),
            address: "12:34:56:78:90:AB".into(),
            name: "Buds".into(),
            paired: true,
            bonded: true,
            trusted: true,
            connected: true,
            audio: true,
            link: Link::Settling,
            auto_connect: true,
            volume: Some(64),
            transport: Some("/org/bluez/hci0/dev_12_34_56_78_90_AB/fd0".into()),
            ended: None,
            heard: None,
        }],
        pcms: vec![radiod::Pcm {
            object: "/org/bluealsa/hci0/dev_12_34_56_78_90_AB/a2dpsrc/sink".into(),
            device: "/org/bluez/hci0/dev_12_34_56_78_90_AB".into(),
            transport: "A2DP-source".into(),
            mode: "sink".into(),
            codec: Some("AAC".into()),
            format: Some(0x8210),
            rate: Some(44_100),
            channels: Some(2),
            running: Some(false),
            generation: 7,
        }],
        failure: Some(radiod::Failure {
            reason: "connect_failed".into(),
            message: "Couldn't connect to Buds. Make sure they're on and nearby.".into(),
            address: None,
            sequence: 3,
        }),
        ..Default::default()
    }
}

#[test]
fn the_daemons_state_becomes_one_status_and_settling_headphones_wait() {
    let mut state = daemon_state();
    let status = status_from(&state);
    assert!(status.devices[0].settling);
    assert_eq!(
        status.waiting.as_deref(),
        Some(state.devices[0].path.as_str())
    );
    assert!(status.playback_pcm("12:34:56:78:90:AB").is_err());
    assert_eq!(status.pcms[0].transport_generation, 7);
    assert_eq!(status.devices[0].volume, Some(64));
    assert_eq!(
        status.error.as_deref(),
        Some("Couldn't connect to Buds. Make sure they're on and nearby.")
    );
    state.devices[0].link = Link::Ready;
    let ready = status_from(&state);
    assert!(!ready.devices[0].settling && ready.waiting.is_none());
    assert_eq!(ready.playback_rate("12:34:56:78:90:AB").unwrap(), 44_100);
    assert_eq!(ready.service, "ready");
    assert_eq!(ready.name, None, "a daemon without renaming");
    state.name = Some("Kitchen Y2".into());
    assert_eq!(status_from(&state).name.as_deref(), Some("Kitchen Y2"));
}

/// A dark player powers the radio down; at the wake the screen is back before the radio is.
#[test]
fn a_radio_still_powering_up_after_a_wake_reads_as_on() {
    let mut state = daemon_state();
    state.wanted = true;
    assert!(status_from(&state).switched_on());
    state.powered = false;
    for service in [radiod::Service::Quiesced, radiod::Service::Ready] {
        state.service = service;
        assert!(status_from(&state).switched_on());
    }
    state.available = false;
    assert!(!status_from(&state).switched_on(), "no adapter yet");
    state.available = true;
    state.service = radiod::Service::Failed;
    assert!(!status_from(&state).switched_on(), "it is not coming back");
    state.service = radiod::Service::Ready;
    state.wanted = false;
    assert!(
        !status_from(&state).switched_on(),
        "the owner's switch is off"
    );
}

#[test]
fn commands_name_devices_by_address_and_codecs_by_label() {
    let (_tx, commands) = sync_channel(1);
    let (states, _rx) = sync_channel(1);
    let (_a, wake_receiver) = UnixStream::pair().unwrap();
    let mut client = Client {
        log: observer(),
        socket: "/nonexistent".into(),
        commands,
        wake_receiver,
        states,
        ui_wake: None,
        last: Status::default(),
        waiting: Vec::new(),
        unsent: None,
    };
    client.last = status_from(&daemon_state());
    let path = "/org/bluez/hci0/dev_12_34_56_78_90_AB".to_string();
    assert_eq!(
        client.request(Command::Connect(path.clone())),
        Some(Request::Connect {
            address: "12:34:56:78:90:AB".into()
        })
    );
    assert_eq!(
        client.request(Command::Volume {
            device: path,
            volume: 90
        }),
        Some(Request::Volume {
            address: "12:34:56:78:90:AB".into(),
            volume: 90
        })
    );
    assert_eq!(client.request(Command::Connect("/unknown".into())), None);
    assert_eq!(
        client.request(Command::Codec {
            address: String::new(),
            preference: CodecPreference::AptxHd
        }),
        Some(Request::CodecPreference {
            preference: "aptX-HD".into()
        })
    );
    assert_eq!(
        client.request(Command::Power(false)),
        Some(Request::BluetoothPower {
            on: false,
            persist: true
        })
    );
    assert_eq!(
        client.request(Command::Name("Kitchen Y2".into())),
        Some(Request::DeviceName {
            name: "Kitchen Y2".into()
        })
    );
}

#[test]
fn a_daemon_that_is_away_keeps_the_owners_requests_for_later() {
    let (tx, commands) = sync_channel(4);
    let (states, _rx) = sync_channel(1);
    let (_a, wake_receiver) = UnixStream::pair().unwrap();
    let mut client = Client {
        log: observer(),
        socket: "/nonexistent/radiod.sock".into(),
        commands,
        wake_receiver,
        states,
        ui_wake: None,
        last: Status::default(),
        waiting: Vec::new(),
        unsent: None,
    };
    tx.send(Command::Power(true)).unwrap();
    assert!(!client.idle(Duration::from_millis(50)));
    assert_eq!(
        client.waiting,
        [Request::BluetoothPower {
            on: true,
            persist: true
        }]
    );
    tx.send(Command::Stop).unwrap();
    assert!(client.idle(Duration::from_millis(50)));
}

#[test]
fn codec_rows_only_offer_policy_enabled_codecs_the_peer_supports() {
    use crate::codecs::{Capability, Inventory, Session};
    let mut inventory = Inventory {
        schema: 1,
        ..Default::default()
    };
    for (name, approved) in [("SBC", true), ("AAC", false), ("LDAC", false)] {
        inventory.codecs.insert(
            name.into(),
            Capability {
                compiled_locally: true,
                distribution_approved: approved,
                platform_qualified: approved,
                owner_private_experiment: !approved,
            },
        );
    }
    let sbc = vec!["SBC".to_string()];
    let all = vec!["SBC".into(), "AAC".into(), "LDAC".into()];
    let mut status = Status {
        codec_policy: Some(Session::new(
            1,
            CodecPreference::Sbc,
            &inventory,
            &sbc,
            &sbc,
        )),
        ..Default::default()
    };
    assert!(status.codec_choices().is_empty(), "SBC only: no dead row");
    status.codec_policy = Some(Session::new(
        1,
        CodecPreference::Sbc,
        &inventory,
        &sbc,
        &all,
    ));
    assert!(status.codec_choices().is_empty());
    status.codec_policy = Some(Session::new_experimental(
        1,
        CodecPreference::Sbc,
        &inventory,
        &all,
        &["SBC".into(), "AAC".into()],
        true,
    ));
    assert_eq!(
        status.codec_choices(),
        vec![
            CodecPreference::Auto,
            CodecPreference::Sbc,
            CodecPreference::Aac
        ]
    );
}

#[test]
fn a_state_that_arrives_in_two_parts_is_read_whole() {
    use std::io::Write;
    let (_tx, commands) = sync_channel(1);
    let (states, _rx) = sync_channel(1);
    let (_a, wake_receiver) = UnixStream::pair().unwrap();
    let mut client = Client {
        log: observer(),
        socket: "/nonexistent".into(),
        commands,
        wake_receiver,
        states,
        ui_wake: None,
        last: Status::default(),
        waiting: Vec::new(),
        unsent: None,
    };
    let mut state = radiod::State {
        bluetooth: daemon_state(),
        ..Default::default()
    };
    state.bluetooth.devices[0].name = "Kopfhörer".into();
    let mut text = serde_json::to_string(&Message::State(Box::new(state))).unwrap();
    text.push('\n');
    let (mut daemon, player) = UnixStream::pair().unwrap();
    player.set_nonblocking(true).unwrap();
    let (mut lines, mut line) = (BufReader::new(player), Vec::new());
    // Also cut inside a letter of two bytes.
    let inside = text.find('ö').unwrap() + 1;
    for cut in [1, inside, text.len() - 1] {
        client.unsent = None;
        daemon.write_all(&text.as_bytes()[..cut]).unwrap();
        client.read(&mut lines, &mut line).unwrap();
        assert!(client.unsent.is_none());
        daemon.write_all(&text.as_bytes()[cut..]).unwrap();
        client.read(&mut lines, &mut line).unwrap();
        let status = client.unsent.take().expect("the whole state");
        assert_eq!(status.devices[0].name, "Kopfhörer");
    }
    daemon.write_all(b"half").unwrap();
    // Not a drop: a child another test forks may hold a copy of the socket.
    daemon.shutdown(std::net::Shutdown::Both).unwrap();
    assert!(client.read(&mut lines, &mut line).is_err());
}

#[test]
fn a_stream_the_far_side_stopped_is_told_from_a_running_one_and_an_unknown_one() {
    let mut s = connected();
    for (running, stopped) in [
        (Some(false), Some(true)),
        (Some(true), Some(false)),
        (None, None),
    ] {
        s.pcms[0].running = running;
        assert_eq!(s.stream_stopped("12:34:56:78:90:AB"), stopped);
    }
    assert_eq!(s.stream_stopped("00:00:00:00:00:00"), None);
    // No radio daemon answers here.
    assert_eq!(super::stream_stopped("12:34:56:78:90:AB"), None);
}

/// The radio service's strengths, with the ages of now and no name made of the address.
#[test]
fn a_strength_becomes_a_sighting_with_its_age() {
    let mut state = daemon_state();
    assert!(status_from(&state).strengths.is_none());
    state.strengths = true;
    assert_eq!(status_from(&state).heard_at(100), [], "silent so far");
    state.devices[0].heard = Some(radiod::Heard {
        dbm: -61,
        boottime_s: 93,
    });
    let told = status_from(&state);
    let expected = |name: &str, age_s| Heard {
        address: "12:34:56:78:90:AB".into(),
        name: name.into(),
        dbm: -61,
        age_s,
    };
    assert_eq!(told.heard_at(100), [expected("Buds", 7)]);
    assert_eq!(told.heard_at(90), [expected("Buds", 0)]);
    state.devices[0].name = "12-34-56-78-90-AB".into();
    assert_eq!(status_from(&state).heard_at(93), [expected("", 0)]);
    let line = serde_json::to_string(&told).unwrap();
    assert!(!line.contains("strengths") && !format!("{:?}", told.heard_at(93)).contains("12:34"));
}

/// Strangers around an app's search stay out of the lists that pages, status and logs read.
/// A client that only hears.
fn told_client(last: Status) -> Client {
    Client {
        log: observer(),
        socket: "/nonexistent".into(),
        commands: sync_channel(1).1,
        wake_receiver: UnixStream::pair().unwrap().1,
        states: sync_channel(1).0,
        ui_wake: None,
        last,
        waiting: Vec::new(),
        unsent: None,
    }
}
#[test]
fn the_choice_for_wifi_comes_along() {
    let mut client = told_client(Status::default());
    for wanted in [true, false] {
        let mut state = radiod::State::default();
        state.wifi.wanted = wanted;
        client.message(&serde_json::to_string(&Message::State(Box::new(state))).unwrap());
        assert_eq!(client.unsent.take().unwrap().wifi_wanted, wanted);
    }
}
#[test]
fn only_the_listeners_search_lists_strangers() {
    let mut state = daemon_state();
    let known = state.devices[0].address.clone();
    let stranger = radiod::Device {
        path: "/dev_stranger".into(),
        address: "00:00:00:00:00:09".into(),
        name: "Stranger".into(),
        heard: Some(radiod::Heard {
            dbm: -70,
            boottime_s: 1,
        }),
        paired: false,
        bonded: false,
        trusted: false,
        connected: false,
        link: Link::Idle,
        ..state.devices[0].clone()
    };
    let mut client = told_client(status_from(&state));
    let mut next = |state: &radiod::Bluetooth| {
        let state = radiod::State {
            bluetooth: state.clone(),
            ..Default::default()
        };
        client.message(&serde_json::to_string(&Message::State(Box::new(state))).unwrap());
        let status = client.unsent.take().unwrap();
        let listed: Vec<_> = status.devices.iter().map(|d| d.address.clone()).collect();
        (listed, status)
    };
    let only_known = vec![known.clone()];
    let both = vec![known, stranger.address.clone()];
    // An app searches: heard, and nowhere else.
    state.strengths = true;
    state.devices.push(stranger.clone());
    let (listed, status) = next(&state);
    assert_eq!(listed, only_known);
    assert_eq!(status.heard_at(1).len(), 1);
    assert!(!serde_json::to_string(&status).unwrap().contains(":09"));
    // It lingers in BlueZ after the search.
    state.strengths = false;
    assert_eq!(next(&state).0, only_known);
    // The listener searches: it is there, and stays so.
    state.scan = radiod::Scan::Scanning;
    assert_eq!(next(&state).0, both);
    state.scan = radiod::Scan::Idle;
    assert_eq!(next(&state).0, both);
    // What was listed before an app's search stays listed.
    state.strengths = true;
    assert_eq!(next(&state).0, both);
    state.devices.pop();
    assert_eq!(next(&state).0, only_known);
    // A pairing that the other side began.
    state.devices.push(stranger);
    assert_eq!(next(&state).0, only_known);
    state.devices[1].paired = true;
    assert_eq!(next(&state).0, both);
}

#[test]
fn a_long_name_leaves_room_for_the_advice() {
    let asked = Pairing {
        device: String::new(),
        display: String::new(),
        question: None,
        without_code: true,
        service: None,
    };
    let text = asked.asks(&"Ü".repeat(248));
    assert!(text.starts_with(&("Ü".repeat(40) + "… wants")), "{text}");
    assert!(text.ends_with("Allow it only if this is your device."));
    assert!(asked
        .asks("My Car")
        .starts_with("My Car wants to connect without a code."));
}
