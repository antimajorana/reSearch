//! Done-checklist evaluation helpers for `solve_finish` (`solve.md` 5.1, rule R15; package S11).

use crate::solve_dropped_deps::{compute_dropped_dependencies, DroppedDependency};
use crate::solve_model::{
    AckKind, CheckOutcome, ClaimForm, CriterionOutcome, DoneCriterion, DoneCriterionKind,
    ReviewVerdict, SolveEntry, SolveReview, SolveSetup, StepEntryType,
};
use crate::solve_own_tier::has_check_receipt;
use crate::solve_state::SolveState;
use crate::solve_status::{
    badge_for_step, claim_sides_identical, is_identity_trivial_check_name, wording, Tier,
};
use crate::solve_tally::{
    extract_review_count_param, tally_reviews_for_entry, DEFAULT_REVIEW_COUNT,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Active (non-superseded) `final_answer` entries or prior `solve.done.final_entry_id` steps
/// that exist outside `final_entry_id`'s dependency closure.
pub fn active_prior_finals_outside_closure(
    state: &SolveState,
    final_entry_id: &str,
    closure_ids: &[String],
) -> Vec<String> {
    let closure_set: BTreeSet<&str> = closure_ids.iter().map(String::as_str).collect();
    let mut prior_done_ids: BTreeSet<&str> = state
        .done_history
        .iter()
        .map(|d| d.final_entry_id.as_str())
        .collect();
    if let Some(d) = state.done.as_ref() {
        prior_done_ids.insert(d.final_entry_id.as_str());
    }
    let mut out = Vec::new();
    for entry in &state.entries {
        if entry.superseded_by.is_some()
            || entry.entry_id == final_entry_id
            || closure_set.contains(entry.entry_id.as_str())
        {
            continue;
        }
        let is_final = entry.entry_type == StepEntryType::FinalAnswer
            || prior_done_ids.contains(entry.entry_id.as_str());
        if is_final {
            out.push(entry.entry_id.clone());
        }
    }
    out
}

fn setup_accepts_same_model(setup: &SolveSetup) -> bool {
    let mut saw_same_model_tier = false;
    for dc in &setup.done {
        if !matches!(
            dc.kind,
            DoneCriterionKind::FinalTierAtLeast | DoneCriterionKind::ClosureTierAtLeast
        ) {
            continue;
        }
        if dc.params.get("require_different_model").and_then(Value::as_bool) == Some(true) {
            return false;
        }
        if dc.params.get("tier").and_then(Value::as_str) == Some("model_agreed_same_model") {
            saw_same_model_tier = true;
        }
    }
    saw_same_model_tier
}

/// Evaluate every [`DoneCriterion`] in `setup.done` against folded ledger state (`solve.md` 5.1, R15).
pub fn evaluate_done_criteria(
    setup: &SolveSetup,
    state: &SolveState,
    final_entry_id: &str,
    closure_ids: &[String],
) -> Result<Vec<CriterionOutcome>, String> {
    let active_closure: Vec<&SolveEntry> = closure_ids
        .iter()
        .filter_map(|id| state.entry(id))
        .filter(|e| e.superseded_by.is_none())
        .collect();
    let re_rooted_finals = active_prior_finals_outside_closure(state, final_entry_id, closure_ids);
    let dropped_deps = compute_dropped_dependencies(state, final_entry_id, closure_ids);
    let unverified_dropped: Vec<&str> = dropped_deps
        .iter()
        .filter(|d| d.requires_verification)
        .map(|d| d.entry_id.as_str())
        .collect();
    let mut outcomes = Vec::with_capacity(setup.done.len());
    for c in &setup.done {
        outcomes.push(eval_one_criterion(
            c,
            setup,
            state,
            final_entry_id,
            &active_closure,
            &re_rooted_finals,
            &dropped_deps,
            &unverified_dropped,
        )?);
    }
    Ok(outcomes)
}

#[allow(clippy::too_many_arguments)]
fn eval_one_criterion(
    c: &DoneCriterion,
    setup: &SolveSetup,
    state: &SolveState,
    final_entry_id: &str,
    active_closure: &[&SolveEntry],
    re_rooted_finals: &[String],
    dropped_deps: &[DroppedDependency],
    unverified_dropped: &[&str],
) -> Result<CriterionOutcome, String> {
    match c.kind {
        DoneCriterionKind::FinalTierAtLeast => {
            let (req_tier, req_diff, min_reviews) = parse_tier_requirement(c)?;
            let actual = state.tier(final_entry_id).map(|t| t.effective).unwrap_or(Tier::Unchecked);
            let met = re_rooted_finals.is_empty()
                && unverified_dropped.is_empty()
                && tier_meets(actual, final_entry_id, req_tier, req_diff, min_reviews, state);
            let mut evidence = json!({
                "kind": "final_tier_at_least",
                "final_entry_id": final_entry_id,
                "required": req_tier,
                "require_different_model": req_diff,
                "min_reviews": min_reviews,
                "actual": actual,
            });
            if let Some(tally) = state
                .entry(final_entry_id)
                .map(|e| tally_reviews_for_entry(state, e, min_reviews))
                .filter(|t| t.total > 0)
            {
                evidence["review_tally"] = json!(tally);
            }
            if !re_rooted_finals.is_empty() {
                evidence["re_rooted_past_active_final"] = json!(re_rooted_finals);
            }
            if !dropped_deps.is_empty() {
                evidence["dropped_dependencies"] = json!(dropped_deps);
            }
            if !unverified_dropped.is_empty() {
                evidence["unverified_dropped_dependencies"] = json!(unverified_dropped);
            }
            Ok(CriterionOutcome { id: c.id.clone(), met, evidence })
        }
        DoneCriterionKind::ClosureTierAtLeast => {
            let (req_tier, req_diff, min_reviews) = parse_tier_requirement(c)?;
            let failing: Vec<Value> = active_closure
                .iter()
                .filter_map(|entry| {
                    let eff = state.tier(&entry.entry_id).map(|t| t.effective).unwrap_or(Tier::Unchecked);
                    (!tier_meets(eff, &entry.entry_id, req_tier, req_diff, min_reviews, state))
                        .then(|| json!({ "entry_id": entry.entry_id, "effective": eff }))
                })
                .collect();
            let mut evidence = json!({
                "kind": "closure_tier_at_least",
                "required": req_tier,
                "require_different_model": req_diff,
                "min_reviews": min_reviews,
                "checked_count": active_closure.len(),
                "below_target": failing,
            });
            if let Some(tally) = state
                .entry(final_entry_id)
                .map(|e| tally_reviews_for_entry(state, e, min_reviews))
                .filter(|t| t.total > 0)
            {
                evidence["review_tally"] = json!(tally);
            }
            if !re_rooted_finals.is_empty() {
                evidence["re_rooted_past_active_final"] = json!(re_rooted_finals);
            }
            if !dropped_deps.is_empty() {
                evidence["dropped_dependencies"] = json!(dropped_deps);
            }
            if !unverified_dropped.is_empty() {
                evidence["unverified_dropped_dependencies"] = json!(unverified_dropped);
            }
            Ok(CriterionOutcome {
                id: c.id.clone(),
                met: re_rooted_finals.is_empty()
                    && unverified_dropped.is_empty()
                    && failing.is_empty(),
                evidence,
            })
        }
        DoneCriterionKind::NamedCheckPassed => {
            let check_name = c
                .params
                .get("check")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("criterion `{}` missing `params.check`", c.id))?;
            let on = c.params.get("on").and_then(Value::as_str).unwrap_or("final");
            let targets: Vec<&SolveEntry> = if on == "all_results" {
                let res: Vec<&SolveEntry> = active_closure
                    .iter()
                    .copied()
                    .filter(|e| matches!(e.entry_type, StepEntryType::Result | StepEntryType::FinalAnswer))
                    .collect();
                if res.is_empty() {
                    state.entry(final_entry_id).into_iter().collect()
                } else {
                    res
                }
            } else {
                state.entry(final_entry_id).into_iter().collect()
            };
            let mut passed_ids = Vec::new();
            let mut missing_entries = Vec::new();
            for entry in &targets {
                if let Some(chk_id) = find_passing_named_check(state, entry, check_name, &setup.math_sha256) {
                    passed_ids.push(json!({ "entry_id": entry.entry_id, "check_id": chk_id }));
                } else {
                    missing_entries.push(entry.entry_id.clone());
                }
            }
            Ok(CriterionOutcome {
                id: c.id.clone(),
                met: !targets.is_empty() && missing_entries.is_empty(),
                evidence: json!({
                    "kind": "named_check_passed",
                    "check": check_name,
                    "on": on,
                    "passed": passed_ids,
                    "missing": missing_entries,
                }),
            })
        }
        DoneCriterionKind::NoOpenFlags => {
            let ignore_same_model = setup_accepts_same_model(setup);
            let mut waived_same_model = false;
            let mut flagged = Vec::new();
            for entry in active_closure {
                let mut entry_flags = badge_for_step(state, &entry.entry_id)
                    .map(|b| b.flags)
                    .unwrap_or_default();
                if ignore_same_model {
                    let before = entry_flags.len();
                    entry_flags.retain(|f| f != wording::FLAG_SAME_MODEL);
                    if entry_flags.len() < before {
                        waived_same_model = true;
                    }
                }
                if let Some(t) = state.tier(&entry.entry_id) {
                    if t.stale && !entry_flags.iter().any(|f| f == "Stale") {
                        entry_flags.push("Stale".into());
                    }
                    if t.effective == Tier::Failed && !entry_flags.iter().any(|f| f == "Failed") {
                        entry_flags.push("Failed".into());
                    }
                }
                if let Some(rev) = latest_active_review(state, entry) {
                    if matches!(rev.verdict, ReviewVerdict::Incomplete | ReviewVerdict::Pending) {
                        let v_str = serde_json::to_string(&rev.verdict).unwrap_or_default();
                        entry_flags.push(format!("Review {}", v_str.trim_matches('"')));
                    }
                }
                if !entry_flags.is_empty() {
                    flagged.push(json!({ "entry_id": entry.entry_id, "flags": entry_flags }));
                }
            }
            let mut evidence = json!({
                "kind": "no_open_flags",
                "open_flags": flagged,
            });
            if waived_same_model {
                evidence["accepted_flags"] = json!([wording::FLAG_SAME_MODEL]);
            }
            Ok(CriterionOutcome {
                id: c.id.clone(),
                met: flagged.is_empty(),
                evidence,
            })
        }
        DoneCriterionKind::UserConfirms => {
            let text = c.params.get("text").and_then(Value::as_str).unwrap_or("");
            let transcribed: Vec<&SolveEntry> = active_closure
                .iter()
                .copied()
                .filter(|e| e.transcription.is_some())
                .collect();
            let (met, unconfirmed, ack_seqs) = if !transcribed.is_empty() {
                let mut missing = Vec::new();
                let mut seqs = Vec::new();
                for entry in transcribed {
                    let matching = state.acks.iter().rfind(|a| {
                        a.kind == AckKind::Transcription
                            && a.entry_id == entry.entry_id
                            && entry.entry_sha256.as_deref() == Some(a.entry_sha256.as_str())
                    });
                    match matching {
                        Some(ack) => seqs.push(ack.seq),
                        None => missing.push(entry.entry_id.clone()),
                    }
                }
                (missing.is_empty(), missing, seqs)
            } else {
                let matching: Vec<u64> = state
                    .acks
                    .iter()
                    .filter(|a| {
                        active_closure.iter().any(|e| {
                            e.entry_id == a.entry_id
                                && e.entry_sha256.as_deref() == Some(a.entry_sha256.as_str())
                        })
                    })
                    .map(|a| a.seq)
                    .collect();
                let missing = if matching.is_empty() {
                    vec![final_entry_id.to_string()]
                } else {
                    Vec::new()
                };
                (!matching.is_empty(), missing, matching)
            };
            Ok(CriterionOutcome {
                id: c.id.clone(),
                met,
                evidence: json!({
                    "kind": "user_confirms",
                    "text": text,
                    "ack_seqs": ack_seqs,
                    "unconfirmed": unconfirmed,
                }),
            })
        }
    }
}

