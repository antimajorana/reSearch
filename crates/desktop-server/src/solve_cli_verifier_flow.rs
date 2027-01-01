//! Verdict collection, batched finish review, `review_steps`, and HTTP route dispatch for
//! Solve CLI Verifier (`#22`).

use super::{
    resolve_solve_verifier, run_cli_solve_verifier_batch, CliVerifierTarget, SolveVerifierRoute,
    VERIFIER_EVENT_VERSION,
};
use crate::approver::UiApprover;
use crate::routes_session::{bad, internal};
use crate::solve_workers::{run_solve_review_with_deps, DesktopIsolatedWorkerFactory};
use crate::state::{DesktopState, UiSettings};
use agent::verifier_loop::{
    batch_review_targets, count_review_loops, select_finish_review_targets_for,
    FinishReviewSummary, SolveReviewOutcome, EVENT_VERIFIER_INCOMPLETE, SOLVE_VERIFIER_KIND,
};
use agent::verifier_tools::IsolatedWorkerFactory;
use agent::CancelToken;
use cli_route::{StopHandle, TurnEnd, TurnReport};
use ledger::Ledger;
use research_tools::policy_preset::SOLVE_VERIFIER_CALLER;
use research_tools::solve_gates::detect_g6_verification_stuck;
use research_tools::solve_model::{event_kinds, ReviewIndependence, SolveSetup};
use research_tools::solve_state::SolveState;
use research_tools::solve_verifier_core::{
    pause_trigger_json, SolveStepVerdictRecord, VerificationVerdict,
};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tools::Approver;

#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_batch_outcome(
    ledger: &Ledger,
    session_id: &str,
    before_seq: u64,
    batch_id: &str,
    audit_session: &str,
    prompt_blob: &str,
    targets: Vec<String>,
    target: &CliVerifierTarget,
    independence: ReviewIndependence,
    was_cancelled: bool,
    turn_res: Result<TurnReport, String>,
) -> Result<SolveReviewOutcome, String> {
    let after_events = ledger
        .read_session(session_id)
        .map_err(|e| format!("failed to re-read session `{session_id}`: {e}"))?;
    let mut by_entry: HashMap<String, SolveStepVerdictRecord> = HashMap::new();
    for ev in after_events.iter().filter(|e| e.seq > before_seq) {
        if ev.kind != event_kinds::PROOF_VERIFICATION {
            continue;
        }
        if ev.payload.get("batch_id").and_then(Value::as_str) != Some(batch_id) {
            continue;
        }
        let Some(eid) = ev.payload.get("target_entry_id").and_then(Value::as_str) else {
            continue;
        };
        let verdict = match ev.payload.get("verdict").and_then(Value::as_str) {
            Some("accepted") => VerificationVerdict::Accepted,
            Some("rejected") => VerificationVerdict::Rejected,
            _ => continue,
        };
        let record = SolveStepVerdictRecord {
            entry_id: eid.to_string(),
            verdict,
            summary: ev.payload.get("summary").and_then(Value::as_str).unwrap_or("").to_string(),
            counterexample: ev.payload.get("counterexample").and_then(Value::as_str).map(str::to_string),
            issues: ev.payload.get("issues").and_then(Value::as_array).cloned().unwrap_or_default(),
            checks_cited: ev
                .payload
                .get("checks_cited")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
            entry_sha256: ev.payload.get("entry_sha256").and_then(Value::as_str).unwrap_or("").to_string(),
            event_seq: ev.seq,
        };
        by_entry.insert(eid.to_string(), record);
    }

    if targets.iter().all(|tid| by_entry.contains_key(tid)) {
        let verdicts = targets
            .iter()
            .filter_map(|tid| by_entry.remove(tid))
            .collect();
        let after_state = SolveState::from_events(&after_events);
        let stuck = detect_g6_verification_stuck(&after_state, &after_events).map(pause_trigger_json);
        return Ok(SolveReviewOutcome::Completed {
            verdicts,
            independence,
            verifier_role: target.role.clone(),
            model_calls_used: 1,
            worker_spawned: true,
            verification_stuck: stuck,
        });
    }

    if was_cancelled || matches!(&turn_res, Ok(r) if r.end == TurnEnd::Stopped) {
        let _ = ledger.append_with_hash(
            session_id,
            "verifier.cancelled",
            VERIFIER_EVENT_VERSION,
            &json!({
                "kind": SOLVE_VERIFIER_KIND,
                "batch_id": batch_id,
                "caller": SOLVE_VERIFIER_CALLER,
                "target_entry_ids": targets,
                "model_calls_used": 1,
                "audit_session": audit_session,
            }),
        );
        return Err("Solve review cancelled.".into());
    }

    let reason = match turn_res {
        Ok(r) => match r.end {
            TurnEnd::Completed { exit_code: Some(0), init_verified: true } => {
                "CLI verifier ended without calling `report_verdict` for all target steps".to_string()
            }
            TurnEnd::Completed { exit_code, init_verified } => {
                format!("CLI verifier ended unexpectedly (exit_code={exit_code:?}, init_verified={init_verified})")
            }
            TurnEnd::Aborted(why) => format!("CLI verifier aborted: {why}"),
            TurnEnd::Stopped => "turn stopped by the user".to_string(),
        },
        Err(err) => err,
    };

    let seq = ledger
        .append_with_hash(
            session_id,
            EVENT_VERIFIER_INCOMPLETE,
            VERIFIER_EVENT_VERSION,
            &json!({
                "kind": SOLVE_VERIFIER_KIND,
                "batch_id": batch_id,
                "caller": SOLVE_VERIFIER_CALLER,
                "target_entry_ids": targets,
                "provider": target.role.provider,
                "model": target.role.model,
                "model_calls_used": 1,
                "max_model_calls": 1,
                "reason": reason,
                "audit_session": audit_session,
                "raw_blob": prompt_blob,
            }),
        )
        .map_err(|e| format!("failed to record {EVENT_VERIFIER_INCOMPLETE}: {e}"))?
        .seq;

    Ok(SolveReviewOutcome::Incomplete {
        target_entry_ids: targets,
        independence,
        verifier_role: target.role.clone(),
        model_calls_used: 1,
        reason,
        event_seq: seq,
        worker_spawned: true,
    })
}

