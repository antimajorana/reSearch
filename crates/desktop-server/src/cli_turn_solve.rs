//! Solve CLI parity helpers: ledger-driven result-sheet honesty (`solve.md` 5.4, 12 risk 13;
//! rules R15, R22) and D16 subscription-CLI verifier status / CP2 API-transport seam.

use crate::approver::UiApprover;
use crate::cli_turn_setup::{meta_kind, CliRouteKind};
use crate::solve_workers::DesktopIsolatedWorkerFactory;
use crate::state::DesktopState;
use agent::verifier_loop::{
    batch_review_targets, count_review_loops, run_finish_review_batches, run_solve_verifier_loop,
    SolveReviewOutcome, SolveVerifierConfig, SolveVerifierRunCtx,
};
use agent::verifier_tools::IsolatedWorkerFactory;
use agent::{CancelToken, ProviderKind, Transport};
use cli_route::StopHandle;
use research_tools::solve_done::{
    format_repair_round_prompt, has_repair_round, repair_round_payload, repairable_open_items,
};
use research_tools::solve_gates::{inspect_pause_triggers, SolveGate};
use research_tools::solve_model::{
    event_kinds, ReviewPolicy, RoleModel, SolveDoneStatus, SolveRunStatus, SolveSetup, StepOrigin,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::Tier;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::Arc;
use tools::Approver;

pub use crate::solve_live_sheet::build_ledger_result_sheet;
pub(crate) use crate::solve_live_sheet::{
    build_ledger_result_sheet_with_live, project_live_done, LiveDoneProjection,
};

/// Plain D16 notice when a subscription-CLI user has no in-core API verifier configured.
/// Kept as a single named constant (`solve.md` D16; zero R22-forbidden wording).
pub const D16_CLI_REVIEW_UNAVAILABLE_NOTICE: &str =
    "Solve runs on this subscription-CLI route with host algebraic and numeric checks. \
     Automatic model review needs an in-core API, ChatGPT, or Ollama provider configured \
     under Settings -> Providers or Agents; until then, prose steps stay Unchecked.";

/// Plain D16 notice when `roles.verifier` names a subscription-CLI provider (disallowed by
/// `agent_models.rs`'s helper-role guard).
pub const D16_CLI_VERIFIER_REJECTED_NOTICE: &str =
    "Helper verifier roles cannot use subscription-CLI providers (`claude-cli`, `antigravity`, `codex-cli`). \
     Choose an in-core API, ChatGPT, or Ollama provider for the verifier role; host algebraic \
     and numeric checks still run.";

/// Plain D16 notice when an in-core API verifier is configured and ready for S14 `verifier_loop`
/// integration (CP2 seam).
pub const D16_CP2_PENDING_S14_NOTICE: &str =
    "In-core API verifier transport is configured for this subscription-CLI Solve session; \
     automatic verifier-loop execution activates when Solve S14 (`verifier_loop`) is wired.";

fn cli_kind_for_solver(
    state: &DesktopState,
    session_id: &str,
    setup: Option<&SolveSetup>,
    solver_override: Option<&RoleModel>,
) -> Option<CliRouteKind> {
    if let Some(role) = solver_override {
        let prov = role.provider.trim();
        if !prov.is_empty() {
            return CliRouteKind::from_provider(&prov.to_ascii_lowercase());
        }
    }
    if let Some(setup) = setup {
        let prov = setup.roles.solver.provider.trim();
        if !prov.is_empty() {
            return CliRouteKind::from_provider(&prov.to_ascii_lowercase());
        }
    }
    let meta = state.load_meta(session_id);
    if let Some(k) = meta_kind(meta.as_ref()) {
        return Some(k);
    }
    crate::agent_models::orchestrator_cli_override(state).map(|(k, _)| k)
}

/// Resolved in-core API verifier `(transport, provider, model)` for CP2 S14 `verifier_loop`.
pub type ResolvedCliVerifier = (Box<dyn Transport>, String, String);

fn resolve_verifier_spec(
    state: &DesktopState,
    provider: &str,
    model: &str,
) -> Result<ResolvedCliVerifier, String> {
    let prov = provider.trim();
    if CliRouteKind::from_provider(&prov.to_ascii_lowercase()).is_some() {
        return Err(D16_CLI_VERIFIER_REJECTED_NOTICE.to_string());
    }
    let pk = ProviderKind::parse(prov)
        .map_err(|e| format!("invalid verifier provider `{prov}`: {e}"))?;
    let resolved_model = if model.trim().is_empty() {
        pk.default_model().to_string()
    } else {
        pk.resolve_model(model.trim())
    };
    let transport = state.build_transport(pk, &resolved_model)?;
    Ok((transport, pk.cli_name().to_string(), resolved_model))
}

/// Resolve an in-core API `Transport` for Solve verifier review on a subscription-CLI session
/// (CP2 seam for S14 `verifier_loop`).
///
/// Strictly enforces `agent_models.rs`'s helper-role rule: any CLI provider (`claude-cli`,
/// `antigravity`) in `verifier_role` or `ui.agent_models` verifier entries is rejected with
/// `Err(...)`, never routed as a helper. Never fabricates an unrequested verifier from unrelated
/// provider keys when the user left Verifier blank.
pub fn resolve_api_verifier_transport_for_cli(
    state: &DesktopState,
    verifier_role: Option<&RoleModel>,
) -> Result<Option<ResolvedCliVerifier>, String> {
    if let Some(role) = verifier_role {
        if !role.provider.trim().is_empty() {
            return resolve_verifier_spec(state, &role.provider, &role.model).map(Some);
        }
    }

    let ui = state.load_ui_settings();
    if let Some(spec) = ui
        .agent_models
        .get("step_verifier")
        .or_else(|| ui.agent_models.get("full_verifier"))
        .or_else(|| ui.agent_models.get("verifier"))
    {
        if !spec.provider.trim().is_empty() {
            return resolve_verifier_spec(state, &spec.provider, &spec.model).map(Some);
        }
    }

    Ok(None)
}

/// Build the D16 subscription-CLI review availability block returned on `/solve/prefill` and
/// `/solve/view` so the setup card surfaces an honest notice without hiding Solve from CLI users.
pub fn resolve_cli_verifier_status(
    state: &DesktopState,
    session_id: &str,
    setup: Option<&SolveSetup>,
    solver_override: Option<&RoleModel>,
    verifier_override: Option<&RoleModel>,
) -> Value {
    let cli_route = cli_kind_for_solver(state, session_id, setup, solver_override);
    let Some(kind) = cli_route else {
        return json!({
            "on_cli_route": false,
            "cli_provider": Value::Null,
            "api_verifier_configured": false,
            "automatic_review_available": false,
            "cli_helper_rejected": false,
            "verifier_transport": Value::Null,
            "verifier": Value::Null,
            "s14_verifier_loop_ready": false,
            "notice": Value::Null,
        });
    };

    let ui = state.load_ui_settings();
    let setup_roles = setup.map(|s| &s.roles);
    let verifier_override_clean = verifier_override.filter(|r| !r.provider.trim().is_empty());
    match crate::solve_cli_verifier::resolve_assigned_solve_verifier(
        state,
        &ui,
        setup_roles,
        verifier_override_clean,
        solver_override.or_else(|| setup.map(|s| &s.roles.solver)),
    ) {
        Ok(Some(route)) => {
            let role = route.role();
            let is_api = matches!(route, crate::solve_cli_verifier::SolveVerifierRoute::InCore(_));
            json!({
                "on_cli_route": true,
                "cli_provider": kind.provider_id(),
                "api_verifier_configured": is_api,
                "automatic_review_available": true,
                "cli_helper_rejected": false,
                "verifier_transport": route.transport_label(),
                "verifier": { "provider": role.provider, "model": role.model },
                "s14_verifier_loop_ready": true,
                "notice": Value::Null,
            })
        }
        Ok(None) => json!({
            "on_cli_route": true,
            "cli_provider": kind.provider_id(),
            "api_verifier_configured": false,
            "automatic_review_available": false,
            "cli_helper_rejected": false,
            "verifier_transport": Value::Null,
            "verifier": Value::Null,
            "s14_verifier_loop_ready": false,
            "notice": D16_CLI_REVIEW_UNAVAILABLE_NOTICE,
        }),
        Err((_, reason)) => json!({
            "on_cli_route": true,
            "cli_provider": kind.provider_id(),
            "api_verifier_configured": false,
            "automatic_review_available": false,
            "cli_helper_rejected": false,
            "verifier_transport": Value::Null,
            "verifier": verifier_override_clean
                .or_else(|| setup.map(|s| &s.roles.verifier).filter(|r| !r.provider.trim().is_empty()))
                .map(|r| json!({ "provider": r.provider, "model": r.model }))
                .unwrap_or(Value::Null),
            "s14_verifier_loop_ready": false,
            "notice": reason,
        }),
    }
}

/// Run automatic post-CLI-turn Solve review when `Mode::Solve` completes on a subscription-CLI
/// route and a verifier (in-core API/ChatGPT/Ollama OR `claude-cli`/`antigravity`) is configured.
pub fn maybe_run_post_cli_solve_review(
    state: &Arc<DesktopState>,
    research: &Arc<ResearchEnv>,
    session_id: &str,
    stop: &StopHandle,
) -> Result<(), String> {
    let events = {
        let Some(ro_ledger) = state.open_ledger_readonly()? else {
            return Ok(());
        };
        ro_ledger
            .read_session(session_id)
            .map_err(|e| format!("failed to read session `{session_id}` for CLI review: {e}"))?
    };
    let folded = SolveState::from_events(&events);
    let Some(ref setup) = folded.setup else {
        return Ok(());
    };
    if setup.review == ReviewPolicy::Off {
        return Ok(());
    }
    let ui = state.load_ui_settings();
    let Some(route) = crate::solve_cli_verifier::resolve_assigned_solve_verifier(
        state,
        &ui,
        Some(&setup.roles),
        None,
        Some(&setup.roles.solver),
    )
    .map_err(|(_, msg)| msg)?
    else {
        return Ok(());
    };

    let cancel = CancelToken::new();
    if stop.is_stopped() {
        cancel.cancel();
        return Err("turn stopped by the user".to_string());
    }

    match route {
        crate::solve_cli_verifier::SolveVerifierRoute::InCore(target) => {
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
            let config = SolveVerifierConfig::new(target.role);
            if let Some(ref done) = folded.done {
                let ledger = state.open_ledger_readwrite()?;
                let ctx = SolveVerifierRunCtx {
                    transport: target.transport.as_ref(),
                    ledger: &ledger,
                    env: Arc::clone(research),
                    session: session_id,
                    config: &config,
                    approver,
                    factory: &factory,
                    cancel: Some(&cancel),
                };
                let summary = run_finish_review_batches(&ctx, &done.final_entry_id)?;
                if summary.batches_run > 0 {
                    let independence = summary.outcomes.first().map(|o| o.independence());
                    let completed = summary
                        .outcomes
                        .iter()
                        .all(|o| matches!(o, SolveReviewOutcome::Completed { .. }));
                    state.sse.emit(
                        session_id,
                        "solve_updated",
                        json!({
                            "session": session_id,
                            "review_completed": completed,
                            "independence": independence,
                        }),
                    );
                }
                return Ok(());
            }

            if setup.review != ReviewPolicy::All {
                return Ok(());
            }
            let remaining = setup
                .budgets
                .max_review_loops
                .saturating_sub(count_review_loops(&events));
            let remaining_loops = usize::try_from(remaining).unwrap_or(usize::MAX);
            if remaining_loops == 0 {
                return Ok(());
            }
            let targets: Vec<String> = folded
                .active_entries()
                .into_iter()
                .filter(|e| e.origin != Some(StepOrigin::Given))
                .filter(|e| folded.tier(&e.entry_id).is_none_or(|t| t.own == Tier::Unchecked))
                .map(|e| e.entry_id.clone())
                .collect();
            if targets.is_empty() {
                return Ok(());
            }
            let ledger = state.open_ledger_readwrite()?;
            let ctx = SolveVerifierRunCtx {
                transport: target.transport.as_ref(),
                ledger: &ledger,
                env: Arc::clone(research),
                session: session_id,
                config: &config,
                approver,
                factory: &factory,
                cancel: Some(&cancel),
            };
            for batch in batch_review_targets(&targets).into_iter().take(remaining_loops) {
                if stop.is_stopped() {
                    cancel.cancel();
                    return Err("turn stopped by the user".to_string());
                }
                let outcome = run_solve_verifier_loop(&ctx, &batch)?;
                state.sse.emit(
                    session_id,
                    "solve_updated",
                    json!({
                        "session": session_id,
                        "review_completed": matches!(outcome, SolveReviewOutcome::Completed { .. }),
                        "independence": outcome.independence(),
                    }),
                );
            }
            Ok(())
        }
        crate::solve_cli_verifier::SolveVerifierRoute::Cli(target) => {
            if let Some(ref done) = folded.done {
                let summary = crate::solve_cli_verifier::run_cli_finish_review_batches(
                    state,
                    research,
                    session_id,
                    &target,
                    &done.final_entry_id,
                    Some(stop),
                    Some(&cancel),
                )?;
                if summary.batches_run > 0 {
                    let independence = summary.outcomes.first().map(|o| o.independence());
                    let completed = summary
                        .outcomes
                        .iter()
                        .all(|o| matches!(o, SolveReviewOutcome::Completed { .. }));
                    state.sse.emit(
                        session_id,
                        "solve_updated",
                        json!({
                            "session": session_id,
                            "review_completed": completed,
                            "independence": independence,
                        }),
                    );
                }
                return Ok(());
            }

            if setup.review != ReviewPolicy::All {
                return Ok(());
            }
            let remaining = setup
                .budgets
                .max_review_loops
                .saturating_sub(count_review_loops(&events));
            let remaining_loops = usize::try_from(remaining).unwrap_or(usize::MAX);
            if remaining_loops == 0 {
                return Ok(());
            }
            let targets: Vec<String> = folded
                .active_entries()
                .into_iter()
                .filter(|e| e.origin != Some(StepOrigin::Given))
                .filter(|e| folded.tier(&e.entry_id).is_none_or(|t| t.own == Tier::Unchecked))
                .map(|e| e.entry_id.clone())
                .collect();
            if targets.is_empty() {
                return Ok(());
            }
            for (idx, batch) in batch_review_targets(&targets)
                .into_iter()
                .take(remaining_loops)
                .enumerate()
            {
                if stop.is_stopped() {
                    cancel.cancel();
                    return Err("turn stopped by the user".to_string());
                }
                let outcome = crate::solve_cli_verifier::run_cli_solve_verifier_batch(
                    state,
                    research,
                    session_id,
                    &target,
                    &batch,
                    idx as u32 + 1,
                    Some(stop),
                    Some(&cancel),
                )?;
                state.sse.emit(
                    session_id,
                    "solve_updated",
                    json!({
                        "session": session_id,
                        "review_completed": matches!(outcome, SolveReviewOutcome::Completed { .. }),
                        "independence": outcome.independence(),
                    }),
                );
            }
            Ok(())
        }
    }
}

/// CLI legs never write `solve.paused`; promote a pending G4/G5/G6 trigger so the run bar
/// names the cap (e.g. `leg_cap`) instead of falling back to `"turn finished"` (`M2`).
pub fn emit_cli_leg_pause(
    state: &DesktopState,
    research: &Arc<ResearchEnv>,
    session_id: &str,
) -> Result<(), String> {
    let Some(ro_ledger) = state.open_ledger_readonly()? else {
        return Ok(());
    };
    let events = ro_ledger.read_session(session_id).map_err(|e| e.to_string())?;
    if SolveState::from_events(&events).run_status != SolveRunStatus::Running {
        return Ok(());
    }
    let run_start = events
        .iter()
        .find(|e| matches!(e.kind.as_str(), "solve.setup" | "solve.started"))
        .map_or(0, |e| e.seq);
    let leg_start = events
        .iter()
        .rev()
        .find(|e| matches!(e.kind.as_str(), "session.start" | "session.resume" | "solve.checkpoint"))
        .map_or(run_start, |e| e.seq);
    // Each CLI turn opens a leg with `session.start` / `session.resume`.
    let leg = events
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))
        .count()
        .max(1);
    if SolveGate::new(Arc::clone(research), run_start, leg_start)
        .check_and_emit_pause(session_id, u32::try_from(leg).unwrap_or(u32::MAX), 0)?
        .is_some()
    {
        state.sse.emit(session_id, "solve_updated", json!({ "session": session_id }));
    }
    Ok(())
}

