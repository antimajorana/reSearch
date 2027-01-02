//! Tool dispatch, `sympy_eval` outbox harvesting, and D6 repair inspection for `solve_loop`.

use super::{LegContext, SolveLoopConfig, SOLVE_ROUTER_CALLER};
use crate::dispatch::{clip_text, NOT_RUN_CAP_TEXT};
use crate::interaction::{is_human_tool, run_ask_user_tool};
use crate::runner::{Audit, SessionOutcome};
use crate::transport::{CancelToken, ContentBlock, Message, Role};
use research_tools::solve_defs::{SOLVE_FINISH, STEP_RECORD};
use research_tools::solve_exprs::{
    attach_harvest_previews, harvest_from_sympy_result, CheckCanonicalizer,
};
use research_tools::solve_gates::{check_g1_pending_runs, PauseTrigger, SolveGate};
use research_tools::solve_model::{event_kinds, PauseReason, ReceiptRef};
pub(crate) use research_tools::solve_repair::repairable_open_items;
use research_tools::solve_repair::{
    format_repair_round_prompt, repair_budget_headroom, repair_budget_line, repair_round_payload,
    REPAIR_BUDGET_EXHAUSTED,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_steps::run_step_record;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;
use tools::canon::canonical_json;
use tools::{CallOutcome, Router};

pub(super) enum TurnToolOutcome {
    Continue,
    /// The session ends as completed; carries the `session.end` stop reason.
    Completed(&'static str),
    Pause(PauseTrigger),
}

/// D6: a leg or run cap reached while the automatic repair round runs ends the session as
/// completed, so the earlier `solve.done` ("Done with open items") stays the run state.
pub(super) fn repair_cap_reached(ctx: &LegContext, trigger: &PauseTrigger) -> bool {
    ctx.repair_active && matches!(trigger.reason, PauseReason::LegCap | PauseReason::Budget)
}

/// When the session ends with the run Done, record the final model-call count of its
/// `solve.done` (the closing reply and any repair-round calls follow the snapshot at finish), so
/// `solve.done`, the run bar and the top bar agree.
pub(super) fn finalize_done_calls(audit: &mut Audit<'_>) -> Result<(), String> {
    if research_tools::solve_done_calls::finalize_done_model_calls(audit.ledger, audit.session)?.is_some() {
        audit.flush_interleaved()?;
    }
    Ok(())
}

/// Emit `session.end { outcome: "completed" }` and return the matching outcome.
pub(super) fn end_completed(
    audit: &mut Audit<'_>,
    stop_reason: &str,
    total_turns: u32,
    last_turn: u32,
    started: Instant,
) -> Result<SessionOutcome, String> {
    audit.emit(
        "session.end",
        json!({
            "outcome": "completed",
            "stop_reason": stop_reason,
            "num_turns": total_turns,
            "last_turn": last_turn,
            "duration_ms": started.elapsed().as_millis() as u64,
        }),
    )?;
    Ok(SessionOutcome::Completed { turns: total_turns, stop_reason: stop_reason.into() })
}

enum DispatchStep {
    Continue {
        results: Vec<ContentBlock>,
        finished_cleanly: bool,
    },
    Pause(PauseTrigger),
}

struct ToolDispatch {
    is_error: bool,
    content_text: String,
    pause_after: Option<PauseTrigger>,
    finished_cleanly: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_tool_use_turn(
    audit: &mut Audit<'_>,
    router: &Router,
    gate: &Arc<SolveGate>,
    cfg: &SolveLoopConfig<'_>,
    ctx: &mut LegContext,
    turn: u32,
    req_seq: u64,
    content: &[ContentBlock],
) -> Result<TurnToolOutcome, String> {
    let pre_dispatch_pause = gate.check_pause_trigger(audit.session)?;
    let leg_cap_override = pre_dispatch_pause
        .as_ref()
        .is_some_and(|t| t.reason == PauseReason::LegCap);
    let budget_final_turn = pre_dispatch_pause
        .as_ref()
        .is_some_and(|t| t.reason == PauseReason::Budget);

    if leg_cap_override {
        gate.set_leg_start_seq(req_seq);
    }
    let dispatch_res =
        dispatch_solve_tools(audit, router, gate, cfg, ctx, turn, content, budget_final_turn);
    if leg_cap_override {
        gate.set_leg_start_seq(ctx.leg_start_seq);
    }

    match dispatch_res? {
        DispatchStep::Continue { results, finished_cleanly } => {
            ctx.messages.push(Message { role: Role::User, content: results });
            if let Some(trigger) = gate.check_pause_trigger(audit.session)? {
                if finished_cleanly
                    && matches!(trigger.reason, PauseReason::LegCap | PauseReason::Budget)
                {
                    return Ok(TurnToolOutcome::Completed("solve_finish"));
                }
                if repair_cap_reached(ctx, &trigger) {
                    return Ok(TurnToolOutcome::Completed(REPAIR_BUDGET_EXHAUSTED));
                }
                return Ok(TurnToolOutcome::Pause(trigger));
            }
            Ok(TurnToolOutcome::Continue)
        }
        DispatchStep::Pause(trigger) => Ok(TurnToolOutcome::Pause(trigger)),
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_solve_tools(
    audit: &mut Audit<'_>,
    router: &Router,
    gate: &Arc<SolveGate>,
    cfg: &SolveLoopConfig<'_>,
    ctx: &mut LegContext,
    turn: u32,
    content: &[ContentBlock],
    budget_final_turn: bool,
) -> Result<DispatchStep, String> {
    let mut results = Vec::new();
    let mut finished_cleanly = false;
    for block in content {
        let ContentBlock::ToolUse { id, name, input } = block else {
            continue;
        };
        if cfg.cancel.is_some_and(CancelToken::is_cancelled) {
            return Ok(DispatchStep::Pause(PauseTrigger {
                reason: PauseReason::User,
                message: "stopped by user".into(),
                open_items: Vec::new(),
            }));
        }
        let dispatched = if is_human_tool(name) {
            let (is_error, content_text) = run_ask_user_tool(audit, cfg.human, id, input, cfg.cancel)?;
            ToolDispatch { is_error, content_text, pause_after: None, finished_cleanly: false }
        } else if let Some(hooks) = cfg.hooks {
            if let Some(res) =
                hooks.handle_host_tool(audit.ledger, audit.session, name, id, input, cfg.cancel)
            {
                audit.flush_interleaved()?;
                let (is_error, content_text) = res?;
                ToolDispatch { is_error, content_text, pause_after: None, finished_cleanly: false }
            } else {
                dispatch_router_tool(audit, router, cfg, ctx, name, input, budget_final_turn)?
            }
        } else {
            dispatch_router_tool(audit, router, cfg, ctx, name, input, budget_final_turn)?
        };
        if dispatched.finished_cleanly {
            finished_cleanly = true;
        }

        let (clipped, truncated) = clip_text(&dispatched.content_text);
        audit.emit(
            "model.tool_result",
            json!({
                "turn": turn,
                "tool_use_id": id,
                "is_error": dispatched.is_error,
                "text": clipped,
                "truncated": truncated,
            }),
        )?;
        results.push(ContentBlock::ToolResult {
            tool_use_id: id.clone(),
            is_error: dispatched.is_error,
            content: dispatched.content_text,
        });

        if let Some(trigger) = dispatched.pause_after {
            return Ok(DispatchStep::Pause(trigger));
        }
        if let Some(trigger) = gate.check_pause_trigger(audit.session)? {
            // Never drop sibling tool calls in the same response on LegCap or Budget.
            if !matches!(trigger.reason, PauseReason::LegCap | PauseReason::Budget) {
                return Ok(DispatchStep::Pause(trigger));
            }
        }
    }
    Ok(DispatchStep::Continue { results, finished_cleanly })
}

fn dispatch_router_tool(
    audit: &mut Audit<'_>,
    router: &Router,
    cfg: &SolveLoopConfig<'_>,
    ctx: &mut LegContext,
    name: &str,
    input: &Value,
    budget_final_turn: bool,
) -> Result<ToolDispatch, String> {
    if name == SOLVE_FINISH {
        if let Some(hooks) = cfg.hooks {
            let pause = hooks.before_solve_finish(audit.ledger, audit.session, input, cfg.cancel)?;
            audit.flush_interleaved()?;
            if let Some(trigger) = pause {
                return Ok(ToolDispatch {
                    is_error: true,
                    content_text: format!("PAUSED ({}): {}", trigger.reason.as_str(), trigger.message),
                    pause_after: Some(trigger),
                    finished_cleanly: false,
                });
            }
        }
    }
    let prev_epoch = current_sympy_epoch(router, cfg.worker_runtime);
    let is_budget_submission = budget_final_turn
        && matches!(name, STEP_RECORD | SOLVE_FINISH | "ledger_supersede" | "ledger_note");
    if budget_final_turn && !is_budget_submission {
        // Never run non-submission tools after the final budgeted model call: a G4 refusal
        // would increment gate_bounces and could trigger G5, dropping sibling submissions.
        return Ok(ToolDispatch {
            is_error: true,
            content_text: NOT_RUN_CAP_TEXT.to_string(),
            pause_after: None,
            finished_cleanly: false,
        });
    }
    if is_budget_submission {
        let events = audit.ledger.read_session(audit.session).map_err(|e| e.to_string())?;
        let state = SolveState::from_events(&events);
        if let Err(msg) = check_g1_pending_runs(&state, SOLVE_ROUTER_CALLER, name) {
            return Ok(ToolDispatch {
                is_error: true,
                content_text: format!("DENIED: blocked by guardrail G1: {msg}"),
                pause_after: None,
                finished_cleanly: false,
            });
        }
    }
    let outcome = if is_budget_submission
        && name == STEP_RECORD
        && input.get("source_ref").is_some_and(|v| !v.is_null())
    {
        match run_step_record(&cfg.env, audit.ledger, audit.session, SOLVE_ROUTER_CALLER, input) {
            Ok(val) => CallOutcome::Ok(val),
            Err(err) => CallOutcome::Error(err),
        }
    } else if is_budget_submission {
        router.try_call("user", name, input)?
    } else {
        router.try_call(SOLVE_ROUTER_CALLER, name, input)?
    };
    audit.flush_interleaved()?;

    match outcome {
        CallOutcome::Ok(mut val) => {
            if name == "sympy_eval" {
                if let Some(canon) = cfg.canonicalizer {
                    harvest_sympy(audit, &mut val, canon)?;
                }
                if val.get("error").is_none_or(Value::is_null) {
                    let scratch_dir = cfg.env.data_dir.join("sessions").join(audit.session).join("scratch");
                    if scratch_dir.join(research_tools::solve_artifacts::ARTIFACTS_SUBDIR).is_dir() {
                        if let Some(cid) = val.get("tool_call_ref").and_then(Value::as_str).map(str::to_string) {
                            if let Ok(rep) = research_tools::solve_artifacts::harvest_scratch_artifacts(audit.ledger, audit.session, &scratch_dir, &cid, None) {
                                let _ = audit.flush_interleaved();
                                if !rep.harvested.is_empty() {
                                    let items: Vec<Value> = rep.harvested.iter().map(|h| json!({
                                        "artifact_id": h.artifact.artifact_id,
                                        "name": h.artifact.name,
                                        "mime": h.artifact.mime,
                                        "bytes": h.artifact.bytes,
                                    })).collect();
                                    if let Some(obj) = val.as_object_mut() {
                                        obj.insert("artifacts_out".into(), json!(items));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if name == SOLVE_FINISH {
                if let Some(hooks) = cfg.hooks {
                    hooks.after_solve_finish(audit.ledger, audit.session, &val)?;
                }
                ctx.repair_active = false;
                let headroom = if val.get("status").and_then(Value::as_str)
                    == Some("finished_open_items")
                    && !ctx.repair_used
                {
                    repair_headroom_now(audit, ctx)?
                } else {
                    None
                };
                if let Some(headroom) = headroom {
                    if let Some((below_target, unmet_ids)) = repairable_open_items(&val) {
                        ctx.repair_used = true;
                        ctx.repair_active = true;
                        let final_eid = val
                            .get("final_entry_id")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let rp = repair_round_payload(final_eid, &unmet_ids, &below_target);
                        audit
                            .ledger
                            .append_with_hash(
                                audit.session,
                                event_kinds::SOLVE_REPAIR_ROUND,
                                crate::runner::EVENT_VERSION,
                                &rp,
                            )
                            .map_err(|e| format!("failed to append solve.repair_round: {e}"))?;
                        audit.flush_interleaved()?;
                        let prompt = format_repair_round_prompt(
                            &unmet_ids,
                            &below_target,
                            val.get("criteria").unwrap_or(&Value::Null),
                        );
                        ctx.pending_repair_prompt =
                            Some(format!("{prompt}\n{}", repair_budget_line(headroom)));
                    }
                }
            }
            let finished_cleanly = name == SOLVE_FINISH && ctx.pending_repair_prompt.is_none();
            Ok(ToolDispatch {
                is_error: false,
                content_text: canonical_json(&val),
                pause_after: None,
                finished_cleanly,
            })
        }
        CallOutcome::Denied(why) => {
            let pause = (!cfg.cancel.is_some_and(CancelToken::is_cancelled)).then(|| PauseTrigger {
                reason: PauseReason::ApprovalNeeded,
                message: format!("approval needed for `{name}`: {why}"),
                open_items: vec![json!({ "kind": "approval_needed", "tool": name, "reason": why })],
            });
            Ok(ToolDispatch {
                is_error: true,
                content_text: format!("DENIED: {why}"),
                pause_after: pause,
                finished_cleanly: false,
            })
        }
        CallOutcome::Error(why) => {
            let pause = if name == "sympy_eval" && is_worker_restart_error(&why) {
                let events = audit.ledger.read_session(audit.session).map_err(|e| e.to_string())?;
                let state = SolveState::from_events(&events);
                if let Some(rt) = cfg.worker_runtime {
                    if !state.handles.is_empty() {
                        rt.restage_handles(audit.ledger, audit.session, &state.handles)?;
                    }
                }
                let new_epoch = current_sympy_epoch(router, cfg.worker_runtime);
                let epoch_changed = prev_epoch.is_some() && new_epoch != prev_epoch;
                let reason = if epoch_changed {
                    PauseReason::ApprovalNeeded
                } else {
                    PauseReason::WorkerRestarted
                };
                Some(PauseTrigger {
                    reason,
                    message: format!("worker restart during `sympy_eval`: {why}"),
                    open_items: vec![json!({
                        "kind": reason.as_str(),
                        "handles_restaged": state.handles.len(),
                        "detail": why,
                    })],
                })
            } else {
                None
            };
            Ok(ToolDispatch {
                is_error: true,
                content_text: format!("ERROR: {why}"),
                pause_after: pause,
                finished_cleanly: false,
            })
        }
    }
}

/// `Some(headroom)` when the leg and run budgets can still finish a repair round (D6).
fn repair_headroom_now(audit: &Audit<'_>, ctx: &LegContext) -> Result<Option<u64>, String> {
    let events = audit.ledger.read_session(audit.session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let run_start = events.iter().find(|e| e.kind == "session.start").map_or(0, |e| e.seq);
    Ok(repair_budget_headroom(&state, &events, ctx.leg_start_seq, run_start))
}

fn harvest_sympy(
    audit: &mut Audit<'_>,
    val: &mut Value,
    canon: &dyn CheckCanonicalizer,
) -> Result<(), String> {
    let Some(call_id) = val.get("tool_call_ref").and_then(Value::as_str).map(str::to_string) else {
        return Ok(());
    };
    let events = audit.ledger.read_session(audit.session).map_err(|e| e.to_string())?;
    let result_seq = events
        .iter()
        .rev()
        .find(|e| {
            e.kind == event_kinds::TOOL_RESULT
                && e.payload.get("call_id").and_then(Value::as_str) == Some(call_id.as_str())
        })
        .map(|e| e.seq)
        .unwrap_or(audit.last_seq);
    let report = harvest_from_sympy_result(
        audit.ledger,
        audit.session,
        ReceiptRef { call_id, result_seq },
        val,
        canon,
    )?;
    audit.flush_interleaved()?;
    attach_harvest_previews(val, &report);
    Ok(())
}

fn current_sympy_epoch(
    _router: &Router,
    rt: Option<&dyn super::SolveWorkerRuntime>,
) -> Option<u64> {
    rt.and_then(super::SolveWorkerRuntime::worker_epoch)
}

fn is_worker_restart_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    !low.starts_with("invalid arguments")
        && (low.contains("timed out")
            || low.contains("timeout")
            || low.contains("worker exited")
            || low.contains("epoch")
            || low.contains("restarted"))
}
