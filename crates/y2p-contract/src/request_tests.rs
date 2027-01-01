// SPDX-License-Identifier: MIT
use super::*;
use serde_json::{json, Map, Value};

fn output(name: &str) -> Output {
    Output::try_from(name.to_owned()).expect("a valid output")
}

/// Each request, its JSON, its command line and its limit in seconds.
fn list() -> Vec<(Request, Value, Option<&'static str>, u64)> {
    use Request::*;
    let codec = |setting, name: &str, value: &str, line| {
        let json = json!({"op": "codec", "setting": {name: value}});
        (Codec { setting }, json, Some(line), 10)
    };
    vec![
        (
            Status,
            json!({"op": "status"}),
            Some("status --reborn --pss"),
            25,
        ),
        (
            StatusWifi,
            json!({"op": "status_wifi"}),
            Some("status wifi"),
            25,
        ),
        (
            Capabilities,
            json!({"op": "capabilities"}),
            Some("capabilities"),
            10,
        ),
        (Health, json!({"op": "health"}), Some("health"), 30),
        (
            ReportStatus,
            json!({"op": "report_status"}),
            Some("report status"),
            10,
        ),
        (
            ReportNewId,
            json!({"op": "report_new_id"}),
            Some("report new-id"),
            10,
        ),
        (
            ReportEnable,
            json!({"op": "report_enable"}),
            Some("report enable"),
            30,
        ),
        (
            ReportDisable,
            json!({"op": "report_disable"}),
            Some("report disable"),
            30,
        ),
        (
            ReportSend { topic: None },
            json!({"op": "report_send"}),
            Some("report send"),
            240,
        ),
        (
            ReportSend {
                topic: Some(ReportTopic::Sound),
            },
            json!({"op": "report_send", "topic": "sound"}),
            Some("report send --topic sound"),
            240,
        ),
        (
            ReportWeekly { on: true },
            json!({"op": "report_weekly", "on": true}),
            Some("report weekly-on"),
            10,
        ),
        (
            ReportWeekly { on: false },
            json!({"op": "report_weekly", "on": false}),
            Some("report weekly-off"),
            10,
        ),
        (
            ReportSave {
                to: SaveTo::Internal,
            },
            json!({"op": "report_save", "to": "internal"}),
            Some("report save --to internal"),
            180,
        ),
        (
            ReportSave { to: SaveTo::Sd },
            json!({"op": "report_save", "to": "sd"}),
            Some("report save --to sd"),
            180,
        ),
        (
            UpdateCheck,
            json!({"op": "update_check"}),
            Some("update check"),
            100,
        ),
        (
            UpdateStage {
                sequence: None,
                accept_loss: false,
            },
            json!({"op": "update_stage"}),
            Some("update stage"),
            14400,
        ),
        (
            UpdateStage {
                sequence: Some(42),
                accept_loss: false,
            },
            json!({"op": "update_stage", "sequence": 42}),
            Some("update stage --sequence 42"),
            14400,
        ),
        (
            UpdateStage {
                sequence: Some(42),
                accept_loss: true,
            },
            json!({"op": "update_stage", "sequence": 42, "accept_loss": true}),
            Some("update stage --sequence 42 --accept-loss"),
            14400,
        ),
        (
            UpdateApply,
            json!({"op": "update_apply"}),
            Some("update apply"),
            130,
        ),
        (
            UpdateCancel,
            json!({"op": "update_cancel"}),
            Some("update cancel"),
            130,
        ),
        (
            UpdateRollback,
            json!({"op": "update_rollback"}),
            Some("update rollback"),
            150,
        ),
        (
            TailnetStatus,
            json!({"op": "tailnet_status"}),
            Some("tailnet status"),
            10,
        ),
        (
            TailnetOn { minutes: None },
            json!({"op": "tailnet_on"}),
            Some("tailnet on"),
            20,
        ),
        (
            TailnetOn { minutes: Some(60) },
            json!({"op": "tailnet_on", "minutes": 60}),
            Some("tailnet on --minutes 60"),
            20,
        ),
        (
            TailnetOff,
            json!({"op": "tailnet_off"}),
            Some("tailnet off"),
            20,
        ),
        (
            TailnetLogin,
            json!({"op": "tailnet_login"}),
            Some("tailnet login"),
            35,
        ),
        (
            TailnetLogout,
            json!({"op": "tailnet_logout"}),
            Some("tailnet logout"),
            35,
        ),
        (
            UpdateSource {
                from: UpdateFrom::Fork,
            },
            json!({"op": "update_source", "from": "fork"}),
            Some("update source --source fork"),
            10,
        ),
        (
            UpdateSource {
                from: UpdateFrom::Upstream,
            },
            json!({"op": "update_source", "from": "upstream"}),
            Some("update source --source upstream"),
            10,
        ),
        (
            UpdateDaily {
                set: crate::request::UpdateDaily::On,
            },
            json!({"op": "update_daily", "set": "on"}),
            Some("update daily-on"),
            10,
        ),
        (
            UpdateDaily {
                set: crate::request::UpdateDaily::Yes,
            },
            json!({"op": "update_daily", "set": "yes"}),
            Some("update daily-yes"),
            10,
        ),
        (
            UpdateDaily {
                set: crate::request::UpdateDaily::Off,
            },
            json!({"op": "update_daily", "set": "off"}),
            Some("update daily-off"),
            10,
        ),
        (
            ExportState,
            json!({"op": "export_state"}),
            Some("export-state --include-database"),
            120,
        ),
        (
            ExportDiagnostics,
            json!({"op": "export_diagnostics"}),
            Some("export-diagnostics"),
            120,
        ),
        codec(
            CodecSetting::LdacQuality(LdacQuality::Mobile),
            "ldac_quality",
            "mobile",
            "codec-settings --ldac-quality mobile",
        ),
        codec(
            CodecSetting::LdacQuality(LdacQuality::Standard),
            "ldac_quality",
            "standard",
            "codec-settings --ldac-quality standard",
        ),
        codec(
            CodecSetting::LdacQuality(LdacQuality::High),
            "ldac_quality",
            "high",
            "codec-settings --ldac-quality high",
        ),
        codec(
            CodecSetting::AacQuality(AacQuality::Standard),
            "aac_quality",
            "standard",
            "codec-settings --aac-quality standard",
        ),
        codec(
            CodecSetting::AacQuality(AacQuality::High),
            "aac_quality",
            "high",
            "codec-settings --aac-quality high",
        ),
        codec(
            CodecSetting::SbcAbr(OnOff::On),
            "sbc_abr",
            "on",
            "codec-settings --sbc-abr on",
        ),
        codec(
            CodecSetting::SbcAbr(OnOff::Off),
            "sbc_abr",
            "off",
            "codec-settings --sbc-abr off",
        ),
        codec(
            CodecSetting::AacAbr(OnOff::On),
            "aac_abr",
            "on",
            "codec-settings --aac-abr on",
        ),
        codec(
            CodecSetting::AacAbr(OnOff::Off),
            "aac_abr",
            "off",
            "codec-settings --aac-abr off",
        ),
        codec(
            CodecSetting::LdacAbr(OnOff::On),
            "ldac_abr",
            "on",
            "codec-settings --ldac-abr on",
        ),
        codec(
            CodecSetting::LdacAbr(OnOff::Off),
            "ldac_abr",
            "off",
            "codec-settings --ldac-abr off",
        ),
        (Sleep, json!({"op": "sleep"}), Some("sleep request"), 30),
        (
            InternalMediaSetup,
            json!({"op": "internal_media_setup"}),
            Some("internal-media setup --confirm-shown"),
            300,
        ),
        (
            MediaRepair,
            json!({"op": "media_repair"}),
            Some("media repair"),
            2500,
        ),
        (
            MediaWrite { release: false },
            json!({"op": "media_write", "release": false}),
            Some("media write --holder reborn --seconds 60"),
            15,
        ),
        (
            MediaWrite { release: true },
            json!({"op": "media_write", "release": true}),
            Some("media write --holder reborn --seconds 60 --release"),
            15,
        ),
        (
            UsbSdDisk { on: true },
            json!({"op": "usb_sd_disk", "on": true}),
            Some("usb-sd-disk on"),
            10,
        ),
        (
            UsbSdDisk { on: false },
            json!({"op": "usb_sd_disk", "on": false}),
            Some("usb-sd-disk off"),
            10,
        ),
        (
            BenchStorage,
            json!({"op": "bench_storage"}),
            Some("bench-storage --volume /data --size-mib 16 --operations 64 --seconds 60"),
            90,
        ),
        (
            BenchLibrary,
            json!({"op": "bench_library"}),
            Some("bench-library --volume /data --tracks 1000"),
            120,
        ),
        (
            TimeSet { epoch: 1788000000 },
            json!({"op": "time_set", "epoch": 1788000000}),
            Some("time-set 1788000000"),
            10,
        ),
        (
            RtcAlarm { seconds: 604800 },
            json!({"op": "rtc_alarm", "seconds": 604800}),
            Some("rtc-alarm 604800"),
            10,
        ),
        (
            Awake {
                reason: AwakeReason::ScreenOn,
                output: output("wired"),
            },
            json!({"op": "awake", "reason": "screen_on", "output": "wired"}),
            None,
            2,
        ),
        (Ready, json!({"op": "ready"}), None, 2),
        (StopDownload, json!({"op": "stop_download"}), None, 2),
    ]
}