pub fn run_cli_finish_review_batches(
    state: &Arc<DesktopState>,
    research: &Arc<ResearchEnv>,
    session_id: &str,
    target: &CliVerifierTarget,
    final_entry_id: &str,
    stop: Option<&StopHandle>,
    cancel: Option<&CancelToken>,
) -> Result<FinishReviewSummary, String> {
    let ledger = state.open_ledger()?;
    let events = ledger.read_session(session_id).map_err(|e| e.to_string())?;
    let folded = SolveState::from_events(&events);
    let max_loops = folded.setup.as_ref().map(|s| s.budgets.max_review_loops).unwrap_or(6);
    let mut used_loops = count_review_loops(&events);
    let targets = select_finish_review_targets_for(&folded, final_entry_id, Some(&target.role));
    let batches = batch_review_targets(&targets);

    let mut outcomes = Vec::new();
    let mut skipped_due_to_cap = 0usize;
    let mut verification_stuck = None;
    for (idx, batch) in batches.into_iter().enumerate() {
        if used_loops >= max_loops {
            skipped_due_to_cap += batch.len();
            continue;
        }
        let outcome = run_cli_solve_verifier_batch(
            state,
            research,
            session_id,
            target,
            &batch,
            idx as u32 + 1,
            stop,
            cancel,
        )?;
        used_loops += 1;
        if let SolveReviewOutcome::Completed { verification_stuck: Some(ref stuck), .. } = outcome {
            verification_stuck = Some(stuck.clone());
            outcomes.push(outcome);
            break;
        }
        outcomes.push(outcome);
    }

    Ok(FinishReviewSummary {
        batches_run: u32::try_from(outcomes.len()).unwrap_or(u32::MAX),
        skipped_due_to_cap,
        outcomes,
        verification_stuck,
    })
}

pub fn handle_cli_review_steps(
    state: &Arc<DesktopState>,
    research: &Arc<ResearchEnv>,
    session_id: &str,
    target: &CliVerifierTarget,
    args: &Value,
    cancel: Option<&CancelToken>,
) -> Result<Value, String> {
    let raw_ids = args
        .get("entry_ids")
        .and_then(Value::as_array)
        .ok_or("`entry_ids` must be an array of 1 to 5 step IDs")?;
    let mut entry_ids = Vec::with_capacity(raw_ids.len());
    for v in raw_ids {
        let s = v.as_str().ok_or("each item in `entry_ids` must be a string")?.trim();
        entry_ids.push(s.to_string());
    }
    let ledger = state.open_ledger()?;
    let events = ledger.read_session(session_id).map_err(|e| e.to_string())?;
    let folded = SolveState::from_events(&events);
    let max_loops = folded.setup.as_ref().map(|s| s.budgets.max_review_loops).unwrap_or(6);
    let used_loops = count_review_loops(&events);
    if used_loops >= max_loops {
        return Err(format!(
            "review loop cap reached ({used_loops} / {max_loops}); cannot run another `review_steps` batch"
        ));
    }
    let outcome = run_cli_solve_verifier_batch(
        state,
        research,
        session_id,
        target,
        &entry_ids,
        used_loops + 1,
        None,
        cancel,
    )?;
    serde_json::to_value(&outcome).map_err(|e| e.to_string())
}

/// Dispatch `POST /api/sessions/{id}/solve/review` over either in-core HTTP or CLI Verifier.
pub fn run_solve_review_route(
    state: &Arc<DesktopState>,
    ui: &UiSettings,
    session_id: &str,
    setup: &SolveSetup,
    entry_ids: &[String],
    req: &Value,
    cancel: &CancelToken,
) -> Result<SolveReviewOutcome, (u16, String)> {
    let route = resolve_solve_verifier(state, ui, Some(&setup.roles), Some(req), Some(&setup.roles.solver))?;
    match route {
        SolveVerifierRoute::InCore(target) => {
            let factory: Arc<dyn IsolatedWorkerFactory> =
                Arc::new(DesktopIsolatedWorkerFactory::new(Arc::clone(state)));
            let contained = factory.isolated_workers_contained();
            let containment = if contained {
                "AppContainer isolated verifier worker".to_string()
            } else {
                "desktop host (no sandboxed Python verifier worker configured)".to_string()
            };
            let approver: Arc<dyn Approver> =
                Arc::new(UiApprover::new(Arc::clone(state), containment, contained));
            run_solve_review_with_deps(
                state,
                session_id,
                entry_ids,
                target.transport.as_ref(),
                target.role,
                approver,
                &factory,
                Some(cancel),
            )
        }
        SolveVerifierRoute::Cli(target) => {
            let research = Arc::new(state.research_env_for_session(session_id).map_err(internal)?);
            run_cli_solve_verifier_batch(
                state,
                &research,
                session_id,
                &target,
                entry_ids,
                1,
                None,
                Some(cancel),
            )
            .map_err(bad)
        }
    }
}
