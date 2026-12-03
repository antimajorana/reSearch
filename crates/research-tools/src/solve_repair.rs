//! Shared Solve automatic repair-round eligibility and prompt formatting (`M6`).
//!
//! Used by both the in-house Solve loop (`agent::solve_loop_tools`) and the MCP/CLI
//! `solve_finish` & post-turn repair continuation paths (`solve_done`, `desktop-server`) so
//! every route gets the same automatic repair round on repairable `finished_open_items`.

use crate::run_budget::{count_model_calls, RunScope};
use crate::solve_model::{event_kinds, ReviewPolicy};
use crate::solve_state::SolveState;
use ledger::Event;
use serde_json::{json, Value};

/// Model calls a repair round needs before it may start (D6: "inside the remaining budget"):
/// a compute turn, a `step_record` turn, a supersede turn and the closing `solve_finish` turn.
pub const REPAIR_MIN_SOLVER_CALLS: u64 = 4;

/// `session.end` stop reason when the leg or run cap ends a repair round: the run stays
/// "Done with open items" instead of pausing.
pub const REPAIR_BUDGET_EXHAUSTED: &str = "repair_budget_exhausted";

fn is_user_only_flag(flag: &str) -> bool {
    let f = flag.trim();
    f == "same model"
        || f == "transcription unconfirmed"
        || (f.starts_with("rests on ") && f.contains("assumption"))
}

fn is_user_only_tier_gap(effective: &str, required: &str, req_diff: bool) -> bool {
    effective == "assumed_by_model"
        || (effective == "model_agreed_same_model" && required == "model_agreed" && req_diff)
}

/// Whether the session ledger already contains a `solve.repair_round` event.
pub fn has_repair_round(events: &[Event]) -> bool {
    events.iter().any(|e| e.kind == event_kinds::SOLVE_REPAIR_ROUND)
}

/// Model calls left before the run cap or the leg cap pauses the run (the smaller of the two).
pub fn repair_headroom(
    state: &SolveState,
    events: &[Event],
    leg_start_seq: u64,
    run_start_seq: u64,
) -> u64 {
    let budgets = state.setup.as_ref().map(|s| s.budgets).unwrap_or_default();
    let run_used = count_model_calls(events, RunScope::AfterSeq(run_start_seq));
    let leg_used = count_model_calls(events, RunScope::AfterSeq(leg_start_seq));
    let run_left = u64::from(budgets.max_model_calls).saturating_sub(run_used);
    let leg_left = u64::from(budgets.max_model_calls_per_leg).saturating_sub(leg_used);
    run_left.min(leg_left)
}

/// Calls a repair round needs: [`REPAIR_MIN_SOLVER_CALLS`] plus one verifier call when the
/// setup asks for a finish review.
pub fn repair_min_calls(state: &SolveState) -> u64 {
    let review = state.setup.as_ref().map_or(ReviewPolicy::Off, |s| s.review);
    REPAIR_MIN_SOLVER_CALLS + u64::from(review != ReviewPolicy::Off)
}

/// `Some(headroom)` when the remaining budget can finish a repair round; `None` means skip the
/// round and keep "Done with open items" (no silent extra spending, D6).
pub fn repair_budget_headroom(
    state: &SolveState,
    events: &[Event],
    leg_start_seq: u64,
    run_start_seq: u64,
) -> Option<u64> {
    let headroom = repair_headroom(state, events, leg_start_seq, run_start_seq);
    (headroom >= repair_min_calls(state)).then_some(headroom)
}

/// Budget reminder appended to the repair prompt so the solver knows when to call `solve_finish`.
pub fn repair_budget_line(headroom: u64) -> String {
    format!(
        "Budget: {headroom} model calls remain before the cap. Call `solve_finish` before they run \
         out; otherwise the run stops as \"Done with open items\"."
    )
}

