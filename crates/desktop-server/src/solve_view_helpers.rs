//! Solve view enrichment helpers (`solve.md` 4.1, 5.4, WP1 provenance honesty).
//!
//! Extracted from `solve_view.rs` to keep every source module <= 600 lines.

use ledger::Ledger;
use research_tools::proof_closure::closure_for_target;
use research_tools::solve_done::unacked_solver_assumptions_outside_closure;
use research_tools::solve_model::{CriterionOutcome, RestsOnSummary, SolveDone};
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
/// With a live projection, items come from the final it evaluates (a repair round may have
/// recorded a newer final than `done.final_entry_id`, audit F7).
pub fn done_open_items(
    state: &SolveState,
    live: Option<&crate::solve_live_sheet::LiveDoneProjection>,
) -> Value {
    let Some(done) = &state.done else {
        return json!([]);
    };
    let live_parts = live.and_then(|l| {
        let criteria: Vec<CriterionOutcome> = serde_json::from_value(l.criteria.clone()).ok()?;
        let rests_on: RestsOnSummary = serde_json::from_value(l.rests_on.clone()).ok()?;
        Some((l.final_entry_id.clone(), criteria, rests_on))
    });
    let (final_id, criteria, rests_on) = live_parts.unwrap_or_else(|| {
        (done.final_entry_id.clone(), done.criteria.clone(), done.rests_on.clone())
    });
    let mut items = Vec::new();
    for c in &criteria {
        if !c.met {
            items.push(json!({
                "kind": "unmet_criterion",
                "id": c.id,
                "evidence": c.evidence,
            }));
        }
    }
    let closure_ids =
        closure_for_target(&state.entries, &final_id).unwrap_or_default();
    let mut seen_assumed: BTreeSet<String> = BTreeSet::new();
    for eid in &rests_on.assumed_by_model {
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

/// Extract per-leg call count from the latest `solve.paused` `leg_cap` open item, if present (`M2`).
pub fn paused_leg_calls_used(state: &SolveState) -> Option<u64> {
    state.last_paused.as_ref().and_then(|p| {
        p.open_items.iter().find_map(|item| {
            (item.get("kind").and_then(Value::as_str) == Some("leg_cap"))
                .then(|| item.get("used").and_then(Value::as_u64))
                .flatten()
        })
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

/// Serialize `state.done`, overlaying live re-evaluated fields and flagging stale model narrative (`N13`).
pub(crate) fn overlay_live_done(
    done: Option<&SolveDone>,
    live: Option<&crate::solve_live_sheet::LiveDoneProjection>,
) -> Value {
    let mut done_json = serde_json::to_value(done).unwrap_or(Value::Null);
    let (Some(d), Some(obj), Some(live)) = (done, done_json.as_object_mut(), live) else {
        return done_json;
    };
    let live_tier_str = serde_json::to_value(live.effective_tier)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string));
    // F7: the live sheet may headline a newer final than the one `solve_finish` wrote this
    // summary and these open items for; that narrative is stale even if tier and status match.
    let final_changed = live.final_entry_id != d.final_entry_id;
    let narrative_stale = final_changed
        || live_tier_str.as_deref() != Some(d.effective_tier.as_str())
        || live.effective_status != d.status;
    if final_changed {
        obj.insert("narrative_final_entry_id".into(), json!(d.final_entry_id));
    }
    obj.insert("status".into(), json!(live.effective_status));
    obj.insert("own_tier".into(), json!(live.own_tier));
    obj.insert("effective_tier".into(), json!(live.effective_tier));
    obj.insert("criteria".into(), live.criteria.clone());
    obj.insert("rests_on".into(), live.rests_on.clone());
    if !live.dropped_dependencies.is_empty() {
        obj.insert("dropped_dependencies".into(), json!(live.dropped_dependencies));
    } else {
        obj.remove("dropped_dependencies");
    }
    obj.insert("narrative_stale".into(), json!(narrative_stale));
    obj.insert("narrative_tier".into(), json!(d.effective_tier));
    done_json
}

#[cfg(test)]
mod tests {
    use super::overlay_live_done;
    use crate::solve_live_sheet::LiveDoneProjection;
    use research_tools::solve_model::{
        ModelCallsBreakdown, RestsOnSummary, SolveDone, SolveDoneStatus,
    };
    use research_tools::solve_status::Tier;
    use serde_json::json;

    fn sample_done(tier: &str, status: SolveDoneStatus) -> SolveDone {
        SolveDone {
            seq: 130,
            final_entry_id: "e-final".into(),
            own_tier: tier.into(),
            effective_tier: tier.into(),
            criteria: vec![],
            rests_on: RestsOnSummary::default(),
            status,
            model_calls: ModelCallsBreakdown::default(),
            summary_markdown: "Written when unchecked.".into(),
            open_items: vec!["Run symbolic check".into()],
            dropped_dependencies: vec![],
        }
    }

    fn sample_live(tier: Tier, status: SolveDoneStatus) -> LiveDoneProjection {
        LiveDoneProjection {
            final_entry_id: "e-final".into(),
            effective_status: status,
            status_line: match status {
                SolveDoneStatus::Finished => "Done",
                SolveDoneStatus::FinishedOpenItems => "Done with open items",
            },
            own_tier: tier,
            effective_tier: tier,
            badge_label: tier.label(),
            criteria: json!([]),
            rests_on: json!({ "given": [], "cited": [], "assumed_by_model": [], "weakest": [] }),
            dropped_dependencies: vec![],
            unchecked_steps: 0,
            failed_steps: 0,
            stale_steps: 0,
        }
    }

    #[test]
    fn overlay_live_done_flags_stale_narrative_after_late_verification() {
        let done = sample_done("unchecked", SolveDoneStatus::FinishedOpenItems);
        let live = sample_live(Tier::Verified, SolveDoneStatus::Finished);
        let out = overlay_live_done(Some(&done), Some(&live));
        assert_eq!(out["status"], "finished");
        assert_eq!(out["effective_tier"], "verified");
        assert_eq!(out["narrative_stale"], true);
        assert_eq!(out["narrative_tier"], "unchecked");
    }

    #[test]
    fn overlay_live_done_keeps_narrative_fresh_when_tier_and_status_match() {
        let done = sample_done("verified", SolveDoneStatus::Finished);
        let live = sample_live(Tier::Verified, SolveDoneStatus::Finished);
        let out = overlay_live_done(Some(&done), Some(&live));
        assert_eq!(out["narrative_stale"], false);
        assert_eq!(out["narrative_tier"], "verified");
    }
}
