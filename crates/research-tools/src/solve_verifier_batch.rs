//! Finish-time target selection, batching, loop counting, and independence helpers
//! shared across in-core and CLI Solve verification.

use super::{
    entry_digest, SolveStepVerdictRecord, ValidatedVerdict, EVENT_VERIFIER_INCOMPLETE,
    SOLVE_VERIFIER_KIND, SOLVE_VERIFIER_MAX_BATCH_SIZE,
};
use crate::policy_preset::SOLVE_VERIFIER_CALLER;
use crate::proof_closure::{closure_entries, topological_order};
use crate::solve_gates::PauseTrigger;
use crate::solve_model::{
    compute_review_independence, event_kinds, DoneCriterionKind, ReviewIndependence, ReviewPolicy,
    ReviewVerdict, RoleModel, SolveEntry, SolveSetup,
};
use crate::solve_setup::is_same_model;
use crate::solve_state::SolveState;
use crate::solve_status::{review_cites_trivial_check, Tier};
use ledger::{Event, Ledger};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use tools::EVENT_SCHEMA_VERSION;

/// Clamp `ledger_query` output strictly to steps and edges inside `closure_ids`.
pub fn clamp_ledger_query_output(value: &mut Value, closure_ids: &BTreeSet<String>) {
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    if let Some(entries) = obj.get_mut("entries").and_then(Value::as_array_mut) {
        entries.retain(|e| {
            e.get("entry_id")
                .and_then(Value::as_str)
                .is_some_and(|id| closure_ids.contains(id))
        });
    }
    if let Some(edges) = obj.get_mut("edges").and_then(Value::as_array_mut) {
        edges.retain(|edge| {
            edge.as_array().is_some_and(|pair| {
                pair.len() == 2
                    && pair[0].as_str().is_some_and(|a| closure_ids.contains(a))
                    && pair[1].as_str().is_some_and(|b| closure_ids.contains(b))
            })
        });
    }
    obj.remove("latest_full_verification_accepted");
    obj.remove("unverified_computations");
    obj.insert("closure_scoped".into(), json!(true));
}

#[allow(clippy::too_many_arguments)]
pub fn persist_solve_verdicts(
    ledger: &Ledger,
    session: &str,
    state: &SolveState,
    verdicts: &[ValidatedVerdict],
    independence: ReviewIndependence,
    verifier_role: &RoleModel,
    model_calls_used: u32,
    raw_blob: &str,
    batch_id: &str,
) -> Result<Vec<SolveStepVerdictRecord>, String> {
    let mut out = Vec::with_capacity(verdicts.len());
    for v in verdicts {
        let entry = state
            .entry(&v.entry_id)
            .ok_or_else(|| format!("step `{}` disappeared before verdict write", v.entry_id))?;
        let entry_sha256 = entry_digest(entry);
        let issues_json: Vec<Value> = v
            .issues
            .iter()
            .map(|i| json!({ "severity": i.severity, "message": i.message }))
            .collect();
        let payload = json!({
            "target_entry_id": v.entry_id,
            "kind": SOLVE_VERIFIER_KIND,
            "batch_id": batch_id,
            "caller": SOLVE_VERIFIER_CALLER,
            "verdict": v.verdict.as_str(),
            "summary": v.summary,
            "counterexample": v.counterexample,
            "issues": issues_json,
            "entry_sha256": entry_sha256,
            "independence": independence,
            "verifier_model": verifier_role.model,
            "verifier_provider": verifier_role.provider,
            "checks_cited": v.checks_cited,
            "model_calls_used": model_calls_used,
            "raw_blob": raw_blob,
        });
        let seq = ledger
            .append_with_hash(
                session,
                event_kinds::PROOF_VERIFICATION,
                EVENT_SCHEMA_VERSION,
                &payload,
            )
            .map_err(|e| format!("failed to append proof.verification: {e}"))?
            .seq;
        out.push(SolveStepVerdictRecord {
            entry_id: v.entry_id.clone(),
            verdict: v.verdict,
            summary: v.summary.clone(),
            counterexample: v.counterexample.clone(),
            issues: issues_json,
            checks_cited: v.checks_cited.clone(),
            entry_sha256,
            event_seq: seq,
        });
    }
    Ok(out)
}

