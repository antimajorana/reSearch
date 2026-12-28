//! Solve loop desktop endpoints & lifecycle orchestration (S12d/S12e):
//! - `POST /api/sessions/{id}/solve/continue` (background Solve leg continuation)
//! - Startup `reconcile_interrupted_solve_sessions(state)` + explicit `POST /api/sessions/{id}/solve/reconcile`

use crate::routes_session::{bad, internal, not_found, parse_json_body, ApiResult};
use crate::session_lifecycle::{is_turn_running, reserve_turn};
use crate::session_mode::session_mode;
use crate::session_view::SseEventSink;
use crate::solve_projection::SolveDiscussion;
use crate::state::DesktopState;
use crate::turn_control::ApiTurnGuard;
use agent::{
    resume_solve_loop, run_solve_loop, CancelToken, SolveLoopConfig, SolveWorkerRuntime,
    DEFAULT_MAX_TOKENS, DEFAULT_SOLVE_BRIEF_BUDGET_CHARS, DEFAULT_SOLVE_CONTEXT_WINDOW_CHARS,
};
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::run_budget::{count_model_calls, RunScope};
use research_tools::solve_exprs::CheckCanonicalizer;
use research_tools::solve_gates::{
    emit_solve_paused, exhausted_run_budget, run_budget_exhausted_message, PauseTrigger,
};
use research_tools::solve_model::{event_kinds, PauseReason, SolveRunStatus};
use research_tools::solve_state::SolveState;
use research_tools::validate_session_id;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

fn resolve_solve_solver_model(
    state: &DesktopState,
    subagent: Option<&crate::subagents::SubagentDef>,
    req: &Value,
    setup: Option<&research_tools::solve_model::SolveSetup>,
    meta: Option<&crate::state::SessionMeta>,
    ui: &crate::state::UiSettings,
) -> Result<(agent::ProviderKind, String, String), String> {
    // Never use the solver, an agent override or an implicit fallback for a second opinion.
    if req["guided_action"] == "review" {
        let role = &setup.ok_or("Save your problem before requesting a review.")?.roles.verifier;
        let provider = agent::ProviderKind::parse(role.provider.trim())?;
        let name = role.model.trim();
        if name.is_empty() { return Err("Choose a second model in Edit setup.".into()); }
        return Ok((provider, name.to_owned(), provider.resolve_model(name)));
    }
    let has_subagent_override = subagent
        .and_then(|sa| sa.provider.as_deref().zip(sa.model.as_deref()))
        .is_some_and(|(p, m)| !p.trim().is_empty() && !m.trim().is_empty());
    let req_p = req
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if has_subagent_override || req_p.is_some() {
        return crate::agent_models::resolve_orchestrator_model(subagent, req, meta, ui);
    }
    if let Some(solver) = setup.map(|s| &s.roles.solver) {
        let p_raw = solver.provider.trim();
        if !p_raw.is_empty() {
            if crate::cli_turn::CliRouteKind::from_provider(&p_raw.to_ascii_lowercase()).is_some() {
                return Err("Solve continuation requires an in-core API or ChatGPT provider".into());
            }
            let pk = agent::ProviderKind::parse(p_raw)?;
            let m_raw = solver.model.trim();
            let requested = if m_raw.is_empty() { pk.default_model() } else { m_raw }.to_string();
            let resolved = pk.resolve_model(&requested);
            return Ok((pk, requested, resolved));
        }
    }
    if let Some(meta_p) = meta
        .and_then(|m| m.default_provider.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(pk) = agent::ProviderKind::parse(meta_p) {
            let requested = meta
                .and_then(|m| m.default_model.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| pk.default_model())
                .to_string();
            let resolved = pk.resolve_model(&requested);
            if state.build_transport(pk, &resolved).is_ok() {
                return Ok((pk, requested, resolved));
            }
        }
    }
    if let Some(spec) = ui.agent_models.get("orchestrator") {
        if let Ok(pk) = agent::ProviderKind::parse(&spec.provider) {
            let m_raw = spec.model.trim();
            let requested = if m_raw.is_empty() { pk.default_model() } else { m_raw }.to_string();
            let resolved = pk.resolve_model(&requested);
            if state.build_transport(pk, &resolved).is_ok() {
                return Ok((pk, requested, resolved));
            }
        }
    }
    let (pk, model) =
        crate::agent_models::resolve_in_core_role_model(state, "orchestrator", Some(req), true)
            .map_err(|(_, msg)| {
                if msg == crate::agent_models::NEEDS_API_PROVIDER {
                    crate::agent_models::NEEDS_SOLVE_PROVIDER.to_string()
                } else {
                    msg
                }
            })?;
    Ok((pk, model.clone(), model))
}

