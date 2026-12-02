//! Harness-locked setup check target (`solve.target` v1, Lesson 2).
//!
//! Deterministically extracts and locks the problem target right after `solve.setup`,
//! completely independent from solver `step_record` calls.

use crate::lines_sent::is_sha256_hex;
use crate::quote_core::QuoteRef;
use crate::solve_model::{event_kinds, SolveSetup};
use crate::solve_setup_prefill::{detect_show_vanishes_cue, scan_statement_symbols};
use ledger::{sha256_hex, Error as LedgerError, Event, Ledger};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const EVENT_SCHEMA_VERSION: u32 = 1;
const MAX_TARGET_EXPR_CHARS: usize = 500;

/// Provenance origin of a harness-locked Solve target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SolveTargetOrigin {
    UserSetup,
    CitedSource,
}

/// Folded `solve.target` v1 record locked by the host immediately after `solve.setup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolveLockedTarget {
    #[serde(default)]
    pub seq: u64,
    pub statement_sha256: String,
    pub math_sha256: String,
    pub statement_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted_target_expr: Option<String>,
    #[serde(default)]
    pub expected_symbols: Vec<String>,
    #[serde(default)]
    pub source_quotes: Vec<QuoteRef>,
    pub origin: SolveTargetOrigin,
}

/// Deterministically extract a target mathematical expression from a setup statement (zero model calls).
pub fn extract_target_expr(statement: &str) -> Option<String> {
    let trimmed = statement.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(cue) = detect_show_vanishes_cue(trimmed) {
        let expr = format!("{} = 0", cue.expression.trim());
        return Some(clip_chars(&expr, MAX_TARGET_EXPR_CHARS));
    }

    let math_spans = extract_math_spans(trimmed);
    if let Some(eq_span) = math_spans.iter().find(|s| s.contains('=')) {
        return Some(clip_chars(eq_span, MAX_TARGET_EXPR_CHARS));
    }
    if let Some(first) = math_spans.first() {
        return Some(clip_chars(first, MAX_TARGET_EXPR_CHARS));
    }

    for seg in trimmed.split(['\n', '.', ';']) {
        let s = seg.trim();
        if let Some(eq_pos) = s.find('=') {
            let lhs = s[..eq_pos].trim();
            let rhs = s[eq_pos + 1..].trim();
            if !lhs.is_empty() && !rhs.is_empty() {
                return Some(clip_chars(s, MAX_TARGET_EXPR_CHARS));
            }
        }
    }
    None
}

