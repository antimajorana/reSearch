//! `re-search sessions`: a header, then one line per ledger session with its event count,
//! last update (UTC), mode and title (N11/F16). Titles come from the session's
//! meta.json where it names one, otherwise from the events, as in the UI rail.

use crate::stdout::out_line;
use desktop_server::session_mode::{api_mode_name, session_mode};
use ledger::{Event, Ledger};
use research_tools::tool_profile;
use serde_json::Value;
use std::path::Path;

/// The title the UI gives a session before anything better is known.
const DEFAULT_SESSION_TITLE: &str = "Research Session";
const TITLE_CHARS: usize = 60;

pub(crate) struct Row {
    pub id: String,
    pub events: usize,
    pub updated_ms: i64,
    pub mode: &'static str,
    pub title: String,
}

fn clip(s: &str) -> String {
    let words = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(TITLE_CHARS) {
        Some((cut, _)) => format!("{}...", &words[..cut]),
        None => words,
    }
}

fn non_empty(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Title written by the model or derived from the session's own content.
fn event_title(events: &[Event]) -> Option<String> {
    let first = |kinds: &[&str], field: &str| {
        events.iter().find(|e| kinds.contains(&e.kind.as_str())).and_then(|e| non_empty(&e.payload[field]))
    };
    let latest = |kind: &str| events.iter().rev().find(|e| e.kind == kind);
    let paper = latest("investigation.paper").and_then(|paper| {
        events
            .iter()
            .find(|e| e.kind == "source.ingested" && e.payload["source_id"] == paper.payload["source_id"])
            .and_then(|src| non_empty(&src.payload["title"]))
    });
    first(&["investigation.summary", "investigation.map"], "title")
        .or_else(|| first(&["session.title"], "title"))
        .or(paper)
        .or_else(|| latest("solve.setup").and_then(|e| non_empty(&e.payload["statement"])))
        .map(clip)
}

fn title(meta: Option<&Value>, events: &[Event]) -> String {
    let meta_title = meta.and_then(|m| non_empty(&m["title"]));
    // As in the UI (`SessionMeta::allows_model_title`): the model's title wins only for a
    // session with meta.json whose title the user has not set; without meta.json the
    // first prompt names the session.
    let model_may_title = meta.is_some_and(|m| {
        m["allow_model_title"].as_bool().unwrap_or(m["title"].as_str() == Some(DEFAULT_SESSION_TITLE))
    });
    model_may_title
        .then(|| event_title(events))
        .flatten()
        .or_else(|| meta_title.map(clip))
        .or_else(|| {
            events
                .iter()
                .filter(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))
                .find_map(|e| non_empty(&e.payload["prompt"]))
                .map(clip)
        })
        .unwrap_or_else(|| "-".to_string())
}

fn read_meta(data_dir: &Path, id: &str) -> Option<Value> {
    research_tools::validate_session_id(id).ok()?;
    let bytes = std::fs::read(data_dir.join("sessions").join(id).join("meta.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The only event kinds the mode and title need; reading just these keeps the listing
/// fast on a large ledger (no payload of a model or tool event is parsed).
const SUMMARY_KINDS: &[&str] = &[
    tool_profile::MARKER_INVESTIGATION_STARTED,
    tool_profile::MARKER_INVESTIGATION_HANDOFF,
    tool_profile::MARKER_IDEA_STARTED,
    tool_profile::MARKER_SOLVE_STARTED,
    "investigation.summary",
    "investigation.map",
    "investigation.paper",
    "source.ingested",
    "session.title",
    "solve.setup",
    "session.start",
    "session.resume",
];

/// All ledger sessions, most recently updated first. Sessions deleted in the UI (meta.json
/// `"deleted": true`) are left out, as in the UI rail; their events stay in the ledger.
pub(crate) fn rows(data_dir: &Path, ledger: &Ledger) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for s in ledger.session_summaries(SUMMARY_KINDS).map_err(|e| e.to_string())? {
        let meta = read_meta(data_dir, &s.session);
        if meta.as_ref().is_some_and(|m| m["deleted"].as_bool() == Some(true)) {
            continue;
        }
        rows.push(Row {
            events: s.event_count as usize,
            updated_ms: s.last_ts_ms,
            mode: api_mode_name(session_mode(&s.events)),
            title: title(meta.as_ref(), &s.events),
            id: s.session,
        });
    }
    rows.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then_with(|| a.id.cmp(&b.id)));
    Ok(rows)
}

/// `YYYY-MM-DD HH:MM` in UTC for a Unix time in milliseconds.
pub(crate) fn utc_minute(ts_ms: i64) -> String {
    let secs = ts_ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

pub fn list(data_dir: &Path) -> Result<(), String> {
    // C6: a data directory without a ledger is an error, as for `show` and `verify`.
    let Some(ledger) = Ledger::open_readonly(data_dir).map_err(|e| e.to_string())? else {
        return Err(crate::integrity::missing_db(data_dir));
    };
    let rows = rows(data_dir, &ledger)?;
    // C9: a header row, and an id column as wide as the longest id (`verifier:...` rows).
    let w = rows.iter().map(|r| r.id.chars().count()).max().unwrap_or(0).max("SESSION".len());
    let line = |id: &str, events: &str, updated: &str, mode: &str, title: &str| {
        format!("{id:<w$}  {events:>6}  {updated:<20}  {mode:<13}  {title}")
    };
    out_line(line("SESSION", "EVENTS", "UPDATED", "MODE", "TITLE").trim_end())?;
    for r in rows {
        let updated = format!("{} UTC", utc_minute(r.updated_ms));
        out_line(&line(&r.id, &r.events.to_string(), &updated, r.mode, &r.title))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn utc_minute_formats_known_instants() {
        assert_eq!(utc_minute(0), "1970-01-01 00:00");
        assert_eq!(utc_minute(951_782_400_000), "2000-02-29 00:00");
        assert_eq!(utc_minute(1_796_309_844_057), "2026-12-03 14:57");
    }

    fn ev(kind: &str, payload: Value) -> Event {
        Event {
            session: "s-1".into(),
            seq: 1,
            ts_ms: 0,
            kind: kind.into(),
            schema_version: 1,
            payload,
            prev_hash: String::new(),
            event_hash: String::new(),
        }
    }

    #[test]
    fn title_prefers_user_title_then_model_title_then_prompt() {
        let events = [ev("session.start", json!({"prompt": "Compute the Basel sum"})), ev("session.title", json!({"title": "Basel"}))];
        assert_eq!(title(Some(&json!({"title": "Mine"})), &events), "Mine");
        assert_eq!(title(Some(&json!({"title": DEFAULT_SESSION_TITLE})), &events), "Basel");
        assert_eq!(title(None, &events[..1]), "Compute the Basel sum");
        // No meta.json: the UI names the session by its prompt, not the model's title.
        assert_eq!(title(None, &events), "Compute the Basel sum");
        assert_eq!(title(Some(&json!({"title": "Mine", "allow_model_title": true})), &events), "Basel");
        assert_eq!(title(None, &[]), "-");
    }
}