#[path = "guided_agy.rs"]
mod guided_agy;

// Work together always uses the explicit setup roles. No request parameter,
// automatic agent choice or session route may silently change the recipient.
fn guided_transport(
    state: &Arc<DesktopState>, setup: &research_tools::solve_model::SolveSetup, req: &Value,
) -> Result<(Box<dyn agent::Transport>, String, String, String), String> {
    let review = req["guided_action"] == "review";
    let role = if review { &setup.roles.verifier } else { &setup.roles.solver };
    let requested = role.model.trim().to_owned();
    if requested.is_empty() { return Err("Choose a model in Edit setup before working together.".into()); }
    let provider = role.provider.trim().to_ascii_lowercase();
    let (transport, model): (Box<dyn agent::Transport>, _) = if provider == "antigravity" {
        let model = crate::antigravity::resolve_model_for_effort(Some(state), &requested, None);
        if review && setup.roles.solver.provider == provider {
            let primary = crate::antigravity::resolve_model_for_effort(Some(state), &setup.roles.solver.model, None);
            if agy_family(&primary) == agy_family(&model) {
                return Err("Select another Antigravity model family for a second opinion.".into());
            }
        }
        (Box::new(guided_agy::GuidedAgy::connect(state, &model)?), model)
    } else {
        let pk = agent::ProviderKind::parse(&provider)?;
        let model = pk.resolve_model(&requested);
        (state.build_transport(pk, &model)?, model)
    };
    Ok((transport, provider, requested, model))
}

fn agy_family(model: &str) -> &str {
    crate::model_catalog_rules::split_effort_suffix(model).map_or(model, |(base, _)| base)
}

pub(crate) fn run_desktop_solve_turn(
    state: &Arc<DesktopState>,
    session_id: &str,
    req: &Value,
    prompt: &str,
    cancel: &CancelToken,
) -> Result<String, String> {
    if cancel.is_cancelled() {
        return Err("stopped by user".into());
    }
    let ledger = state.open_ledger()?;
    let existing = ledger.read_session(session_id).map_err(|e| e.to_string())?;
    let solve_state = SolveState::from_events(&existing);
    let meta = state.load_meta(session_id);
    let ui = state.load_ui_settings();
    let (reasoning_effort, subagent) =
        crate::subagents::resolve_turn_options(state, session_id, req, meta.clone());
    let guidance = SolveDiscussion::prepare_turn(&existing, &solve_state, req, prompt)?;
    let (transport, provider, model_requested, model) = if guidance.is_some() {
        guided_transport(state, solve_state.setup.as_ref().ok_or("Save setup first.")?, req)?
    } else {
        let (pk, requested, model) = resolve_solve_solver_model(
            state, subagent.as_ref(), req, solve_state.setup.as_ref(), meta.as_ref(), &ui,
        )?;
        (state.build_transport(pk, &model)?, pk.cli_name().to_owned(), requested, model)
    };
    let max_tokens = match req.get("max_tokens") {
        None | Some(Value::Null) => DEFAULT_MAX_TOKENS,
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| "max_tokens must be >= 1".to_string())?,
    };
    let model = agent::admit_turn_limits_and_model(&model, 1, max_tokens)?;
    let env = Arc::new(state.research_env_for_session(session_id)?);
    let solver_fallback = research_tools::solve_model::RoleModel {
        provider,
        model: model.clone(),
    };
    let bundle = crate::solve_runtime::solve_router_for_turn(Arc::clone(state), Arc::clone(&env), session_id, guidance.is_some())?;
    let mut sink = SseEventSink::new(Arc::clone(&state.sse), session_id).with_model_title(false);
    let mut hooks = crate::solve_host_hooks::DesktopSolveHostHooks::new(
        Arc::clone(state),
        Arc::clone(&env),
        req.clone(),
        solver_fallback,
    );
    hooks.guidance = guidance;
    let cfg = SolveLoopConfig {
        model_requested,
        model,
        max_tokens,
        reasoning_effort: if req["guided_action"] == "review" { None } else { reasoning_effort },
        containment: bundle.containment,
        contained: bundle.contained,
        prompt: prompt.to_string(),
        run_id: None,
        context_window_chars: DEFAULT_SOLVE_CONTEXT_WINDOW_CHARS,
        brief_budget_chars: DEFAULT_SOLVE_BRIEF_BUDGET_CHARS,
        extra_prompt_sections: if bundle.worker_runtime.is_none() && hooks.guidance.is_none() {
            vec![agent::solve_prompts::SOLVE_NO_COMPUTE.to_owned()]
        } else {
            Vec::new()
        },
        env,
        solve_gate: Some(bundle.gate),
        canonicalizer: bundle
            .check_bridge
            .as_ref()
            .map(|b| b.as_ref() as &dyn CheckCanonicalizer),
        worker_runtime: bundle
            .worker_runtime
            .as_ref()
            .map(|r| r.as_ref() as &dyn SolveWorkerRuntime),
        hooks: Some(&hooks),
        human: Some(&crate::hitl::DesktopHumanChannel::new(Arc::clone(state), session_id)),
        cancel: Some(cancel),
    };

    let has_started = existing.iter().any(|e| e.kind == "session.start");
    let outcome = if !has_started {
        run_solve_loop(&*transport, &bundle.router, &ledger, &cfg, &mut sink)?
    } else {
        resume_solve_loop(&*transport, &bundle.router, &ledger, &cfg, &mut sink)?
    };

    match outcome {
        agent::SessionOutcome::Aborted { reason, .. } => Err(reason),
        agent::SessionOutcome::Completed { .. }
        | agent::SessionOutcome::Refusal { .. }
        | agent::SessionOutcome::Paused { .. } => Ok(sink.final_text().to_string()),
    }
}

