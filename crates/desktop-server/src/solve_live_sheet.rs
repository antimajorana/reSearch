//! Live Solve result-sheet projection (`solve.md` 5.4, 12 risk 13; rules R15, R22).
//!
//! Extracted from `cli_turn_solve.rs` to keep every file within the 600-line ceiling and to
//! evaluate live `solve.done` criteria even when `done: false` (stale, failed, or superseded).

use research_tools::proof_closure::closure_for_target;
use research_tools::solve_done::{
    active_prior_finals_outside_closure, compute_dropped_dependencies, evaluate_done_criteria,
    unused_assumptions_outside_closure, DroppedDependency,
};
use research_tools::solve_model::{PauseReason, SolveDoneStatus};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::{rests_on_summary, Tier};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub(crate) struct LiveDoneProjection {
    pub(crate) final_entry_id: String,
    pub(crate) effective_status: SolveDoneStatus,
    pub(crate) status_line: &'static str,
    pub(crate) own_tier: Tier,
    pub(crate) effective_tier: Tier,
    pub(crate) badge_label: &'static str,
    pub(crate) criteria: Value,
    pub(crate) rests_on: Value,
    pub(crate) dropped_dependencies: Vec<DroppedDependency>,
    pub(crate) unchecked_steps: usize,
    pub(crate) failed_steps: usize,
    pub(crate) stale_steps: usize,
}

fn step_tier_counts(state: &SolveState) -> (usize, usize, usize) {
    let mut unchecked_steps: usize = 0;
    let mut failed_steps: usize = 0;
    let mut stale_steps: usize = 0;
    for entry in state.active_entries() {
        let Some(tier) = state.tier(&entry.entry_id) else {
            unchecked_steps += 1;
            continue;
        };
        if tier.effective == Tier::Failed || tier.own == Tier::Failed {
            failed_steps += 1;
        } else if tier.stale || tier.effective == Tier::Stale {
            stale_steps += 1;
        } else if matches!(tier.effective, Tier::Unchecked | Tier::AssumedByModel) {
            unchecked_steps += 1;
        }
    }
    (unchecked_steps, failed_steps, stale_steps)
}

fn evaluate_not_done_criteria(state: &SolveState) -> Option<Value> {
    let (Some(done), Some(setup)) = (&state.done, &state.setup) else {
        return None;
    };
    let final_active = state
        .entry(&done.final_entry_id)
        .is_some_and(|e| e.superseded_by.is_none());
    if final_active {
        if let Ok(closure) = closure_for_target(&state.entries, &done.final_entry_id) {
            if let Ok(live_criteria) =
                evaluate_done_criteria(setup, state, &done.final_entry_id, &closure)
            {
                if let Ok(val) = serde_json::to_value(&live_criteria) {
                    return Some(val);
                }
            }
        }
    }
    // `done.final_entry_id` is superseded/missing OR closure/criteria evaluation failed:
    // force every criterion to `met: false` and scrub any stale `"actual": "verified"` wording.
    let actual_reason = if final_active { "unavailable" } else { "superseded" };
    let forced: Vec<Value> = if !done.criteria.is_empty() {
        done.criteria
            .iter()
            .map(|c| {
                let mut ev = c.evidence.clone();
                if let Some(obj) = ev.as_object_mut() {
                    if obj.contains_key("actual") {
                        obj.insert("actual".into(), json!(actual_reason));
                    }
                }
                json!({
                    "id": c.id,
                    "met": false,
                    "evidence": ev,
                })
            })
            .collect()
    } else {
        setup
            .done
            .iter()
            .map(|dc| {
                json!({
                    "id": dc.id,
                    "met": false,
                    "evidence": { "kind": dc.kind, "actual": actual_reason },
                })
            })
            .collect()
    };
    Some(Value::Array(forced))
}

