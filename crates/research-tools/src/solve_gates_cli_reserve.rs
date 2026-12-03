//! CLI-route reserved closing reply for [`super::SolveGate`] G4 checks (v0.3.1 audit F5).
//!
//! On subscription CLI routes the generation that emitted the gated tool call is already spent,
//! and after any tool result (allowed or refused) the CLI writes at least one more generation
//! before `cli.result`. A tool-boundary gate that excludes its own call and reserves nothing let
//! an Antigravity leg reach 18 of 16. Counting the gated call itself plus one reserved closing
//! reply keeps `used <= max` whenever the model ends its turn after a refusal. When the model
//! keeps calling tools instead, the desktop stops the CLI turn once the cap is reached
//! (`desktop-server` `cli_turn_cap`, F5-C2).

use super::cli_inflight::events_excluding_inflight_cli_self;
use crate::run_budget::is_cli_route;
use ledger::Event;
use serde_json::json;
use std::borrow::Cow;
use tools::GateRequest;

/// Whether the latest turn runs on a CLI route and has not ended yet.
pub(crate) fn cli_turn_in_flight(events: &[Event]) -> bool {
    let Some(turn_idx) = events
        .iter()
        .rposition(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))
    else {
        return false;
    };
    is_cli_route(&events[turn_idx].payload)
        && !events[turn_idx + 1..]
            .iter()
            .any(|e| matches!(e.kind.as_str(), "session.end" | "session.abort" | "cli.result"))
}

/// Events for G4 inspection, and whether a closing reply was reserved.
///
/// In-flight CLI turn: every event (the gated call's own `model.tool_use` included, so batched
/// siblings sharing a `generation_id` still count once) plus one synthetic `model.request`.
/// Otherwise: [`events_excluding_inflight_cli_self`] unchanged.
pub(crate) fn events_for_gate<'a>(
    events: &'a [Event],
    req: &GateRequest<'_>,
    leg_start_seq: u64,
) -> (Cow<'a, [Event]>, bool) {
    if !cli_turn_in_flight(events) {
        return (events_excluding_inflight_cli_self(events, req, leg_start_seq), false);
    }
    let last = events.last();
    let mut out = events.to_vec();
    out.push(Event {
        session: last.map(|e| e.session.clone()).unwrap_or_default(),
        seq: last.map_or(1, |e| e.seq.saturating_add(1)),
        ts_ms: last.map_or(0, |e| e.ts_ms),
        kind: "model.request".to_string(),
        schema_version: 1,
        payload: json!({ "reserved_cli_reply": true }),
        prev_hash: String::new(),
        event_hash: String::new(),
    });
    (Cow::Owned(out), true)
}