fn is_cli_connected(state: &DesktopState, kind: crate::cli_turn::CliRouteKind) -> bool {
    match kind {
        crate::cli_turn::CliRouteKind::Claude => crate::connections::claude_status(state).connected,
        crate::cli_turn::CliRouteKind::Antigravity => crate::antigravity::is_available(state),
    }
}

fn resolve_solve_cli_route(
    state: &DesktopState,
    req: &Value,
    setup: Option<&research_tools::solve_model::SolveSetup>,
    meta: Option<&crate::state::SessionMeta>,
) -> Option<(crate::cli_turn::CliRouteKind, Option<String>)> {
    use crate::cli_turn::CliRouteKind;

    let clean = |s: Option<&str>| s.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);

    if let Some(p) = clean(req.get("provider").and_then(Value::as_str)) {
        return CliRouteKind::from_provider(&p.to_ascii_lowercase())
            .map(|kind| (kind, clean(req.get("model").and_then(Value::as_str))));
    }
    if let Some(solver) = setup.map(|s| &s.roles.solver) {
        if let Some(p) = clean(Some(solver.provider.as_str())) {
            return CliRouteKind::from_provider(&p.to_ascii_lowercase())
                .map(|kind| (kind, clean(Some(solver.model.as_str()))));
        }
    }
    if let Some(m) = meta {
        if let Some(r) = clean(m.route.as_deref()) {
            if let Some(kind) = CliRouteKind::from_provider(&r.to_ascii_lowercase()) {
                return Some((kind, clean(m.default_model.as_deref())));
            }
        }
        if let Some(p) = clean(m.default_provider.as_deref()) {
            return CliRouteKind::from_provider(&p.to_ascii_lowercase())
                .map(|kind| (kind, clean(m.default_model.as_deref())));
        }
    }
    let (kind, model) = crate::agent_models::orchestrator_cli_override(state)?;
    if !is_cli_connected(state, kind) {
        return None;
    }
    Some((kind, clean(Some(model.as_str()))))
}

fn build_continue_prompt(correct_entry_id: &Option<String>, note: &str) -> String {
    match (correct_entry_id, note.is_empty()) {
        (Some(cid), false) => format!("Correction for step `{cid}`: {note}"),
        (Some(cid), true) => format!("Correct step `{cid}` and re-check closure."),
        (None, false) => note.to_string(),
        (None, true) => String::new(),
    }
}

