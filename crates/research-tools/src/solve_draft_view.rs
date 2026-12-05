//! Solve `unverified_draft` view payload and actionable stop-cause synthesis.
//!
//! Separated from `solve_draft.rs` to keep every source module well under the 600-line ceiling.

use super::{clip_chars, SolveDraftProjection, MAX_VIEW_DRAFT_REPLIES, MAX_VIEW_REPLY_CHARS};
use crate::solve_model::{PauseReason, SolveRunStatus};
use crate::solve_state::SolveState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Build the `unverified_draft` payload for `GET /api/sessions/{id}/solve/view`.
///
/// Returns `None` once the run has a live `done: true` result sheet or before any Solve leg ran.
pub fn build_unverified_draft_view(
    state: &SolveState,
    draft: &SolveDraftProjection,
    model_calls_used: u64,
    running: bool,
    result_sheet_done: bool,
) -> Option<Value> {
    if result_sheet_done {
        return None;
    }
    let (selected, omitted) = draft.select_replies(MAX_VIEW_DRAFT_REPLIES, true);
    let counts = draft.effective_tool_counts();
    let total_tools: u64 = counts.values().sum();
    let has_stop = !running
        && (state.last_paused.is_some()
            || draft.last_abort_reason.is_some()
            || draft.last_end_stop_reason.is_some()
            || matches!(state.run_status, SolveRunStatus::Paused(_)));
    if selected.is_empty() && !has_stop && total_tools == 0 {
        return None;
    }

    let stop_cause = synthesize_stop_cause(state, draft, model_calls_used, running);
    let activity = build_activity_json(counts, draft.active_solver_steps());
    let replies_json: Vec<Value> = selected
        .into_iter()
        .map(|r| {
            let full_chars = r.text.chars().count();
            let truncated = full_chars > MAX_VIEW_REPLY_CHARS;
            let text = if truncated {
                clip_chars(&r.text, MAX_VIEW_REPLY_CHARS)
            } else {
                r.text.clone()
            };
            json!({
                "leg": r.leg,
                "seq": r.seq,
                "source": r.source,
                "chars": full_chars,
                "text": text,
                "truncated": truncated,
            })
        })
        .collect();

    Some(json!({
        "status_label": "Unverified draft",
        "notice": "Model prose below has not been recorded as proof steps or checked by the host.",
        "running": running,
        "stop_cause": stop_cause,
        "activity": activity,
        "replies": replies_json,
        "omitted_replies": omitted,
    }))
}