/// Resolve the effective solver `RoleModel`, falling back to latest `session.start`/`session.resume`
/// when `setup.roles.solver` was left blank.
pub fn effective_solver_role(setup: &SolveSetup, events: &[Event]) -> RoleModel {
    if !setup.roles.solver.provider.trim().is_empty() && !setup.roles.solver.model.trim().is_empty() {
        return setup.roles.solver.clone();
    }
    events
        .iter()
        .rev()
        .find_map(|ev| {
            if !matches!(ev.kind.as_str(), "session.start" | "session.resume") {
                return None;
            }
            let p = ev
                .payload
                .get("provider")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let m = ev
                .payload
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            (!p.is_empty() && !m.is_empty()).then(|| RoleModel {
                provider: p.to_string(),
                model: m.to_string(),
            })
        })
        .unwrap_or_else(|| setup.roles.solver.clone())
}

pub fn pause_trigger_json(trigger: PauseTrigger) -> Value {
    json!({
        "reason": trigger.reason,
        "message": trigger.message,
        "open_items": trigger.open_items,
    })
}

/// Count prior Solve verifier loops in `events` to enforce `budgets.max_review_loops` (`solve.md` 5.2).
pub fn count_review_loops(events: &[Event]) -> u32 {
    let mut batches: BTreeSet<String> = BTreeSet::new();
    for ev in events {
        if ev.payload.get("kind").and_then(Value::as_str) != Some(SOLVE_VERIFIER_KIND) {
            continue;
        }
        if ev.kind != EVENT_VERIFIER_INCOMPLETE && ev.kind != event_kinds::PROOF_VERIFICATION {
            continue;
        }
        if let Some(bid) = ev
            .payload
            .get("batch_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            batches.insert(bid.to_string());
        } else if ev.kind == EVENT_VERIFIER_INCOMPLETE {
            batches.insert(format!("inc-{}", ev.seq));
        } else {
            let key = ev
                .payload
                .get("raw_blob")
                .and_then(Value::as_str)
                .map(|b| format!("blob-{b}"))
                .unwrap_or_else(|| format!("seq-{}", ev.seq));
            batches.insert(key);
        }
    }
    u32::try_from(batches.len()).unwrap_or(u32::MAX)
}

fn independence_rank(ind: ReviewIndependence) -> u8 {
    match ind {
        ReviewIndependence::SameModel => 1,
        ReviewIndependence::DifferentModel => 2,
        ReviewIndependence::DifferentProvider => 3,
    }
}

fn has_valid_accepted_review_at(
    state: &SolveState,
    entry: &SolveEntry,
    min_independence: ReviewIndependence,
) -> bool {
    let min_rank = independence_rank(min_independence);
    state.reviews.iter().any(|r| {
        r.target_entry_id == entry.entry_id
            && r.verdict == ReviewVerdict::Accepted
            && match (&entry.entry_sha256, &r.entry_sha256) {
                (Some(e), Some(rv)) => e == rv,
                (None, None) => true,
                _ => false,
            }
            && r.independence.map(independence_rank).unwrap_or(1) >= min_rank
            && !review_cites_trivial_check(state, r)
    })
}

/// Compute target step ids that still need review at finish time (`solve.md` 5.3, D3),
/// using `setup.roles.verifier` as the reviewer model.
pub fn select_finish_review_targets(state: &SolveState, final_entry_id: &str) -> Vec<String> {
    let verifier = state.setup.as_ref().map(|s| &s.roles.verifier);
    select_finish_review_targets_for(state, final_entry_id, verifier)
}