/// `POST /api/sessions/{id}/solve/continue`: resume a paused or open-items Solve session in background.
pub fn handle_continue(state: &Arc<DesktopState>, session_id: &str, body: &[u8]) -> ApiResult {
    validate_session_id(session_id).map_err(|e| bad(e.to_string()))?;
    if !state.session_exists(session_id).map_err(internal)? {
        return Err(not_found(format!("session `{session_id}` not found")));
    }
    let req: Value = if body.iter().all(|b| b.is_ascii_whitespace()) {
        json!({})
    } else {
        parse_json_body(body)?
    };
    let req_obj = req.as_object().ok_or_else(|| bad("request body must be a JSON object"))?;

    let ledger = state.open_ledger().map_err(internal)?;
    let events = ledger.read_session(session_id).map_err(|e| internal(e.to_string()))?;
    if session_mode(&events) != Mode::Solve {
        return Err(bad("`solve/continue` is only available for Solve sessions"));
    }
    let solve_state = SolveState::from_events(&events);
    if solve_state.setup.is_none() {
        return Err(bad("Solve session requires setup before continuing"));
    }
    // No route (in-core or CLI) may open a leg at an exhausted run budget; a leg-cap pause may.
    if let Some((used, max)) = exhausted_run_budget(&events) {
        return Err((409, run_budget_exhausted_message(used, max)));
    }

    let note = req_obj.get("note").and_then(Value::as_str).map(str::trim).unwrap_or("");
    let correct_entry_id = req_obj
        .get("correct_entry_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref cid) = correct_entry_id {
        if solve_state.entry(cid).is_none() {
            return Err(bad(format!("unknown proof step `{cid}` in `correct_entry_id`")));
        }
    }

    let prompt = build_continue_prompt(&correct_entry_id, note);
    let guided = SolveDiscussion::prepare_turn(&events, &solve_state, &req, &prompt).map_err(bad)?.is_some();
    let meta = state.load_meta(session_id);
    if let Some((kind, cli_model)) =
        resolve_solve_cli_route(state, &req, solve_state.setup.as_ref(), meta.as_ref()).filter(|_| !guided)
    {
        if is_turn_running(state, session_id) {
            return Err((409, format!("a turn is already running for `{session_id}`")));
        }
        if !prompt.is_empty() {
            let mut note_payload = json!({ "text": prompt, "source": "solve_continue" });
            if let Some(cid) = &correct_entry_id {
                note_payload["correct_entry_id"] = json!(cid);
            }
            let _ = ledger.append_with_hash(session_id, event_kinds::NOTE, 1, &note_payload);
        }
        let eff = req_obj
            .get("reasoning_effort")
            .cloned()
            .filter(|v| !v.is_null())
            .or_else(|| {
                meta.as_ref()
                    .and_then(|m| m.reasoning_effort.as_deref())
                    .map(|s| json!(s))
            })
            .unwrap_or(Value::Null);
        let cli_req = json!({
            "provider": kind.provider_id(),
            "model": cli_model,
            "reasoning_effort": eff,
        });
        drop(ledger);
        let turn_prompt = if prompt.is_empty() {
            "Continue Solve derivation.".to_string()
        } else if req_obj.get("follow_up").and_then(Value::as_bool) == Some(true) {
            crate::solve_projection::SolveDiscussion::cli_follow_up(&events, prompt)
        } else {
            prompt
        };
        crate::turn_runner::spawn_turn_thread(
            Arc::clone(state),
            session_id.to_string(),
            cli_req,
            turn_prompt,
        )?;
        return Ok((202, json!({ "ok": true, "accepted": true, "session": session_id })));
    }
    if guided {
        guided_transport(state, solve_state.setup.as_ref().ok_or_else(||bad("Save setup first."))?, &req).map_err(bad)?;
    } else {
        let ui = state.load_ui_settings();
        let (provider, _, model) = resolve_solve_solver_model(
            state, None, &req, solve_state.setup.as_ref(), meta.as_ref(), &ui,
        ).map_err(bad)?;
        state.build_transport(provider, &model).map_err(bad)?;
    }

    let activity = reserve_turn(state, session_id)?;
    // A branch switch or a setup revision could have won the reservation
    // between admission and starting the worker. Check before writing the note.
    {
        let now = ledger.read_session(session_id).map_err(|e| internal(e.to_string()))?;
        if now.last().map(|e| e.seq) != events.last().map(|e| e.seq) {
            return Err((409, "The session changed. Reopen it before sending.".into()));
        }
    }
    {
        let mut active = state.active_turns.lock().map_err(|_| internal("active_turns lock poisoned"))?;
        if !active.insert(session_id.to_string()) {
            return Err((409, format!("a turn is already running for `{session_id}`")));
        }
    }

    if !prompt.is_empty() {
        let mut note_payload = json!({ "text": prompt, "source": "solve_continue" });
        if let Some(cid) = &correct_entry_id {
            note_payload["correct_entry_id"] = json!(cid);
        }
        let _ = ledger.append_with_hash(session_id, event_kinds::NOTE, 1, &note_payload);
    }

    let guard = match ApiTurnGuard::new(state, session_id) {
        Ok(g) => g,
        Err(e) => {
            if let Ok(mut active) = state.active_turns.lock() {
                active.remove(session_id);
            }
            return Err(internal(e));
        }
    };
    let st_thread = Arc::clone(state);
    let sid_thread = session_id.to_string();
    std::thread::Builder::new()
        .name(format!("solve-{session_id}"))
        .spawn(move || {
            let _activity = activity;
            let res = run_desktop_solve_turn(&st_thread, &sid_thread, &req, &prompt, &guard.cancel);
            drop(guard);
            if let Ok(mut active) = st_thread.active_turns.lock() {
                active.remove(&sid_thread);
            }
            match res {
                Ok(text) => {
                    st_thread.sse.emit(&sid_thread, "turn_complete", json!({ "session": sid_thread, "text": text }));
                }
                Err(err) => {
                    st_thread.sse.emit(&sid_thread, "turn_error", json!({ "session": sid_thread, "error": err }));
                }
            }
        })
        .map_err(|e| {
            if let Ok(mut active) = state.active_turns.lock() {
                active.remove(session_id);
            }
            internal(format!("failed to spawn solve thread: {e}"))
        })?;

    Ok((202, json!({ "ok": true, "accepted": true, "session": session_id })))
}