/// Re-evaluate `solve.done` live against `SolveState` so post-CLI verification updates criteria,
/// `rests_on`, and `FinishedOpenItems -> Finished` parity while preserving Gate G7/R15 honesty.
pub(crate) fn project_live_done(state: &SolveState) -> Option<LiveDoneProjection> {
    let (unchecked_steps, failed_steps, stale_steps) = step_tier_counts(state);
    let done = state.done.as_ref()?;
    let final_active = state
        .entry(&done.final_entry_id)
        .is_some_and(|e| e.superseded_by.is_none());
    // F7: evaluate the newest active final (a repair round may record one after `solve.done`).
    let final_id = state
        .latest_active_final_after(&done.final_entry_id)
        .unwrap_or(done.final_entry_id.as_str());
    let tier = final_active.then(|| state.tier(final_id)).flatten()?;
    if failed_steps > 0 || stale_steps > 0 {
        return None;
    }

    let fallback_status = if done.status == SolveDoneStatus::Finished && unchecked_steps > 0 {
        SolveDoneStatus::FinishedOpenItems
    } else {
        done.status
    };
    let (effective_status, criteria, rests_on, dropped_dependencies) = if let Some(setup) = &state.setup {
        if let Ok(closure) = closure_for_target(&state.entries, final_id) {
            let dropped = compute_dropped_dependencies(state, final_id, &closure);
            if let Ok(live_criteria) =
                evaluate_done_criteria(setup, state, final_id, &closure)
            {
                // Assumptions the final does not rest on are notes, never open items.
                let unused = unused_assumptions_outside_closure(state, &closure);
                let prior_finals =
                    active_prior_finals_outside_closure(state, final_id, &closure);
                let all_met = live_criteria.iter().all(|c| c.met)
                    && prior_finals.is_empty()
                    && unchecked_steps <= unused;
                let status = if all_met {
                    SolveDoneStatus::Finished
                } else {
                    SolveDoneStatus::FinishedOpenItems
                };
                let crit_val =
                    serde_json::to_value(&live_criteria).unwrap_or_else(|_| json!(done.criteria));
                let rests_val = serde_json::to_value(rests_on_summary(state, final_id))
                    .unwrap_or_else(|_| json!(done.rests_on));
                (status, crit_val, rests_val, dropped)
            } else {
                (fallback_status, json!(done.criteria), json!(done.rests_on), dropped)
            }
        } else {
            (fallback_status, json!(done.criteria), json!(done.rests_on), done.dropped_dependencies.clone())
        }
    } else {
        (fallback_status, json!(done.criteria), json!(done.rests_on), done.dropped_dependencies.clone())
    };

    let status_line = match effective_status {
        SolveDoneStatus::Finished => "Done",
        SolveDoneStatus::FinishedOpenItems => "Done with open items",
    };

    Some(LiveDoneProjection {
        final_entry_id: final_id.to_string(),
        effective_status,
        status_line,
        own_tier: tier.own,
        effective_tier: tier.effective,
        badge_label: tier.effective.label(),
        criteria,
        rests_on,
        dropped_dependencies,
        unchecked_steps,
        failed_steps,
        stale_steps,
    })
}

/// Returns `true` when a non-approval `solve.paused` occurred after `solve.done`, yet live
/// re-evaluation (e.g. a late host check) has already lifted the result sheet to `Finished` (`N11`).
pub(crate) fn paused_but_live_finished(
    state: &SolveState,
    live: Option<&LiveDoneProjection>,
) -> bool {
    let (Some(d), Some(p)) = (&state.done, &state.last_paused) else {
        return false;
    };
    p.seq > d.seq
        && p.reason != PauseReason::ApprovalNeeded
        && live.is_some_and(|l| l.effective_status == SolveDoneStatus::Finished)
}

/// Compute the ledger-driven Solve result sheet strictly from `SolveState` (`solve.md` 5.4,
/// 12 risk 13; rules R15 & R22).
pub fn build_ledger_result_sheet(state: &SolveState) -> Value {
    let live = project_live_done(state);
    build_ledger_result_sheet_with_live(state, live.as_ref())
}

