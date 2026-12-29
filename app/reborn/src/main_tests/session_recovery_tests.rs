use super::{session, settings as recover_settings};
use reborn_core::{AppModel, CodecPreference, Settings, SESSION_SCHEMA_VERSION};
use serde_json::{json, Value};
use std::fs;

#[test]
fn settings_survive_a_session_from_a_newer_reborn() {
    let path = std::env::temp_dir().join(format!("reborn-newer-{}.json", std::process::id()));
    let mut model = AppModel::default();
    model.settings.volume = 62;
    model.settings.theme = "classic".into();
    let mut value = serde_json::to_value(&model).unwrap();
    value["settings"]["codec_preference"] = "Opus-Future".into();
    value["settings"]["a_later_setting"] = true.into();
    fs::write(
        &path,
        serde_json::to_vec(&json!({"schema": SESSION_SCHEMA_VERSION + 1, "model": value})).unwrap(),
    )
    .unwrap();
    assert!(AppModel::restore(&path).is_err());
    let settings = recover_settings(&path, &Settings::default()).unwrap();
    assert_eq!(settings.volume, 62);
    assert_eq!(settings.theme, "classic");
    assert_eq!(settings.codec_preference, CodecPreference::Auto);
    fs::remove_file(path).unwrap();
}

#[test]
fn every_output_equalizer_survives_a_newer_session_and_is_checked() {
    use reborn_core::EqOutput;
    let path = std::env::temp_dir().join(format!("reborn-newer-eq-{}.json", std::process::id()));
    let mut model = AppModel::default();
    model.settings.follow_output_eq(EqOutput::Speaker);
    model.settings.eq_enabled = true;
    model.settings.eq_bands = reborn_core::flat_eq_bands();
    model.settings.eq_bands[4].gain_db = 6.;
    model.settings.follow_output_eq(EqOutput::Jack);
    model.settings.eq_bands[4].gain_db = 0.;
    let mut value = serde_json::to_value(&model).unwrap();
    let speaker = &mut value["settings"]["output_eqs"][0];
    let bands = speaker["eq_bands"].as_array().unwrap().clone();
    speaker["eq_bands"] = bands.iter().chain(&bands).cloned().collect();
    fs::write(
        &path,
        serde_json::to_vec(&json!({"schema": SESSION_SCHEMA_VERSION + 1, "model": value})).unwrap(),
    )
    .unwrap();
    assert!(AppModel::restore(&path).is_err());
    let mut settings = recover_settings(&path, &Settings::default()).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(matches!(settings.eq_output, Some(EqOutput::Jack)));
    // Checked like the equalizer in use: at most the bands the editor takes.
    assert_eq!(settings.output_eqs[0].eq_bands.len(), 8);
    settings.follow_output_eq(EqOutput::Speaker);
    assert_eq!(settings.eq_bands[4].gain_db, 6.);

    // A list an older or newer build wrote in another shape is dropped alone: the equalizer in
    // use and its output stay.
    value["settings"]["output_eqs"] = json!([{"output": "speaker"}]);
    fs::write(
        &path,
        serde_json::to_vec(&json!({"schema": SESSION_SCHEMA_VERSION + 1, "model": value})).unwrap(),
    )
    .unwrap();
    let settings = recover_settings(&path, &Settings::default()).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(settings.output_eqs.is_empty());
    assert!(matches!(settings.eq_output, Some(EqOutput::Jack)));
    assert!(settings.eq_enabled);
}

/// Every text in `value`, by where it is.
fn texts(value: &Value, at: String, found: &mut Vec<String>) {
    match value {
        Value::String(_) => found.push(at),
        Value::Object(map) => map
            .iter()
            .for_each(|(k, v)| texts(v, format!("{at}/{k}"), found)),
        Value::Array(list) => {
            (list.iter().enumerate()).for_each(|(i, v)| texts(v, format!("{at}/{i}"), found))
        }
        _ => {}
    }
}

#[test]
fn one_unknown_value_costs_that_value_and_nothing_else() {
    let path = std::env::temp_dir().join(format!("reborn-unknown-{}.json", std::process::id()));
    let song = |id| reborn_core::Track {
        id,
        title: format!("Song {id}"),
        ..Default::default()
    };
    let mut model = AppModel {
        queue: vec![song(1), song(2), song(3)],
        queue_position: 1,
        position_ms: 71_000,
        ..Default::default()
    };
    model.settings.volume = 62;
    model.settings.buttons.active = "pocket".into();
    let sorts = &mut model.settings.playlist_sort;
    sorts.insert("One".into(), reborn_core::PlaylistSort::Album);
    sorts.insert("Two".into(), reborn_core::PlaylistSort::Title);
    model.queue_origin = Some(reborn_core::QueueOrigin {
        screen: reborn_core::Screen::Albums,
        filter: "x".into(),
    });
    let saved = serde_json::to_value(&model).unwrap();
    let mut places = vec![];
    texts(&saved["settings"], "/settings".into(), &mut places);
    places.push("/queue_origin/screen".into());
    let mut refused = 0;
    for place in &places {
        let mut value = saved.clone();
        *value.pointer_mut(place).unwrap() = "from-a-later-reborn".into();
        let whole = json!({"schema": SESSION_SCHEMA_VERSION, "model": value});
        fs::write(&path, serde_json::to_vec(&whole).unwrap()).unwrap();
        if AppModel::restore(&path).is_ok() {
            continue; // a free text
        }
        refused += 1;
        let back = session(&path).unwrap_or_else(|| panic!("{place}: nothing kept"));
        assert_eq!((back.queue.len(), back.queue_position), (3, 1), "{place}");
        assert_eq!(
            (back.position_ms, back.settings.volume),
            (71_000, 62),
            "{place}"
        );
        let (now, before) = (
            serde_json::to_value(&back.settings).unwrap(),
            &saved["settings"],
        );
        for other in places.iter().filter(|p| *p != place) {
            let Some(other) = other.strip_prefix("/settings") else {
                continue;
            };
            assert_eq!(
                now.pointer(other),
                before.pointer(other),
                "{place} took {other}"
            );
        }
    }
    fs::remove_file(&path).unwrap();
    assert!(
        refused > 15,
        "only {refused} of {} were tried",
        places.len()
    );
}

#[test]
fn a_queue_in_a_later_form_is_not_guessed_at() {
    let path = std::env::temp_dir().join(format!("reborn-later-{}.json", std::process::id()));
    let value = serde_json::to_value(AppModel::default()).unwrap();
    let whole = json!({"schema": SESSION_SCHEMA_VERSION + 1, "model": value});
    fs::write(&path, serde_json::to_vec(&whole).unwrap()).unwrap();
    assert!(session(&path).is_none() && recover_settings(&path, &Settings::default()).is_some());
    fs::write(&path, b"{\"schema\":1,\"model\":{\"sett").unwrap();
    assert!(session(&path).is_none(), "a cut file");
    fs::remove_file(&path).unwrap();
}
