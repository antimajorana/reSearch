//! Solve workflow progress gates:
//! - Prevents unbounded `arxiv_search` / `literature_search` loops without recording steps (`step_record`).
//! - Allows `step_record` to land at a G4 leg/run cap while within the actual budget (no G5).
//! - Preserves G4 (`budget` / `leg_cap`) as the primary pause reason when G5 bounces follow cap exhaustion.

use super::{detect_g4_budget, detect_g5_gate_bounces, PauseTrigger};
use crate::policy_preset::{SOLVE_CHECK_CALLER, SOLVE_VERIFIER_CALLER};
use crate::run_budget::{count_model_calls, RunScope};
use crate::solve_model::{event_kinds, PauseReason, ReceiptProcess, StepOrigin};
use crate::solve_state::SolveState;
use ledger::Event;
use serde_json::Value;
use std::collections::BTreeSet;
use std::time::Duration;

/// Maximum executed literature search calls allowed in a leg before requiring a solver `step_record`.
pub const MAX_SEARCHES_WITHOUT_STEP: usize = 6;
/// Tighter search allowance on a resumed leg when prior legs already searched extensively with 0 steps.
pub const MAX_RESUME_SEARCHES_WITHOUT_ANY_STEP: usize = 2;

pub fn is_literature_search_tool(tool_id: &str) -> bool {
    matches!(tool_id, "arxiv_search" | "literature_search")
}

/// Prevent unbounded search-without-writing loops in Solve (`solve/1`).
///
/// Counts non-blocked, non-denied solver `arxiv_search` / `literature_search` calls (both
/// completed receipts and in-flight `tool.request` events, deduplicated by `call_id`) since
/// the latest solver `step_record`. Once the cap is reached, refuses further literature searches
/// under Gate G1 while leaving `step_record`, `sympy_eval`, `check_run`, `read_paper_lines`,
/// `search_paper_passages`, and `solve_finish` available. Recording any solver step resets the count.
pub fn check_search_without_steps(
    state: &SolveState,
    events: &[Event],
    caller: &str,
    tool_id: &str,
    leg_start_seq: u64,
    current_call_id: Option<&str>,
) -> Result<(), String> {
    if matches!(caller, SOLVE_CHECK_CALLER | SOLVE_VERIFIER_CALLER | "user")
        || !is_literature_search_tool(tool_id)
    {
        return Ok(());
    }
    let last_solver_step_seq = state
        .entries
        .iter()
        .filter(|e| !matches!(e.origin, Some(StepOrigin::Setup | StepOrigin::Given | StepOrigin::User)))
        .map(|e| e.seq)
        .max()
        .unwrap_or(0);
    let mut excluded_ids: BTreeSet<&str> = events
        .iter()
        .filter(|e| matches!(e.kind.as_str(), event_kinds::GUARDRAIL_BLOCKED | "tool.denied"))
        .filter_map(|e| e.payload.get("call_id").and_then(Value::as_str))
        .collect();
    if let Some(cid) = current_call_id.filter(|s| !s.is_empty()) {
        excluded_ids.insert(cid);
    }

    let leg_watermark = last_solver_step_seq.max(leg_start_seq);
    let mut leg_ids: BTreeSet<String> = BTreeSet::new();
    let mut run_ids: BTreeSet<String> = BTreeSet::new();
    for receipt in state.receipts.values() {
        if !is_literature_search_tool(&receipt.tool) {
            continue;
        }
        if matches!(receipt.process, Some(ReceiptProcess::Verifier | ReceiptProcess::Check)) {
            continue;
        }
        if excluded_ids.contains(receipt.call_id.as_str()) {
            continue;
        }
        if receipt.result_seq > last_solver_step_seq {
            run_ids.insert(receipt.call_id.clone());
        }
        if receipt.result_seq > leg_watermark {
            leg_ids.insert(receipt.call_id.clone());
        }
    }
    for ev in events {
        if ev.kind != event_kinds::TOOL_REQUEST {
            continue;
        }
        let ev_caller = ev.payload.get("caller").and_then(Value::as_str).unwrap_or("");
        if matches!(ev_caller, SOLVE_CHECK_CALLER | SOLVE_VERIFIER_CALLER | "user") {
            continue;
        }
        let Some(tool) = ev.payload.get("tool").and_then(Value::as_str) else {
            continue;
        };
        if !is_literature_search_tool(tool) {
            continue;
        }
        let cid = ev
            .payload
            .get("call_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if cid.is_some_and(|c| excluded_ids.contains(c)) {
            continue;
        }
        let key = cid
            .map(str::to_string)
            .unwrap_or_else(|| format!("seq:{}", ev.seq));
        if ev.seq > last_solver_step_seq {
            run_ids.insert(key.clone());
        }
        if ev.seq > leg_watermark {
            leg_ids.insert(key);
        }
    }

    let leg_searches = leg_ids.len();
    let run_searches = run_ids.len();
    let limit = if last_solver_step_seq == 0
        && run_searches > leg_searches
        && run_searches >= MAX_SEARCHES_WITHOUT_STEP
    {
        MAX_RESUME_SEARCHES_WITHOUT_ANY_STEP
    } else {
        MAX_SEARCHES_WITHOUT_STEP
    };

    if leg_searches >= limit {
        return Err(format!(
            "{leg_searches} literature search call(s) (`arxiv_search`/`literature_search`) ran without \
             recording a proof step ({run_searches} total since the last recorded step); record your \
             current findings, hypotheses, or partial derivation via `step_record` before calling \
             `{tool_id}` again"
        ));
    }
    Ok(())
}

/// Whether `step_record` may pass a G4 `LegCap`/`Budget` refusal on the closing call so partial
/// work is recorded durably instead of lost at the cap (never allowed once G5 is active or once
/// actual non-reserved calls already exceed the cap).
pub(crate) fn step_record_allowed_at_cap(
    state: &SolveState,
    raw_events: &[Event],
    leg_start_seq: u64,
    run_start_seq: u64,
) -> bool {
    if detect_g5_gate_bounces(state).is_some() {
        return false;
    }
    let budgets = state.setup.as_ref().map(|s| s.budgets).unwrap_or_default();
    let total = count_model_calls(raw_events, RunScope::AfterSeq(run_start_seq));
    let leg = count_model_calls(raw_events, RunScope::AfterSeq(leg_start_seq));
    total <= u64::from(budgets.max_model_calls) && leg <= u64::from(budgets.max_model_calls_per_leg)
}

/// Prefer G4 (`budget` / `leg_cap`) over G5 (`gate_bounces`) when both are active, so budget
/// exhaustion is never masked as generic `gate_bounces`, while keeping G5 open_items attached.
pub(crate) fn prioritize_pause_triggers(
    state: &SolveState,
    events: &[Event],
    leg_start_seq: u64,
    run_start_seq: u64,
    elapsed: Duration,
    g6: Option<PauseTrigger>,
    staged_budget: Option<PauseTrigger>,
) -> Option<PauseTrigger> {
    let g5 = detect_g5_gate_bounces(state);
    let g4 = staged_budget.or_else(|| detect_g4_budget(state, events, leg_start_seq, run_start_seq, elapsed));
    match (g4, g5) {
        (Some(mut budget_trig), Some(bounce_trig))
            if matches!(budget_trig.reason, PauseReason::Budget | PauseReason::LegCap) =>
        {
            budget_trig
                .message
                .push_str("; repeated blocked tool calls followed (G5)");
            budget_trig.open_items.extend(bounce_trig.open_items);
            Some(budget_trig)
        }
        (g4_opt, g5_opt) => g5_opt.or(g6).or(g4_opt),
    }
}