pub(crate) fn build_ledger_result_sheet_with_live(
    state: &SolveState,
    live: Option<&LiveDoneProjection>,
) -> Value {
    if let Some(live) = live {
        let mut out = json!({
            "done": true,
            "status": live.effective_status,
            "status_line": live.status_line,
            "unchecked_steps": live.unchecked_steps,
            "failed_steps": live.failed_steps,
            "stale_steps": live.stale_steps,
            "final_entry_id": live.final_entry_id,
            "own_tier": live.own_tier,
            "effective_tier": live.effective_tier,
            "badge_label": live.badge_label,
            "criteria": live.criteria,
            "rests_on": live.rests_on,
        });
        if let Some(obj) = out.as_object_mut() {
            if let Some(ref target) = state.locked_target {
                obj.insert("locked_target".into(), json!(target));
            }
            if !live.dropped_dependencies.is_empty() {
                obj.insert("dropped_dependencies".into(), json!(live.dropped_dependencies));
            }
        }
        return out;
    }

    let (unchecked_steps, failed_steps, stale_steps) = step_tier_counts(state);

    let status_line = if failed_steps > 0 {
        let word = if failed_steps == 1 { "step" } else { "steps" };
        format!("Not done: {failed_steps} {word} failed")
    } else if stale_steps > 0 {
        let word = if stale_steps == 1 { "step" } else { "steps" };
        format!("Not done: {stale_steps} {word} stale")
    } else if unchecked_steps > 0 {
        let word = if unchecked_steps == 1 { "step" } else { "steps" };
        format!("Not done: {unchecked_steps} {word} unchecked")
    } else {
        "Not done".to_string()
    };

    let mut out = json!({
        "done": false,
        "status": "not_done",
        "status_line": status_line,
        "unchecked_steps": unchecked_steps,
        "failed_steps": failed_steps,
        "stale_steps": stale_steps,
        "final_entry_id": Value::Null,
        "own_tier": Value::Null,
        "effective_tier": Value::Null,
        "badge_label": Value::Null,
    });
    if let Some(live_criteria) = evaluate_not_done_criteria(state) {
        if let Some(obj) = out.as_object_mut() {
            obj.insert("criteria".into(), live_criteria);
        }
    }
    if let Some(obj) = out.as_object_mut() {
        if let Some(ref target) = state.locked_target {
            obj.insert("locked_target".into(), json!(target));
        }
        if let Some(done) = &state.done {
            if let Ok(closure) = closure_for_target(&state.entries, &done.final_entry_id) {
                let dropped = compute_dropped_dependencies(state, &done.final_entry_id, &closure);
                if !dropped.is_empty() {
                    obj.insert("dropped_dependencies".into(), json!(dropped));
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "solve_live_sheet_f7_tests.rs"]
mod f7_tests;
#[cfg(test)]
#[path = "solve_live_sheet_assumption_tests.rs"]
mod assumption_tests;
#[cfg(test)]
mod tests {
    use super::{build_ledger_result_sheet, paused_but_live_finished, project_live_done};
    use ledger::{Event, Ledger};
    use research_tools::solve_model::{
        compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, Claim,
        ClaimForm, ClaimRelation, HandleRef, ReceiptRef, SolveExpr, StepEntryType, StepOrigin,
    };
    use research_tools::solve_state::SolveState;
    use serde_json::json;
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn init_verified_setup(ledger: &Ledger, sid: &str) -> String {
        ledger
            .append_with_hash(sid, "session.start", 1, &json!({ "mode": "solve" }))
            .unwrap();
        let math_v1 = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_SETUP,
                1,
                &json!({
                    "revision": 1,
                    "statement": "Verify chain",
                    "task_kind": "calculate",
                    "target": { "description": "val", "form": "closed_form" },
                    "done": [
                        { "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } },
                        { "id": "closure_verified", "kind": "closure_tier_at_least", "params": { "tier": "verified" } }
                    ],
                    "conventions": "",
                    "symbols": [],
                    "dimensions": {},
                    "assumptions": [],
                    "sources": [],
                    "roles": {
                        "solver": { "provider": "openai", "model": "gpt-5" },
                        "verifier": { "provider": "anthropic", "model": "claude-sonnet" }
                    },
                    "budgets": {
                        "max_model_calls": 24, "max_wall_minutes": 10,
                        "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 2
                    },
                    "review": "final_only",
                    "tool_profile": "solve/1",
                    "math_sha256": math_v1
                }),
            )
            .unwrap();
        math_v1
    }

    fn append_step_entry(
        ledger: &Ledger,
        sid: &str,
        math_v1: &str,
        eid: &str,
        etype: StepEntryType,
        deps: Vec<&str>,
    ) -> String {
        let mut handle_shas: BTreeMap<HandleRef, String> = BTreeMap::new();
        let safe = eid.replace('-', "_");
        let rseq = ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_RESULT,
                1,
                &json!({ "call_id": format!("c-{eid}"), "ok": true, "result": { "value": "0", "error": null, "process": "solver" } }),
            )
            .unwrap()
            .seq;
        let mut add_expr = |name: String, sha: String| -> HandleRef {
            let expr = SolveExpr {
                name: name.clone(),
                version: 1,
                srepr_blob: format!("blob-{name}"),
                srepr_sha256: sha.clone(),
                latex: name.clone(),
                str_preview: name,
                free_symbols: vec![],
                produced_by: ReceiptRef { call_id: format!("c-{eid}"), result_seq: rseq },
                owner_entry: None,
                portable: true,
                unevaluated_srepr: None,
                unevaluated_srepr_sha256: None,
                source_expr: None,
            };
            let handle = expr.handle().unwrap();
            handle_shas.insert(handle.clone(), sha);
            ledger
                .append_with_hash(sid, event_kinds::SOLVE_EXPR, 1, &serde_json::to_value(expr).unwrap())
                .unwrap();
            handle
        };
        let lhs = add_expr(format!("lhs_{safe}"), format!("sha_l_{eid}"));
        let rhs = add_expr(format!("rhs_{safe}"), format!("sha_r_{eid}"));
        let claims = vec![Claim {
            form: ClaimForm::Equation,
            lhs,
            relation: ClaimRelation::Eq,
            rhs,
            order: None,
            domain: None,
            how: None,
        }];
        let claim_sha = compute_claim_sha256(&claims, |h| handle_shas.get(h).map(String::as_str)).unwrap();
        let entry_sha = compute_entry_sha256(Some(&claim_sha), &format!("Step {eid}"), "");
        ledger
            .append_with_hash(
                sid,
                event_kinds::PROOF_ENTRY,
                1,
                &json!({
                    "entry_id": eid,
                    "entry_type": etype.as_str(),
                    "summary": format!("Step {eid}"),
                    "depends_on": deps,
                    "claims": claims,
                    "claim_sha256": claim_sha,
                    "entry_sha256": entry_sha,
                    "origin": StepOrigin::Solver,
                    "math_sha256": math_v1,
                }),
            )
            .unwrap();
        claim_sha
    }

    fn append_passing_check(ledger: &Ledger, sid: &str, math_v1: &str, eid: &str, claim_sha: &str) {
        let chk_cid = format!("c-chk-{eid}");
        let rseq = ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_RESULT,
                1,
                &json!({ "call_id": chk_cid, "tool": "check_run", "ok": true, "process": "check" }),
            )
            .unwrap()
            .seq;
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_CHECK,
                1,
                &json!({
                    "check_id": format!("chk-{eid}"),
                    "claim_sha256": claim_sha,
                    "claim_index": 0,
                    "entry_id": eid,
                    "math_sha256": math_v1,
                    "name": "identity_symbolic",
                    "registry_sha256": "reg",
                    "params": {},
                    "outcome": "pass",
                    "asked_by": "host",
                    "receipt": { "call_id": chk_cid, "result_seq": rseq },
                    "evidence": {},
                    "evidence_sha256": "0".repeat(64)
                }),
            )
            .unwrap();
    }

    fn seed_late_check_then_pause(apply_late_check: bool, pause_reason: &str) -> SolveState {
        let tmp = TempDir::new().unwrap();
        let ledger = Ledger::open(&tmp.path().join("ledger")).unwrap();
        let sid = "s-late-check-pause";
        let math_v1 = init_verified_setup(&ledger, sid);
        let claim_sha = append_step_entry(&ledger, sid, &math_v1, "e-1", StepEntryType::FinalAnswer, vec![]);
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_DONE,
                1,
                &json!({
                    "final_entry_id": "e-1",
                    "own_tier": "unchecked",
                    "effective_tier": "unchecked",
                    "criteria": [
                        { "id": "final_result_tier", "met": false, "evidence": { "actual": "unchecked" } },
                        { "id": "closure_verified", "met": false, "evidence": {} }
                    ],
                    "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
                    "status": "finished_open_items",
                    "model_calls": { "solver": 1, "verifier": 0, "workers": 0 }
                }),
            )
            .unwrap();
        if apply_late_check {
            append_passing_check(&ledger, sid, &math_v1, "e-1", &claim_sha);
        }
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_PAUSED,
                1,
                &json!({
                    "reason": pause_reason,
                    "leg": 1,
                    "turn": 16,
                    "model_calls_used": 16,
                    "open_items": [{ "kind": "leg_cap", "used": 16, "max": 16 }]
                }),
            )
            .unwrap();
        let events: Vec<Event> = ledger.read_session(sid).unwrap();
        SolveState::from_events(&events)
    }

    #[test]
    fn paused_but_live_finished_handles_late_check_leg_cap_and_approval_needed() {
        let state_lifted = seed_late_check_then_pause(true, "leg_cap");
        let live_lifted = project_live_done(&state_lifted);
        assert_eq!(build_ledger_result_sheet(&state_lifted)["status_line"], "Done");
        assert!(paused_but_live_finished(&state_lifted, live_lifted.as_ref()));

        let state_unchecked = seed_late_check_then_pause(false, "leg_cap");
        let live_unchecked = project_live_done(&state_unchecked);
        assert_eq!(
            build_ledger_result_sheet(&state_unchecked)["status_line"],
            "Done with open items"
        );
        assert!(!paused_but_live_finished(&state_unchecked, live_unchecked.as_ref()));

        let state_approval = seed_late_check_then_pause(true, "approval_needed");
        let live_approval = project_live_done(&state_approval);
        assert!(!paused_but_live_finished(&state_approval, live_approval.as_ref()));
    }

    #[test]
    fn not_done_sheet_evaluates_live_criteria_after_dependency_superseded() {
        let tmp = TempDir::new().unwrap();
        let ledger = Ledger::open(&tmp.path().join("ledger")).unwrap();
        let sid = "s-live-stale-crit";
        let math_v1 = init_verified_setup(&ledger, sid);
        let c7 = append_step_entry(&ledger, sid, &math_v1, "e-7", StepEntryType::Derivation, vec![]);
        append_passing_check(&ledger, sid, &math_v1, "e-7", &c7);
        let c8 = append_step_entry(&ledger, sid, &math_v1, "e-8", StepEntryType::FinalAnswer, vec!["e-7"]);
        append_passing_check(&ledger, sid, &math_v1, "e-8", &c8);

        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_DONE,
                1,
                &json!({
                    "final_entry_id": "e-8",
                    "own_tier": "verified",
                    "effective_tier": "verified",
                    "criteria": [
                        { "id": "final_result_tier", "met": true, "evidence": { "actual": "verified" } },
                        { "id": "closure_verified", "met": true, "evidence": {} }
                    ],
                    "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
                    "status": "finished",
                    "model_calls": { "solver": 1, "verifier": 0, "workers": 0 }
                }),
            )
            .unwrap();

        let events_done: Vec<Event> = ledger.read_session(sid).unwrap();
        let sheet_done = build_ledger_result_sheet(&SolveState::from_events(&events_done));
        assert_eq!(sheet_done["done"], true);
        assert_eq!(sheet_done["criteria"][0]["met"], true);

        // Supersede e-7 -> e-8 becomes stale -> result_sheet reverts to not_done WITH live criteria[0].met == false.
        ledger
            .append_with_hash(
                sid,
                event_kinds::PROOF_SUPERSEDE,
                1,
                &json!({ "entry_id": "e-7", "replaced_by": "e-9" }),
            )
            .unwrap();
        let events_stale: Vec<Event> = ledger.read_session(sid).unwrap();
        let sheet_stale = build_ledger_result_sheet(&SolveState::from_events(&events_stale));
        assert_eq!(sheet_stale["done"], false);
        assert!(
            sheet_stale["status_line"]
                .as_str()
                .unwrap_or("")
                .starts_with("Not done"),
            "got: {sheet_stale}"
        );
        assert_eq!(sheet_stale["criteria"][0]["met"], false, "got: {sheet_stale}");
        assert_eq!(sheet_stale["criteria"][1]["met"], false, "got: {sheet_stale}");

        // Also test superseding the final entry itself -> forces every criterion to met: false.
        ledger
            .append_with_hash(
                sid,
                event_kinds::PROOF_SUPERSEDE,
                1,
                &json!({ "entry_id": "e-8", "replaced_by": "e-10" }),
            )
            .unwrap();
        let events_sup: Vec<Event> = ledger.read_session(sid).unwrap();
        let sheet_sup = build_ledger_result_sheet(&SolveState::from_events(&events_sup));
        assert_eq!(sheet_sup["done"], false);
        assert_eq!(sheet_sup["criteria"][0]["met"], false, "got: {sheet_sup}");
        assert_eq!(sheet_sup["criteria"][0]["evidence"]["actual"], "superseded", "got: {sheet_sup}");
        assert_eq!(sheet_sup["criteria"][1]["met"], false, "got: {sheet_sup}");
    }
}