/// Compute target step ids that still need review at finish time for a specific resolved
/// `verifier_role`. Pass `None` for a conservative upper-bound pre-check before resolving runtime
/// verifier transport.
pub fn select_finish_review_targets_for(
    state: &SolveState,
    final_entry_id: &str,
    verifier_role: Option<&RoleModel>,
) -> Vec<String> {
    let Some(setup) = state.setup.as_ref() else {
        return Vec::new();
    };
    if setup.review == ReviewPolicy::Off {
        return Vec::new();
    }
    let closure = closure_entries(&state.entries, &[final_entry_id]);
    let ordered_ids: Vec<String> = match topological_order(&closure) {
        Ok(ids) => ids,
        Err(_) => closure.iter().map(|e| e.entry_id.clone()).collect(),
    };
    let (closure_req, final_req) = required_review_ranks(setup);
    let (same_model, current_independence) = match verifier_role {
        Some(v) => {
            let sm = is_same_model(Some(&setup.roles.solver), Some(v));
            let ind = if sm {
                ReviewIndependence::SameModel
            } else {
                compute_review_independence(&setup.roles.solver, v)
            };
            (sm, ind)
        }
        None => (false, ReviewIndependence::DifferentProvider),
    };
    let max_review_lift = if same_model {
        Tier::ModelAgreedSameModel.ordered_rank().unwrap_or(1)
    } else {
        Tier::ModelAgreed.ordered_rank().unwrap_or(2)
    };

    let mut out = Vec::new();
    for id in ordered_ids {
        let Some(entry) = state.entry(&id) else {
            continue;
        };
        if entry.superseded_by.is_some() {
            continue;
        }
        if setup.review == ReviewPolicy::FinalOnly && entry.entry_id != final_entry_id {
            continue;
        }
        let step_tier = state.tier(&id);
        if step_tier.is_some_and(|t| t.stale) {
            continue;
        }
        let own = step_tier.map_or(Tier::Unchecked, |t| t.own);
        if setup.review == ReviewPolicy::ProseOnly && !entry.claims.is_empty() && own.is_computed()
        {
            continue;
        }
        if matches!(
            own,
            Tier::Given | Tier::Cited | Tier::Failed | Tier::AssumedByModel
        ) {
            continue;
        }
        if has_valid_accepted_review_at(state, entry, current_independence) {
            continue;
        }
        let required = if entry.entry_id == final_entry_id {
            closure_req.max(final_req)
        } else {
            closure_req
        };
        let effective_goal = if own.is_computed() {
            required
        } else {
            required.min(max_review_lift)
        };
        if own.ordered_rank().unwrap_or(0) < effective_goal {
            out.push(id);
        }
    }
    out
}

fn parse_tier_rank(tier_str: &str) -> Option<u8> {
    match tier_str {
        "model_agreed_same_model" => Some(1),
        "model_agreed" | "checked_by_you" => Some(2),
        "checked_numerically" | "numerically_checked" => Some(3),
        "verified" => Some(4),
        _ => None,
    }
}

fn required_review_ranks(setup: &SolveSetup) -> (u8, u8) {
    let default_rank = Tier::ModelAgreed.ordered_rank().unwrap_or(2);
    let mut closure_rank: Option<u8> = None;
    let mut final_rank: Option<u8> = None;
    for c in &setup.done {
        let Some(rank) = c
            .params
            .get("tier")
            .and_then(Value::as_str)
            .and_then(parse_tier_rank)
        else {
            continue;
        };
        match c.kind {
            DoneCriterionKind::ClosureTierAtLeast => {
                closure_rank = Some(closure_rank.map_or(rank, |cur| cur.max(rank)));
            }
            DoneCriterionKind::FinalTierAtLeast => {
                final_rank = Some(final_rank.map_or(rank, |cur| cur.max(rank)));
            }
            _ => {}
        }
    }
    let cr = closure_rank.unwrap_or(default_rank);
    let fr = final_rank.unwrap_or(cr);
    (cr, fr)
}

/// Chunk target step ids into verifier batches of at most 5 steps (`solve.md` 5.2 & 5.3).
pub fn batch_review_targets(targets: &[String]) -> Vec<Vec<String>> {
    targets
        .chunks(SOLVE_VERIFIER_MAX_BATCH_SIZE)
        .map(|chunk| chunk.to_vec())
        .collect()
}
