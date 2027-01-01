//! A session this fork wrote before it took over upstream's 1.0 Beta 10.4.10, every setting changed.
use reborn_core::{AppModel, SESSION_SCHEMA_VERSION};
use serde_json::Value;

const OLDER: &str = include_str!("session-before-10.4.10.json");

#[test]
fn every_setting_saved_before_the_update_is_kept() {
    let older: Value = serde_json::from_str(OLDER).unwrap();
    assert_eq!(older["schema"], SESSION_SCHEMA_VERSION);
    let model = AppModel::read(OLDER.as_bytes()).unwrap();
    let now = serde_json::to_value(&model.settings).unwrap();
    let saved = older["model"]["settings"].as_object().unwrap();
    let lost: Vec<_> = saved
        .iter()
        .filter(|(key, value)| now.get(key) != Some(value))
        .map(|(key, value)| format!("{key}: {value} became {:?}", now.get(key)))
        .collect();
    assert_eq!(lost, Vec::<String>::new());
}