fn find_passing_named_check<'a>(
    state: &'a SolveState,
    entry: &SolveEntry,
    check_name: &str,
    math_sha256: &str,
) -> Option<&'a str> {
    let claim_sha = entry.claim_sha256.as_deref()?;
    state
        .checks
        .iter()
        .rev()
        .find(|chk| {
            if chk.name != check_name
                || chk.outcome != CheckOutcome::Pass
                || chk.math_sha256 != math_sha256
                || chk.claim_sha256 != claim_sha
                || !has_check_receipt(state, chk)
            {
                return false;
            }
            if is_identity_trivial_check_name(&chk.name) {
                if let Some(claim) = entry.claims.get(chk.claim_index) {
                    if claim.form != ClaimForm::Value && claim_sides_identical(state, claim) {
                        return false;
                    }
                }
            }
            true
        })
        .map(|chk| chk.check_id.as_str())
}

fn latest_active_review<'a>(state: &'a SolveState, entry: &SolveEntry) -> Option<&'a SolveReview> {
    state.reviews.iter().rev().find(|r| {
        r.target_entry_id == entry.entry_id
            && (r.entry_sha256.is_none() || r.entry_sha256.as_deref() == entry.entry_sha256.as_deref())
    })
}

fn parse_tier_requirement(c: &DoneCriterion) -> Result<(Tier, bool, u8), String> {
    let raw = c
        .params
        .get("tier")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("criterion `{}` missing `params.tier`", c.id))?;
    let tier = match raw {
        "verified" => Tier::Verified,
        "checked_numerically" => Tier::CheckedNumerically,
        "model_agreed" => Tier::ModelAgreed,
        "checked_by_you" => Tier::CheckedByYou,
        "model_agreed_same_model" => Tier::ModelAgreedSameModel,
        other => return Err(format!("criterion `{}` has unsupported tier `{other}`", c.id)),
    };
    let req_diff = c
        .params
        .get("require_different_model")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let min_reviews = extract_review_count_param(&c.params).unwrap_or(DEFAULT_REVIEW_COUNT);
    Ok((tier, req_diff, min_reviews))
}

