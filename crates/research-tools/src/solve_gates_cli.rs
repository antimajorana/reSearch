//! CLI-route in-flight self-call exclusion for [`super::SolveGate`] (`M1`).
//!
//! On subscription CLI routes (`antigravity`, `claude-code-cli`), the desktop stream parser
//! appends `model.tool_use` before `core.exe` evaluates `SolveGate::before`. Excluding the
//! gated request's own unresolved `model.tool_use` avoids an off-by-one refusal at the cap.

use crate::run_budget::is_cli_route;
use ledger::Event;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashSet;
use tools::GateRequest;

fn matches_cli_tool_name(payload: &Value, tool_id: &str) -> bool {
    let Some(name) = payload.get("name").and_then(Value::as_str) else {
        return false;
    };
    if name == tool_id
        || name.strip_prefix("mcp__core__") == Some(tool_id)
        || name.strip_prefix("mcp_core_") == Some(tool_id)
    {
        return true;
    }
    if name == "call_mcp_tool" {
        let input = &payload["input"];
        return input.get("ServerName").and_then(Value::as_str) == Some("core")
            && input.get("ToolName").and_then(Value::as_str) == Some(tool_id);
    }
    false
}

/// Return `events` without the trailing unresolved CLI `model.tool_use` that belongs to `req`.
pub(crate) fn events_excluding_inflight_cli_self<'a>(
    events: &'a [Event],
    req: &GateRequest<'_>,
    leg_start_seq: u64,
) -> Cow<'a, [Event]> {
    let Some(turn_idx) = events
        .iter()
        .rposition(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))
    else {
        return Cow::Borrowed(events);
    };
    if !is_cli_route(&events[turn_idx].payload) {
        return Cow::Borrowed(events);
    }
    if events[turn_idx + 1..]
        .iter()
        .any(|e| matches!(e.kind.as_str(), "session.end" | "session.abort" | "cli.result"))
    {
        return Cow::Borrowed(events);
    }

    let completed_ids: HashSet<&str> = events[turn_idx + 1..]
        .iter()
        .filter(|e| e.kind == "model.tool_result")
        .filter_map(|e| e.payload.get("tool_use_id").and_then(Value::as_str))
        .collect();

    for idx in ((turn_idx + 1)..events.len()).rev() {
        let ev = &events[idx];
        if ev.seq <= leg_start_seq {
            break;
        }
        if ev.kind == "tool.request"
            && ev.payload.get("call_id").and_then(Value::as_str) == Some(req.call_id)
        {
            continue;
        }
        if matches!(
            ev.kind.as_str(),
            "cli.delta" | "cli.step" | "model.thinking" | "model.text"
        ) {
            continue;
        }
        if ev.kind == "model.tool_use" {
            let resolved = ev
                .payload
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| completed_ids.contains(id));
            if !resolved && matches_cli_tool_name(&ev.payload, req.tool_id) {
                let mut filtered = Vec::with_capacity(events.len().saturating_sub(1));
                filtered.extend_from_slice(&events[..idx]);
                filtered.extend_from_slice(&events[idx + 1..]);
                return Cow::Owned(filtered);
            }
            break;
        }
        break;
    }

    Cow::Borrowed(events)
}