/// Explicit `POST /api/sessions/{id}/solve/reconcile` for an interrupted Solve leg (`THREAT-MODEL.md:333`).
pub fn handle_reconcile(state: &DesktopState, session_id: &str, _body: &[u8]) -> ApiResult {
    validate_session_id(session_id).map_err(|e| bad(e.to_string()))?;
    if !state.session_exists(session_id).map_err(internal)? {
        return Err(not_found(format!("session `{session_id}` not found")));
    }
    if is_turn_running(state, session_id) {
        return Err((409, format!("a turn is already running for `{session_id}`")));
    }
    let ledger = state.open_ledger().map_err(internal)?;
    let events = ledger.read_session(session_id).map_err(|e| internal(e.to_string()))?;
    if session_mode(&events) != Mode::Solve {
        return Err(bad("`solve/reconcile` is only available for Solve sessions"));
    }
    let reconciled = reconcile_one_session(&ledger, session_id, &events).map_err(internal)?;
    Ok((200, json!({ "ok": true, "session": session_id, "reconciled": reconciled })))
}

/// Startup reconciliation called once when `start_desktop_server` boots (never on `GET solve/view`).
pub fn reconcile_interrupted_solve_sessions(state: &DesktopState) -> usize {
    let pending: Vec<(String, Vec<Event>)> = {
        let Ok(Some(ro_ledger)) = state.open_ledger_readonly() else {
            return 0;
        };
        let mut ids = BTreeSet::new();
        if let Ok(rows) = ro_ledger.sessions() {
            for (id, _) in rows {
                if validate_session_id(&id).is_ok() {
                    ids.insert(id);
                }
            }
        }
        for id in state.list_meta_ids() {
            ids.insert(id);
        }
        let mut out = Vec::new();
        for sid in ids {
            if is_turn_running(state, &sid) {
                continue;
            }
            let Ok(events) = ro_ledger.read_session(&sid) else {
                continue;
            };
            if session_mode(&events) == Mode::Solve && pending_interrupted_leg(&events).is_some() {
                out.push((sid, events));
            }
        }
        out
    };
    if pending.is_empty() {
        return 0;
    }
    let Ok(rw_ledger) = state.open_ledger_readwrite() else {
        return 0;
    };
    let mut count = 0usize;
    for (sid, events) in pending {
        if reconcile_one_session(&rw_ledger, &sid, &events).unwrap_or(false) {
            count += 1;
        }
    }
    count
}

fn pending_interrupted_leg(events: &[Event]) -> Option<&[Event]> {
    let state = SolveState::from_events(events);
    if state.run_status != SolveRunStatus::Running {
        return None;
    }
    let last_leg_start = events
        .iter()
        .rposition(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))?;
    let tail = &events[last_leg_start..];
    if tail.iter().any(|e| {
        matches!(
            e.kind.as_str(),
            "solve.paused" | "solve.done" | "session.end" | "session.abort"
        )
    }) {
        return None;
    }
    Some(tail)
}

fn reconcile_one_session(ledger: &Ledger, session_id: &str, events: &[Event]) -> Result<bool, String> {
    let Some(tail) = pending_interrupted_leg(events) else {
        return Ok(false);
    };
    let leg = tail
        .iter()
        .rev()
        .find_map(|e| e.payload.get("leg").and_then(Value::as_u64))
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(1);
    let turn = tail
        .iter()
        .rev()
        .find(|e| e.kind == "model.request")
        .and_then(|e| e.payload.get("turn").and_then(Value::as_u64))
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let used = u32::try_from(count_model_calls(events, RunScope::All)).unwrap_or(u32::MAX);
    emit_solve_paused(
        ledger,
        session_id,
        &PauseTrigger {
            reason: PauseReason::Interrupted,
            message: "Solve leg interrupted before completion".into(),
            open_items: Vec::new(),
        },
        leg,
        turn,
        used,
    )?;
    Ok(true)
}