pub(super) fn synthesize_stop_cause(
    state: &SolveState,
    draft: &SolveDraftProjection,
    model_calls_used: u64,
    running: bool,
) -> Value {
    let max_calls = state.setup.as_ref().map(|s| u64::from(s.budgets.max_model_calls));
    let leg_max = state
        .setup
        .as_ref()
        .map(|s| u64::from(s.budgets.max_model_calls_per_leg));
    let budget_exhausted = max_calls.is_some_and(|m| model_calls_used >= m);
    let gates: Vec<String> = draft
        .last_leg_blocks
        .iter()
        .map(|b| b.gate.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let has_g4_budget_block = draft
        .last_leg_blocks
        .iter()
        .any(|b| b.gate == "G4" && b.message.to_ascii_lowercase().contains("budget"));
    let last_block_msg = draft
        .last_leg_blocks
        .iter()
        .rev()
        .find(|b| !b.message.is_empty())
        .map(|b| format!("{}: {}", b.gate, b.message));
    let first_root_block = draft
        .last_leg_blocks
        .iter()
        .find(|b| b.gate != "G5" && !b.message.is_empty())
        .map(|b| format!("{}: {}", b.gate, b.message));

    if running {
        return json!({
            "code": "running",
            "headline": "Run in progress (showing prior unverified draft)",
            "detail": Value::Null,
            "next_action": "Wait for the active leg to finish or pause, or click Stop.",
            "can_raise_budget": false,
            "gates": gates,
            "last_block_message": last_block_msg,
        });
    }

    if let Some(paused) = &state.last_paused {
        if matches!(state.run_status, SolveRunStatus::Paused(_)) {
            let (code, headline, detail, next_action, can_raise) = match paused.reason {
                PauseReason::GateBounces if budget_exhausted || has_g4_budget_block => {
                    let max_disp = max_calls.unwrap_or(model_calls_used);
                    (
                        "budget_and_gate_bounces",
                        format!(
                            "Paused: run budget reached ({model_calls_used} of {max_disp} model calls), followed by repeated blocked tool calls (G5)"
                        ),
                        first_root_block.clone().unwrap_or_else(|| {
                            format!(
                                "Gate G4 blocked further calls at {model_calls_used}/{max_disp}, then Gate G5 paused after repeated blocked calls."
                            )
                        }),
                        "Review the unverified draft below. Raise the full budget cap in Edit setup (Options), then click Continue to record steps into the proof graph.",
                        true,
                    )
                }
                PauseReason::Budget => {
                    let max_disp = max_calls.unwrap_or(model_calls_used);
                    (
                        "budget",
                        format!("Paused: run budget reached ({model_calls_used} of {max_disp} model calls)"),
                        first_root_block.clone().unwrap_or_else(|| {
                            "The full run model-call budget was reached before solve_finish was called.".to_string()
                        }),
                        "Review the unverified draft below. Raise the full budget cap in Edit setup (Options), then click Continue.",
                        true,
                    )
                }
                PauseReason::LegCap => {
                    let leg_disp = leg_max.map(|m| format!(" ({m} per leg)")).unwrap_or_default();
                    (
                        "leg_cap",
                        format!("Paused: per-leg model-call limit reached{leg_disp}"),
                        first_root_block.clone().unwrap_or_else(|| {
                            "This leg reached its per-leg call cap before solve_finish was called.".to_string()
                        }),
                        "Click Continue to start the next leg with this prior draft preserved in the resume brief.",
                        false,
                    )
                }
                PauseReason::GateBounces => (
                    "gate_bounces",
                    "Paused: repeated blocked tool calls (G5)".to_string(),
                    first_root_block
                        .clone()
                        .or_else(|| last_block_msg.clone())
                        .unwrap_or_else(|| "Consecutive tool calls were blocked by Solve gates.".to_string()),
                    "Review the stop detail and unverified draft below, then click Continue to record progress with step_record.",
                    false,
                ),
                PauseReason::VerificationStuck => (
                    "verification_stuck",
                    "Paused: verification is not progressing (G6)".to_string(),
                    "Repeated review rejections or failed checks paused automatic retries.".to_string(),
                    "Inspect the failed or rejected steps, adjust setup or supply a correction note, and click Continue.",
                    false,
                ),
                PauseReason::ApprovalNeeded => (
                    "approval_needed",
                    "Paused: tool approval needed".to_string(),
                    "A tool call requires approval before execution.".to_string(),
                    "Approve or deny the pending request, then click Continue.",
                    false,
                ),
                PauseReason::WorkerRestarted => (
                    "worker_restarted",
                    "Paused: calculation worker restarted".to_string(),
                    "The isolated Python worker restarted during the leg.".to_string(),
                    "Click Continue to re-stage saved handles and resume.",
                    false,
                ),
                PauseReason::User => (
                    "user",
                    "Paused: stopped by you".to_string(),
                    "The leg stopped before solve_finish was recorded.".to_string(),
                    "Review the unverified draft below, or click Continue when ready.",
                    false,
                ),
                PauseReason::Interrupted | PauseReason::TransportError => (
                    "interrupted",
                    "Interrupted before finishing".to_string(),
                    draft
                        .last_abort_reason
                        .clone()
                        .unwrap_or_else(|| "The connection or CLI turn ended before completion.".to_string()),
                    "Review the unverified draft below, then click Retry or Continue to resume.",
                    false,
                ),
            };
            return json!({
                "code": code,
                "headline": headline,
                "detail": detail,
                "next_action": next_action,
                "can_raise_budget": can_raise,
                "gates": gates,
                "last_block_message": last_block_msg,
            });
        }
    }

    if let Some(abort) = &draft.last_abort_reason {
        let can_raise = budget_exhausted;
        return json!({
            "code": "aborted",
            "headline": if budget_exhausted {
                format!(
                    "Stopped at run budget ({model_calls_used} of {} model calls)",
                    max_calls.unwrap_or(model_calls_used)
                )
            } else {
                "Stopped before finishing".to_string()
            },
            "detail": abort,
            "next_action": if can_raise {
                "Review the unverified draft below. Raise the full budget cap in Edit setup (Options), then click Continue."
            } else {
                "Review the unverified draft below, then click Retry or Continue."
            },
            "can_raise_budget": can_raise,
            "gates": gates,
            "last_block_message": last_block_msg,
        });
    }

    let headline = if budget_exhausted {
        format!(
            "Stopped: run budget reached ({model_calls_used} of {} model calls) without solve_finish",
            max_calls.unwrap_or(model_calls_used)
        )
    } else {
        "Stopped before finishing (no solve_finish recorded)".to_string()
    };
    json!({
        "code": "ended_without_finish",
        "headline": headline,
        "detail": first_root_block.or(last_block_msg.clone()),
        "next_action": if budget_exhausted {
            "Review the unverified draft below. Raise the full budget cap in Edit setup (Options), then click Continue."
        } else {
            "Review the unverified draft below, or click Continue to record steps and finish."
        },
        "can_raise_budget": budget_exhausted,
        "gates": gates,
        "last_block_message": last_block_msg,
    })
}

fn build_activity_json(counts: &BTreeMap<String, u64>, solver_steps: usize) -> Value {
    let arxiv = *counts.get("arxiv_search").unwrap_or(&0);
    let lit = *counts.get("literature_search").unwrap_or(&0);
    let sympy = *counts.get("sympy_eval").unwrap_or(&0);
    let step_req = *counts.get("step_record").unwrap_or(&0);
    let check_req = *counts.get("check_run").unwrap_or(&0);
    let finish_req = *counts.get("solve_finish").unwrap_or(&0);
    let summary = format_activity_summary(arxiv, lit, sympy, solver_steps);
    json!({
        "arxiv_search": arxiv,
        "literature_search": lit,
        "sympy_eval": sympy,
        "step_record": step_req,
        "check_run": check_req,
        "solve_finish": finish_req,
        "solver_steps": solver_steps,
        "total_search_calls": arxiv.saturating_add(lit),
        "summary": summary,
    })
}

pub(super) fn format_activity_summary(
    arxiv: u64,
    lit: u64,
    sympy: u64,
    solver_steps: usize,
) -> String {
    let mut parts = Vec::new();
    if arxiv > 0 {
        parts.push(format!("{arxiv} arxiv_search"));
    }
    if lit > 0 {
        parts.push(format!("{lit} literature_search"));
    }
    if sympy > 0 {
        parts.push(format!("{sympy} sympy_eval"));
    }
    let noun = if solver_steps == 1 { "step" } else { "steps" };
    if !parts.is_empty() || solver_steps > 0 {
        parts.push(format!("{solver_steps} recorded proof {noun}"));
    }
    parts.join(" · ")
}