/// Extract verified statement [`QuoteRef`]s from the latest incoming `handoff.packet` event.
pub fn extract_handoff_statement_quotes(events: &[Event]) -> Vec<QuoteRef> {
    let Some(pkt_ev) = events
        .iter()
        .rev()
        .find(|ev| ev.kind == event_kinds::HANDOFF_PACKET)
    else {
        return Vec::new();
    };
    let Some(arr) = pkt_ev
        .payload
        .get("statement")
        .and_then(|s| s.get("quotes"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| serde_json::from_value::<QuoteRef>(v.clone()).ok())
        .filter(is_structurally_verified_quote)
        .collect()
}

/// Deterministically build a [`SolveLockedTarget`] from `setup` and prior session events.
pub fn build_locked_target(setup: &SolveSetup, session_events: &[Event]) -> SolveLockedTarget {
    let statement_text = setup.statement.trim().to_string();
    let statement_sha256 = sha256_hex(statement_text.as_bytes());
    let extracted_target_expr = extract_target_expr(&statement_text);

    let mut expected_symbols = Vec::new();
    let mut seen = BTreeSet::new();
    for sym in &setup.symbols {
        let name = sym.name.trim();
        if !name.is_empty() && seen.insert(name.to_string()) {
            expected_symbols.push(name.to_string());
        }
    }
    for sym in scan_statement_symbols(&statement_text, None) {
        if seen.insert(sym.name.clone()) {
            expected_symbols.push(sym.name);
        }
    }

    let source_quotes = extract_handoff_statement_quotes(session_events);
    let origin = if source_quotes.is_empty() {
        SolveTargetOrigin::UserSetup
    } else {
        SolveTargetOrigin::CitedSource
    };

    SolveLockedTarget {
        seq: 0,
        statement_sha256,
        math_sha256: setup.math_sha256.clone(),
        statement_text,
        extracted_target_expr,
        expected_symbols,
        source_quotes,
        origin,
    }
}

/// Append a host-locked `solve.target` v1 event immediately after `solve.setup`.
pub fn record_solve_target(
    ledger: &Ledger,
    session: &str,
    setup: &SolveSetup,
    session_events: &[Event],
) -> Result<SolveLockedTarget, String> {
    let mut target = build_locked_target(setup, session_events);
    let payload = json!({
        "statement_sha256": target.statement_sha256,
        "math_sha256": target.math_sha256,
        "statement_text": target.statement_text,
        "extracted_target_expr": target.extracted_target_expr,
        "expected_symbols": target.expected_symbols,
        "source_quotes": target.source_quotes,
        "origin": target.origin,
    });
    let appended = ledger
        .append_with_hash(session, event_kinds::SOLVE_TARGET, EVENT_SCHEMA_VERSION, &payload)
        .map_err(|e| format!("failed to write solve.target: {e}"))?;
    target.seq = appended.seq;
    Ok(target)
}

/// Append `solve.setup` v1 followed immediately by the harness-locked `solve.target` v1 event.
pub fn record_solve_setup(
    ledger: &Ledger,
    session: &str,
    setup: &SolveSetup,
    ask_before_running: bool,
) -> Result<(Event, SolveLockedTarget), String> {
    let existing = match ledger.read_session(session) {
        Ok(evs) => evs,
        Err(LedgerError::UnknownSession(_)) => Vec::new(),
        Err(e) => return Err(format!("failed to read session `{session}`: {e}")),
    };
    let mut setup_payload = serde_json::to_value(setup).map_err(|e| e.to_string())?;
    if let Some(obj) = setup_payload.as_object_mut() {
        obj.insert("ask_before_running".into(), json!(ask_before_running));
    }
    let appended = ledger
        .append_with_hash(session, event_kinds::SOLVE_SETUP, EVENT_SCHEMA_VERSION, &setup_payload)
        .map_err(|e| format!("failed to write solve.setup: {e}"))?;
    let setup_ev = Event {
        session: session.to_string(),
        seq: appended.seq,
        ts_ms: appended.ts_ms,
        kind: event_kinds::SOLVE_SETUP.to_string(),
        schema_version: EVENT_SCHEMA_VERSION,
        payload: setup_payload,
        prev_hash: appended.prev_hash,
        event_hash: appended.event_hash,
    };
    let target = record_solve_target(ledger, session, setup, &existing)?;
    Ok((setup_ev, target))
}

fn is_structurally_verified_quote(q: &QuoteRef) -> bool {
    !q.source_id.trim().is_empty()
        && !q.path.trim().is_empty()
        && q.start_line >= 1
        && q.end_line >= q.start_line
        && is_sha256_hex(&q.file_sha256)
        && is_sha256_hex(&q.quote_sha256)
}

fn clip_chars(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

fn extract_math_spans(text: &str) -> Vec<String> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if text[i..].starts_with("$$") {
            if let Some(end_rel) = text[i + 2..].find("$$") {
                let inner = text[i + 2..i + 2 + end_rel].trim();
                if !inner.is_empty() {
                    spans.push(inner.to_string());
                }
                i += 2 + end_rel + 2;
                continue;
            }
        } else if text[i..].starts_with("\\[") {
            if let Some(end_rel) = text[i + 2..].find("\\]") {
                let inner = text[i + 2..i + 2 + end_rel].trim();
                if !inner.is_empty() {
                    spans.push(inner.to_string());
                }
                i += 2 + end_rel + 2;
                continue;
            }
        } else if text[i..].starts_with("\\(") {
            if let Some(end_rel) = text[i + 2..].find("\\)") {
                let inner = text[i + 2..i + 2 + end_rel].trim();
                if !inner.is_empty() {
                    spans.push(inner.to_string());
                }
                i += 2 + end_rel + 2;
                continue;
            }
        } else if bytes[i] == b'$' {
            if let Some(end_rel) = text[i + 1..].find('$') {
                let inner = text[i + 1..i + 1 + end_rel].trim();
                if !inner.is_empty() {
                    spans.push(inner.to_string());
                }
                i += 1 + end_rel + 1;
                continue;
            }
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }
    spans
}