fn tier_rank(t: Tier) -> i32 {
    match t {
        Tier::Failed => -1,
        Tier::Stale | Tier::AssumedByModel | Tier::Unchecked => 0,
        Tier::ModelAgreedSameModel => 1,
        Tier::ModelAgreed | Tier::CheckedByYou => 2,
        Tier::CheckedNumerically => 3,
        Tier::Verified | Tier::Given | Tier::Cited => 4,
    }
}

fn tier_meets(
    actual: Tier,
    entry_id: &str,
    required: Tier,
    require_different_model: bool,
    required_quorum: u8,
    state: &SolveState,
) -> bool {
    if tier_rank(actual) < tier_rank(required) {
        return false;
    }
    if matches!(actual, Tier::ModelAgreed | Tier::ModelAgreedSameModel) {
        let Some(entry) = state.entry(entry_id) else {
            return false;
        };
        let own = state.tier(entry_id).map(|t| t.own).unwrap_or(Tier::Unchecked);
        let tally = tally_reviews_for_entry(state, entry, required_quorum);
        let needs_diff = require_different_model || required == Tier::ModelAgreed;
        if matches!(own, Tier::ModelAgreed | Tier::ModelAgreedSameModel) {
            return tally.meets_quorum(needs_diff);
        }
        if tally.total > 0 && actual == Tier::ModelAgreed && require_different_model {
            return tally.meets_quorum(true);
        }
    }
    true
}
