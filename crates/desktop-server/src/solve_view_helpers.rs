//! Solve view enrichment helpers (`solve.md` 4.1, 5.4, WP1 provenance honesty).
//!
//! Extracted from `solve_view.rs` to keep every source module <= 600 lines.

use ledger::Ledger;
use research_tools::proof_closure::closure_for_target;
use research_tools::solve_done::unacked_solver_assumptions_outside_closure;
use research_tools::solve_state::SolveState;
use research_tools::solve_status::{BorderStyle, Tier};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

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

/// Build `view.receipts` JSON using cached [`crate::solve_projection::SympyCodeSource`] descriptors,
/// resolving only content-addressed blob hashes from `ledger` without scanning ledger events.
pub fn build_receipts_json_from_sources(
    state: &SolveState,
    sources: &BTreeMap<String, crate::solve_projection::SympyCodeSource>,
    ledger: Option<&Ledger>,
) -> Vec<Value> {
    let mut code_by_call = BTreeMap::new();
    let mut blob_cache: BTreeMap<&str, Option<String>> = BTreeMap::new();
    for (call_id, src) in sources {
        let resolved = match src {
            crate::solve_projection::SympyCodeSource::Inline(code) => Some(code.clone()),
            crate::solve_projection::SympyCodeSource::Blob(blob) => blob_cache
                .entry(blob.as_str())
                .or_insert_with(|| {
                    ledger.and_then(|l| {
                        l.get_blob(blob).ok().and_then(|bytes| {
                            serde_json::from_slice::<Value>(&bytes)
                                .ok()
                                .and_then(|v| v.get("code").and_then(Value::as_str).map(str::to_string))
                        })
                    })
                })
                .clone(),
        };
        if let Some(code) = resolved.filter(|c| !c.trim().is_empty()) {
            code_by_call.insert(call_id.clone(), code);
        }
    }
    build_receipts_with_code_map(state, &code_by_call)
}

fn build_receipts_with_code_map(
    state: &SolveState,
    code_by_call: &BTreeMap<String, String>,
) -> Vec<Value> {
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

/// Serialize [`research_tools::run_budget::ModelCallBreakdown`] for the Solve run bar.
pub fn run_calls_breakdown_json_from_breakdown(
    b: research_tools::run_budget::ModelCallBreakdown,
) -> Value {
    json!({
        "solver": b.main_loop,
        "verifier": b.verifier,
        "delegated": b.delegated,
    })
}

pub fn badge_icon_and_tone(effective: Tier, stale: bool) -> (&'static str, &'static str) {
    if stale || effective == Tier::Stale {
        return ("warn", "muted");
    }
    match effective {
        Tier::Verified => ("check", "ok"),
        Tier::CheckedNumerically => ("numeric", "ok"),
        Tier::Cited => ("quote", "ok"),
        Tier::Given | Tier::CheckedByYou => ("user", "neutral"),
        Tier::ModelAgreed => ("model", "info"),
        Tier::ModelAgreedSameModel => ("model", "warn"),
        Tier::AssumedByModel => ("warn", "warn"),
        Tier::Unchecked => ("info", "muted"),
        Tier::Failed => ("error", "err"),
        Tier::Stale => ("warn", "muted"),
    }
}

pub fn border_str(border: BorderStyle) -> &'static str {
    match border {
        BorderStyle::Solid => "solid",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Plain => "plain",
        BorderStyle::None => "none",
    }
}

pub fn clip_label(s: &str, max_chars: usize) -> String {
    let trimmed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Plain-language confinement note when Antigravity CLI init advertises built-in tools.
pub fn confinement_note(antigravity_init_builtin_count: Option<usize>) -> Option<String> {
    let n = antigravity_init_builtin_count.filter(|&n| n > 0)?;
    let noun = if n == 1 { "tool" } else { "tools" };
    Some(format!(
        "Antigravity advertises {n} built-in CLI {noun} in init; re:Search denies them via session settings and aborts the turn fail-closed if any execute."
    ))
}
