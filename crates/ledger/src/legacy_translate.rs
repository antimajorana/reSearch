//! In-memory historical event version translation (`H4`).
//!
//! Translates pre-v1 / legacy unchained [`Event`] records into modern in-memory shapes
//! on read (`Ledger::read_session`) without mutating SQLite rows on disk or altering
//! raw verification inputs in [`crate::verify`].

use crate::Event;
use serde_json::{Map, Value};

/// Current baseline event `schema_version` produced by in-memory legacy translation.
pub const CURRENT_EVENT_SCHEMA_VERSION: u32 = 1;

fn promote_string_alias(obj: &mut Map<String, Value>, target: &str, aliases: &[&str]) {
    let has_non_empty = obj
        .get(target)
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_non_empty || obj.get(target).is_some_and(|v| !v.is_null() && !v.is_string()) {
        return;
    }
    for alias in aliases {
        if let Some(val) = obj.get(*alias).and_then(Value::as_str) {
            if !val.trim().is_empty() {
                obj.insert(target.to_string(), Value::String(val.to_string()));
                return;
            }
        }
    }
}

fn promote_value_alias(obj: &mut Map<String, Value>, target: &str, aliases: &[&str]) {
    if obj.get(target).is_some_and(|v| !v.is_null()) {
        return;
    }
    for alias in aliases {
        if let Some(val) = obj.get(*alias) {
            if !val.is_null() {
                obj.insert(target.to_string(), val.clone());
                return;
            }
        }
    }
}

/// Translate one historical/legacy [`Event`] row in memory on read.
///
/// - Never alters `session`, `seq`, `ts_ms`, `kind`, `prev_hash`, or `event_hash`.
/// - Upgrades `schema_version == 0` -> `1` in memory.
/// - For pre-v1 (`schema_version == 0` or `legacy_unchained`) rows, backfills missing
///   canonical payload fields from known historical aliases non-destructively.
pub fn translate_legacy_event(mut ev: Event, legacy_unchained: bool) -> Event {
    let was_v0_schema = ev.schema_version == 0;
    let is_legacy = legacy_unchained || was_v0_schema;
    if was_v0_schema {
        ev.schema_version = CURRENT_EVENT_SCHEMA_VERSION;
    }
    if !is_legacy {
        return ev;
    }

    if let Some(obj) = ev.payload.as_object_mut() {
        match ev.kind.as_str() {
            "session.created" => {
                promote_string_alias(obj, "mode", &["session_mode", "workflow"]);
                promote_string_alias(obj, "title", &["label", "name"]);
                if was_v0_schema && !obj.contains_key("mode") {
                    obj.insert("mode".to_string(), Value::String("research".to_string()));
                }
            }
            "session.start" | "session.resume" => {
                promote_string_alias(obj, "route", &["route_kind"]);
                promote_string_alias(obj, "model", &["model_name"]);
                promote_string_alias(obj, "prompt", &["question", "message"]);
            }
            "user.message" | "assistant.message" | "model.text" => {
                promote_string_alias(obj, "text", &["content", "message"]);
            }
            "model.tool_use" | "tool.call" => {
                promote_string_alias(obj, "name", &["tool"]);
                promote_value_alias(obj, "input", &["args", "arguments"]);
            }
            "model.tool_result" | "tool.result" => {
                promote_string_alias(obj, "text", &["result", "output"]);
            }
            "solve.setup" | "solve.entry" => {
                promote_string_alias(obj, "statement", &["problem"]);
            }
            _ => {}
        }
    }
    ev
}

/// Translate a sequence of [`Event`] rows in memory on read.
pub fn translate_legacy_events(events: Vec<Event>, legacy_unchained: bool) -> Vec<Event> {
    events
        .into_iter()
        .map(|ev| translate_legacy_event(ev, legacy_unchained))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn upgrades_v0_schema_and_aliases_non_destructively() {
        let raw = Event {
            session: "s0".into(),
            seq: 1,
            ts_ms: 42,
            kind: "session.created".into(),
            schema_version: 0,
            payload: json!({ "session_mode": "solve", "label": "Harmonic" }),
            prev_hash: String::new(),
            event_hash: String::new(),
        };
        let tr = translate_legacy_event(raw, true);
        assert_eq!(tr.schema_version, 1);
        assert_eq!(tr.payload["mode"], "solve");
        assert_eq!(tr.payload["title"], "Harmonic");
        assert_eq!(tr.payload["session_mode"], "solve");
        assert_eq!(tr.prev_hash, "");
        assert_eq!(tr.event_hash, "");
    }

    #[test]
    fn leaves_modern_v1_unchanged() {
        let raw = Event {
            session: "s1".into(),
            seq: 1,
            ts_ms: 99,
            kind: "user.message".into(),
            schema_version: 1,
            payload: json!({ "content": "keep raw on modern event" }),
            prev_hash: "0".repeat(64),
            event_hash: "1".repeat(64),
        };
        let tr = translate_legacy_event(raw.clone(), false);
        assert_eq!(tr, raw);
    }
}