/// M6: If a CLI Solve turn ended with repairable `finished_open_items` (and did not already
/// submit a repaired `solve.done` inline), automatically run one continuation CLI turn with the
/// `<solve_repair_round>` directive inside remaining budget, matching the in-core repair round.
pub fn maybe_run_cli_solve_repair_turn(
    state: &Arc<DesktopState>,
    _research: &Arc<ResearchEnv>,
    session_id: &str,
    caller: &str,
    stop: &StopHandle,
) -> Result<bool, String> {
    if stop.is_stopped() {
        return Ok(false);
    }
    let kind = if caller.starts_with("claude-code-cli:") {
        CliRouteKind::Claude
    } else if caller.starts_with("antigravity:") {
        CliRouteKind::Antigravity
    } else if caller.starts_with("codex-cli:") {
        CliRouteKind::Codex
    } else {
        return Ok(false);
    };
    let events = {
        let Some(ro) = state.open_ledger_readonly()? else {
            return Ok(false);
        };
        ro.read_session(session_id).map_err(|e| e.to_string())?
    };
    // Never run automatic post-turn CLI repair continuation on guided Work-together turns or twice.
    if events
        .iter()
        .rev()
        .find(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))
        .and_then(|e| e.payload.get("guided_action").and_then(Value::as_str))
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Ok(false);
    }
    if events
        .iter()
        .any(|e| e.kind == "session.resume" && e.payload.get("repair_round") == Some(&json!(true)))
    {
        return Ok(false);
    }
    // If the CLI model already called `solve_finish` again after `solve.repair_round`, skip.
    let repair_seq = events
        .iter()
        .find(|e| e.kind == event_kinds::SOLVE_REPAIR_ROUND)
        .map(|e| e.seq);
    if let Some(rseq) = repair_seq {
        if events
            .iter()
            .any(|e| e.kind == event_kinds::SOLVE_DONE && e.seq > rseq)
        {
            return Ok(false);
        }
    }
    let folded = SolveState::from_events(&events);
    let (Some(ref setup), Some(live)) = (&folded.setup, project_live_done(&folded)) else {
        return Ok(false);
    };
    if live.effective_status != SolveDoneStatus::FinishedOpenItems {
        return Ok(false);
    }
    let live_finish = json!({
        "status": "finished_open_items",
        "final_entry_id": live.final_entry_id,
        "criteria": live.criteria,
        // F3(c): `repairable_open_items` names the dependency that caps the final's tier.
        "rests_on": live.rests_on,
    });
    let Some((below_target, unmet_ids)) = repairable_open_items(&live_finish) else {
        return Ok(false);
    };
    let run_start = events
        .iter()
        .find(|e| matches!(e.kind.as_str(), "solve.setup" | "solve.started"))
        .map_or(0, |e| e.seq);
    let leg_start = events
        .iter()
        .rev()
        .find(|e| matches!(e.kind.as_str(), "session.start" | "session.resume" | "solve.checkpoint"))
        .map_or(run_start, |e| e.seq);
    if inspect_pause_triggers(&folded, &events, leg_start, run_start, std::time::Duration::ZERO)
        .is_some()
    {
        return Ok(false);
    }
    // D6: the continuation opens a new leg, so only the run budget limits it; skip the round
    // when the remaining budget cannot finish it.
    let Some(headroom) = research_tools::solve_repair::repair_budget_headroom(
        &folded,
        &events,
        events.last().map_or(0, |e| e.seq),
        run_start,
    ) else {
        return Ok(false);
    };
    if !has_repair_round(&events) {
        let ledger = state.open_ledger_readwrite()?;
        let rp = repair_round_payload(&live.final_entry_id, &unmet_ids, &below_target);
        ledger
            .append_with_hash(session_id, event_kinds::SOLVE_REPAIR_ROUND, 1, &rp)
            .map_err(|e| format!("failed to append solve.repair_round: {e}"))?;
    }
    let prompt = format!(
        "{}\n{}",
        format_repair_round_prompt(&unmet_ids, &below_target, &live.criteria),
        research_tools::solve_repair::repair_budget_line(headroom)
    );
    let req = json!({
        "model": setup.roles.solver.model,
        "solve_repair_continuation": true,
    });
    state.sse.emit(session_id, "solve_updated", json!({ "session": session_id, "repair_round": true }));
    crate::cli_turn::run_cli_turn(state, session_id, &req, &prompt, stop, kind)?;
    Ok(true)
}