fn read(text: &str) -> Result<Request, serde_json::Error> {
    serde_json::from_str(text)
}

#[track_caller]
fn refused(text: &str) {
    if let Ok(request) = read(text) {
        panic!("{text} was read as {request:?}");
    }
}

#[test]
fn every_request_reads_back_what_it_wrote() {
    for (request, json, _, _) in list() {
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json);
        assert!(text.len() <= MAX_REQUEST, "{text}");
        assert_eq!(read(&text).unwrap(), request);
        assert_eq!(serde_json::from_value::<Request>(json).unwrap(), request);
    }
    for number in [i64::MIN, -5, 0, i64::MAX] {
        for request in [
            Request::TimeSet { epoch: number },
            Request::UpdateStage {
                sequence: Some(number),
                accept_loss: false,
            },
        ] {
            let text = serde_json::to_string(&request).unwrap();
            assert_eq!(read(&text).unwrap(), request);
        }
    }
    let longest = Request::Awake {
        reason: AwakeReason::RecentActivity,
        output: output(&"\"".repeat(32)),
    };
    let text = serde_json::to_string(&longest).unwrap();
    assert!(text.len() <= MAX_REQUEST, "{text}");
    assert_eq!(read(&text).unwrap(), longest);
}

#[test]
fn the_list_is_the_one_in_the_runbook() {
    for (request, _, line, limit) in list() {
        let words = line.map(|line| line.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(request.command(), words, "{request:?}");
        assert_eq!(request.limit(), Duration::from_secs(limit), "{request:?}");
    }
    assert_eq!(SOCKET, "/run/y2/request.sock");
    assert_eq!(MAX_REQUEST, 1024);
    let answer = Answer {
        exit: Some(1),
        failure: None,
    };
    let json = json!({"exit": 1, "failure": null});
    assert_eq!(serde_json::to_value(&answer).unwrap(), json);
    assert_eq!(serde_json::from_value::<Answer>(json).unwrap(), answer);
}

#[test]
fn an_unknown_request_is_refused() {
    for op in [
        "",
        "Status",
        "status ",
        "status_usb",
        "shutdown",
        "reset",
        "transfer",
        "usb_mode",
        "media_format",
        "firmware_install",
        "health_ack",
        "probe_recovery",
        "rtc_alarm",
        "network_check",
        "internal_media_provision",
    ] {
        refused(&json!({ "op": op }).to_string());
    }
    for text in [
        "{}",
        "null",
        "\"status\"",
        "[\"status\"]",
        "[\"time_set\",5]",
        "{\"op\":0}",
        "{\"op\":null}",
        "{\"op\":[\"status\"]}",
        "{\"op\":{\"status\":null}}",
        "{\"status\":null}",
        "{\"op\":\"status\"} {\"op\":\"status\"}",
    ] {
        refused(text);
    }
}

#[test]
fn an_extra_field_is_refused() {
    for (_, json, _, _) in list() {
        let text = json.to_string();
        let open = text.strip_suffix('}').unwrap();
        let rest = text.strip_prefix('{').unwrap();
        for extra in [
            "\"extra\":1",
            "\"extra\":null",
            "\"url\":\"https://x\"",
            "\"0\":0",
        ] {
            refused(&format!("{open},{extra}}}"));
            refused(&format!("{{{extra},{rest}"));
        }
        // The same key twice, also with the same value.
        for (key, value) in json.as_object().unwrap() {
            refused(&format!("{open},\"{key}\":{value}}}"));
        }
        // A field left out, except the one that may be.
        let fields = json.as_object().unwrap();
        for key in fields
            .keys()
            .filter(|key| !["sequence", "minutes", "accept_loss", "topic"].contains(&key.as_str()))
        {
            let less: Map<String, Value> = fields
                .iter()
                .filter(|(other, _)| *other != key)
                .map(|(other, value)| (other.clone(), value.clone()))
                .collect();
            refused(&Value::Object(less).to_string());
        }
    }
    for setting in [
        "{}",
        "{\"sbc_abr\":\"on\",\"aac_abr\":\"on\"}",
        "{\"sbc_abr\":\"on\",\"sbc_abr\":\"off\"}",
        "{\"sbc_abr\":\"on\",\"extra\":1}",
        "{\"sbc_quality\":\"high\"}",
    ] {
        refused(&format!("{{\"op\":\"codec\",\"setting\":{setting}}}"));
    }
    // A word is a string, not a map with the word as its key.
    for text in [
        "{\"op\":\"report_save\",\"to\":{\"sd\":null}}",
        "{\"op\":\"codec\",\"setting\":{\"sbc_abr\":{\"on\":null}}}",
        "{\"op\":\"awake\",\"reason\":{\"busy\":null},\"output\":\"wired\"}",
    ] {
        refused(text);
    }
}

#[test]
fn no_text_reaches_a_command_line() {
    const WORDS: &str = "status --reborn --pss wifi capabilities health report new-id enable \
        disable send save --to internal sd update check stage --sequence apply cancel rollback \
        export-state --include-database export-diagnostics codec-settings --ldac-quality mobile \
        standard high --aac-quality --sbc-abr --aac-abr --ldac-abr on off sleep request \
        internal-media setup --confirm-shown media repair write --holder reborn --seconds \
        --release usb-sd-disk bench-storage --volume /data --size-mib --operations bench-library \
        --tracks time-set source --source fork upstream tailnet --minutes login logout \
        daily-on daily-yes daily-off --accept-loss rtc-alarm weekly-on weekly-off --topic \
        sound display battery bluetooth crash other";
    for (request, _, _, _) in list() {
        for word in request.command().unwrap_or_default() {
            let known = WORDS.split_whitespace().any(|w| w == word);
            assert!(known || word.parse::<i64>().is_ok(), "{request:?}: {word}");
        }
    }
    // A number is one argument, in plain decimals.
    for (number, text) in [
        (-5, "-5"),
        (i64::MIN, "-9223372036854775808"),
        (i64::MAX, "9223372036854775807"),
    ] {
        let set = Request::TimeSet { epoch: number };
        assert_eq!(set.command().unwrap(), ["time-set", text]);
        let stage = Request::UpdateStage {
            sequence: Some(number),
            accept_loss: false,
        };
        assert_eq!(
            stage.command().unwrap(),
            ["update", "stage", "--sequence", text]
        );
    }
    // Text where a number or a word belongs.
    for json in [
        json!({"op": "time_set", "epoch": "5"}),
        json!({"op": "time_set", "epoch": "--help"}),
        json!({"op": "time_set", "epoch": 5.0}),
        json!({"op": "time_set", "epoch": u64::MAX}),
        json!({"op": "time_set", "epoch": null}),
        json!({"op": "rtc_alarm"}),
        json!({"op": "rtc_alarm", "seconds": "60"}),
        json!({"op": "update_stage", "sequence": "--url"}),
        json!({"op": "update_stage", "sequence": [1]}),
        json!({"op": "update_source", "from": "--url"}),
        json!({"op": "update_source", "from": "fork --url"}),
        json!({"op": "update_source", "from": {"fork": null}}),
        json!({"op": "update_source"}),
        json!({"op": "update_daily"}),
        json!({"op": "update_stage", "accept_loss": "yes"}),
        json!({"op": "update_daily", "set": true}),
        json!({"op": "report_save", "to": "/data"}),
        json!({"op": "report_save", "to": "sd --topic"}),
        json!({"op": "usb_sd_disk", "on": "on"}),
        json!({"op": "tailnet_on", "minutes": "60"}),
        json!({"op": "tailnet_login", "server": "https://example.com"}),
        json!({"op": "media_write", "release": "--holder"}),
        json!({"op": "codec", "setting": {"ldac_quality": "high --sbc-abr"}}),
        json!({"op": "codec", "setting": {"--ldac-quality": "high"}}),
        json!({"op": "codec", "setting": "ldac_quality"}),
        json!({"op": "awake", "reason": "--help", "output": "wired"}),
        json!({"op": "awake", "reason": "busy", "output": "x".repeat(33)}),
        json!({"op": "awake", "reason": "busy", "output": "a\nb"}),
        json!({"op": "awake", "reason": "busy", "output": "caf\u{e9}"}),
    ] {
        refused(&json.to_string());
    }
    // The one text a request holds is in none.
    let awake = json!({"op": "awake", "reason": "busy", "output": "--pid 1"});
    assert_eq!(read(&awake.to_string()).unwrap().command(), None);
}
