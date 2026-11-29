//! Solve view enrichment helpers (`solve.md` 4.1, 5.4, WP1 provenance honesty).
//!
//! Extracted from `solve_view.rs` to keep every source module <= 600 lines.

use ledger::{Event, Ledger};
use research_tools::proof_closure::closure_for_target;
use research_tools::solve_done::unacked_solver_assumptions_outside_closure;
use research_tools::solve_model::event_kinds;
use research_tools::solve_state::SolveState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Extract `sympy_eval` Python `code` strings from `tool.request` ledger events,
/// keyed by `call_id` (handling direct `args.code`, inline JSON `args.inline`, and `args.blob`).
pub fn extract_sympy_request_code(
    events: &[Event],
    ledger: Option<&Ledger>,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for ev in events {
        if ev.kind != event_kinds::TOOL_REQUEST {
            continue;
        }
        let p = &ev.payload;
        if p.get("tool").and_then(Value::as_str) != Some("sympy_eval") {
            continue;
        }
        let Some(call_id) = p.get("call_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(args) = p.get("args") else {
            continue;
        };
        if let Some(code) = extract_code_from_args(args, ledger) {
            if !code.trim().is_empty() {
                map.insert(call_id.to_string(), code);
            }
        }
    }
    map
}

fn extract_code_from_args(args: &Value, ledger: Option<&Ledger>) -> Option<String> {
    if let Some(code) = args.get("code").and_then(Value::as_str) {
        return Some(code.to_string());
    }
    if let Some(inline) = args.get("inline").and_then(Value::as_str) {
        if let Ok(parsed) = serde_json::from_str::<Value>(inline) {
            if let Some(code) = parsed.get("code").and_then(Value::as_str) {
                return Some(code.to_string());
            }
        }
    }
    if let Some(blob) = args.get("blob").and_then(Value::as_str) {
        if let Ok(bytes) = ledger?.get_blob(blob) {
            if let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(code) = parsed.get("code").and_then(Value::as_str) {
                    return Some(code.to_string());
                }
            }
        }
    }
    None
}

/// Build `view.handles` JSON enriched with `"source_expr"`.
pub fn build_handles_json(state: &SolveState) -> Vec<Value> {
    state
        .handles
        .iter()
        .map(|(h, expr)| {
            json!({
                "handle": h.to_string(),
                "name": expr.name,
                "version": expr.version,
                "latex": expr.latex,
                "str_preview": expr.str_preview,
                "srepr_sha256": expr.srepr_sha256,
                "unevaluated_srepr_sha256": expr.unevaluated_srepr_sha256,
                "free_symbols": expr.free_symbols,
                "produced_by": expr.produced_by,
                "owner_entry": expr.owner_entry,
                "portable": expr.portable,
                "source_expr": expr.source_expr,
            })
        })
        .collect()
}

/// Build `view.receipts` JSON enriched with `"code"` from `tool.request` when available.
pub fn build_receipts_json(
    state: &SolveState,
    events: &[Event],
    ledger: Option<&Ledger>,
) -> Vec<Value> {
    let code_by_call = extract_sympy_request_code(events, ledger);
    state
        .receipts
        .values()
        .filter_map(|r| {
            let mut val = serde_json::to_value(r).ok()?;
            if let Some(code) = code_by_call.get(&r.call_id) {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("code".into(), Value::String(code.clone()));
                }
            }
            Some(val)
        })
        .collect()
}

/// Build `run_state.open_items` for a finished Solve session, including unmet criteria
/// (with evidence for parameter-based labeling), unacknowledged `AssumedByModel` steps in
/// `done.rests_on`, and any unacknowledged solver-origin assumptions outside the final closure.
pub fn done_open_items(state: &SolveState) -> Value {
    let Some(done) = &state.done else {
        return json!([]);
    };
    let mut items = Vec::new();
    for c in &done.criteria {
        if !c.met {
            items.push(json!({
                "kind": "unmet_criterion",
                "id": c.id,
                "evidence": c.evidence,
            }));
        }
    }
    let closure_ids =
        closure_for_target(&state.entries, &done.final_entry_id).unwrap_or_default();
    let mut seen_assumed: BTreeSet<String> = BTreeSet::new();
    for eid in &done.rests_on.assumed_by_model {
        seen_assumed.insert(eid.clone());
        items.push(json!({ "kind": "unacknowledged_assumption", "entry_id": eid }));
    }
    for eid in unacked_solver_assumptions_outside_closure(state, &closure_ids) {
        if seen_assumed.insert(eid.clone()) {
            items.push(json!({
                "kind": "unacknowledged_assumption",
                "entry_id": eid,
                "outside_final_closure": true,
            }));
        }
    }
    Value::Array(items)
}

/// Serialize `count_model_calls_breakdown` for the Solve run bar (`solver`, `verifier`, `delegated`).
pub fn run_calls_breakdown_json(events: &[Event]) -> Value {
    let b = research_tools::run_budget::count_model_calls_breakdown(
        events,
        research_tools::run_budget::RunScope::All,
    );
    json!({
        "solver": b.main_loop,
        "verifier": b.verifier,
        "delegated": b.delegated,
    })
}
