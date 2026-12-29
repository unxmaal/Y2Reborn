//! What can be kept of a session `AppModel::restore` refused, for example one that a newer Reborn
//! wrote and this one reads after going back: everything this version understands, value by value.
use reborn_core::{AppModel, Settings, BRIGHTNESS_MIN, SESSION_MAX_BYTES, SESSION_SCHEMA_VERSION};
use serde_json::{json, Map, Value};
use std::{fs, io::Read, path::Path};

type Fits<'a> = &'a dyn Fn(&Value) -> bool;

/// Put `saved` over `base` value by value as far as it `fits`; of a group with an unknown value
/// in it, the others.
fn lay_over(base: &mut Value, saved: &Map<String, Value>, fits: Fits) {
    for (key, field) in saved {
        let mut with = base.clone();
        with[key.as_str()] = field.clone();
        if fits(&with) {
            *base = with;
            continue;
        }
        let Some(group) = field.as_object() else {
            continue;
        };
        let nothing = || Value::Object(Map::new());
        let mut part = base.get(key).cloned().unwrap_or_else(nothing);
        if !part.is_object() {
            continue;
        }
        let whole = base.clone();
        lay_over(&mut part, group, &|part| {
            let mut whole = whole.clone();
            whole[key.as_str()] = part.clone();
            fits(&whole)
        });
        with[key.as_str()] = part;
        if fits(&with) {
            *base = with;
        }
    }
}

/// The refused file's session, without what this version does not know.
fn saved_model(path: &Path) -> Option<(u64, Map<String, Value>)> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    let limit = SESSION_MAX_BYTES as u64 + 1;
    file.take(limit).read_to_end(&mut bytes).ok()?;
    let mut value: Value = serde_json::from_slice(&bytes).ok()?;
    let schema = value.get("schema").and_then(Value::as_u64).unwrap_or(0);
    let model = value.get_mut("model").map(Value::take).unwrap_or(value);
    match model {
        Value::Object(model) => Some((schema, model)),
        _ => None,
    }
}

/// Every saved setting this version understands; the rest stays as in `base`.
pub(crate) fn settings(path: &Path, base: &Settings) -> Option<Settings> {
    settings_of(&saved_model(path)?.1, base)
}
fn settings_of(model: &Map<String, Value>, base: &Settings) -> Option<Settings> {
    let saved = model.get("settings")?.as_object()?;
    let mut merged = serde_json::to_value(base).ok()?;
    if saved.contains_key("volume") {
        // A session without the field saved the old volume scale.
        merged
            .as_object_mut()?
            .insert("volume_scale".into(), 0.into());
    }
    lay_over(&mut merged, saved, &|all| {
        serde_json::from_value::<Settings>(all.clone()).is_ok()
    });
    let mut settings: Settings = serde_json::from_value(merged).ok()?;
    // Saved while headphones held the volume: the wired one comes back
    // until they connect again; an old-scale volume moves once.
    settings.prepare_wired_start();
    settings.balance = settings
        .balance
        .clamp(-reborn_core::MAX_BALANCE, reborn_core::MAX_BALANCE);
    settings.crossfade_ms = settings.crossfade_ms.min(30_000);
    settings.sanitize_eq();
    settings.brightness = settings.brightness.clamp(BRIGHTNESS_MIN, 100);
    Some(settings)
}

/// The queue and the place in it as well, of a session in a form this version has. To be read
/// before the refused file is moved: the position beside it belongs to that file.
pub(crate) fn session(path: &Path) -> Option<AppModel> {
    let (schema, saved) = saved_model(path)?;
    if schema > u64::from(SESSION_SCHEMA_VERSION) || !saved.contains_key("queue") {
        return None;
    }
    let base = AppModel::default();
    let settings = settings_of(&saved, &base.settings)?;
    let empty = serde_json::to_value(&base).ok()?;
    let mut merged = empty.clone();
    for (key, field) in saved {
        // Each on its own: a long queue is copied once, not once for every other value.
        let mut one = empty.clone();
        one[key.as_str()] = field;
        if serde_json::from_value::<AppModel>(one.clone()).is_ok() {
            merged[key.as_str()] = one[key.as_str()].take();
        } else if key.starts_with("queue") && key != "queue_origin" {
            return None;
        }
    }
    let settings = serde_json::to_value(settings).ok()?;
    merged.as_object_mut()?.insert("settings".into(), settings);
    let whole = json!({"schema": schema, "model": merged});
    let model = AppModel::read(&serde_json::to_vec(&whole).ok()?).ok()?;
    Some(model.at_saved_position(path))
}

#[cfg(test)]
#[path = "main_tests/session_recovery_tests.rs"]
mod tests;