/// Inspect `solve_finish` criteria; returns `None` when every unmet item can only be cleared by
/// the user (`assumed_by_model`, `same model`, or `user_confirms`), skipping the repair round.
pub fn repairable_open_items(finish_val: &Value) -> Option<(Vec<String>, Vec<String>)> {
    let criteria = finish_val.get("criteria").and_then(Value::as_array)?;
    let mut unmet_ids = Vec::new();
    let mut below_target = Vec::new();
    let mut any_solver_repairable = false;

    for crit in criteria {
        if crit.get("met").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let cid = crit.get("id").and_then(Value::as_str).unwrap_or("criterion");
        unmet_ids.push(cid.to_string());
        let ev = crit.get("evidence").unwrap_or(&Value::Null);
        let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("");
        let has_reroot = ev
            .get("re_rooted_past_active_final")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());

        let user_only = match kind {
            "user_confirms" => true,
            "no_open_flags" => ev
                .get("open_flags")
                .and_then(Value::as_array)
                .is_some_and(|rows| {
                    !rows.is_empty()
                        && rows.iter().all(|row| {
                            row.get("flags")
                                .and_then(Value::as_array)
                                .is_some_and(|fs| {
                                    !fs.is_empty()
                                        && fs.iter().all(|f| f.as_str().is_some_and(is_user_only_flag))
                                })
                        })
                }),
            "closure_tier_at_least" => {
                let req = ev.get("required").and_then(Value::as_str).unwrap_or("");
                let req_diff = ev
                    .get("require_different_model")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let items = ev.get("below_target").and_then(Value::as_array);
                let mut all_user_only = !has_reroot && items.is_some_and(|a| !a.is_empty());
                if let Some(arr) = items {
                    for row in arr {
                        let eid = row.get("entry_id").and_then(Value::as_str).unwrap_or("");
                        let eff = row.get("effective").and_then(Value::as_str).unwrap_or("");
                        if !eid.is_empty() && !below_target.iter().any(|s| s == eid) {
                            below_target.push(eid.to_string());
                        }
                        if !is_user_only_tier_gap(eff, req, req_diff) {
                            all_user_only = false;
                        }
                    }
                }
                all_user_only
            }
            "final_tier_at_least" => {
                let req = ev.get("required").and_then(Value::as_str).unwrap_or("");
                let req_diff = ev
                    .get("require_different_model")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let actual = ev.get("actual").and_then(Value::as_str).unwrap_or("");
                if let Some(eid) = ev.get("final_entry_id").and_then(Value::as_str) {
                    if !eid.is_empty() && !below_target.iter().any(|s| s == eid) {
                        below_target.push(eid.to_string());
                    }
                }
                !has_reroot && is_user_only_tier_gap(actual, req, req_diff)
            }
            _ => false,
        };
        if !user_only {
            any_solver_repairable = true;
        }
    }

    if any_solver_repairable {
        // The final's tier is capped by its weakest dependency (`rests_on.weakest`): name it so
        // the solver repairs that step instead of re-recording a final that still rests on it.
        let weakest = finish_val.pointer("/rests_on/weakest").and_then(Value::as_array);
        for row in weakest.into_iter().flatten() {
            let eid = row.get("entry_id").and_then(Value::as_str).unwrap_or("");
            let tier = row.get("tier").and_then(Value::as_str).unwrap_or("");
            let user_only = tier.to_ascii_lowercase().contains("assumed");
            if !eid.is_empty() && !user_only && !below_target.iter().any(|s| s == eid) {
                below_target.push(eid.to_string());
            }
        }
    }
    any_solver_repairable.then_some((below_target, unmet_ids))
}

/// Build the ledger payload for a `solve.repair_round` event.
pub fn repair_round_payload(
    final_entry_id: &str,
    unmet_ids: &[String],
    below_target: &[String],
) -> Value {
    json!({
        "final_entry_id": final_entry_id,
        "unmet_criteria": unmet_ids,
        "below_target": below_target,
    })
}

/// Format the canonical `<solve_repair_round>` directive shared across in-core and CLI routes.
pub fn format_repair_round_prompt(
    unmet_ids: &[String],
    below_target: &[String],
    criteria: &Value,
) -> String {
    let below_text = if below_target.is_empty() {
        "none listed".to_string()
    } else {
        below_target.join(", ")
    };
    format!(
        "<solve_repair_round>\n`solve_finish` reported `finished_open_items` \
        (unmet criteria: {}; steps below target: {}). \
        You have one automatic repair round inside remaining budget to repair the \
        unmet steps (save independent LHS/RHS handles via `save_expr` in `sympy_eval`, \
        record a step with real non-trivial `claims` so host auto-checks run, supersede flawed \
        or unchecked steps via `ledger_supersede`) and call `solve_finish` again. \
        When a listed step is a dependency that caps the final's tier, supersede that dependency \
        with a checked `correction`; re-recording the final alone cannot raise its tier. \
        The `final_answer` itself must carry `claims` (for example the corrected value as an \
        equation claim): a claim-less `final_answer` stays Unchecked even when every dependency \
        is Verified. To replace it, record a new `final_answer` (or `correction`) with `claims` \
        and supersede the old final; a `result` step cannot replace a final. \
        DO NOT drop dependencies, omit active steps or model assumptions from the \
        dependency closure, or re-root a new `final_answer` around an active earlier \
        final answer without explicitly superseding it via `ledger_supersede`.\n\
        Criteria detail: {}\n</solve_repair_round>",
        unmet_ids.join(", "),
        below_text,
        criteria,
    )
}

#[cfg(test)]
#[path = "solve_repair_tests.rs"]
mod tests;
