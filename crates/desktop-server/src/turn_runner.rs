//! Background solver turn runner and SSE EventSink. Routers are built in `routers.rs`.

pub(crate) use crate::routers::{build_desktop_router, build_lean_router};
pub(crate) use crate::session_view::{reconstruct_session_view, SseEventSink};
pub(crate) use crate::turn_delegation::make_worker_spec;
use crate::state::DesktopState;
use crate::turn_control::ApiTurnGuard;
use agent::{
    inspect_session_for_resume_with_profile, resume_autonomous_research_loop,
    run_autonomous_research_loop, AgentConfig, AutonomousConfig, AutonomousRoles, CancelToken,
    GuardrailConfig, ResumeConfig, SessionOutcome, DEFAULT_MAX_TOKENS, DEFAULT_MAX_TURNS,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) fn spawn_turn_thread(
    state: Arc<DesktopState>,
    session_id: String,
    mut req_json: Value,
    prompt: String,
) -> Result<(), (u16, String)> {
    crate::investigation_tasks::strip_internal_task_fields(&mut req_json);
    spawn_turn_thread_inner(state, session_id, req_json, prompt, false)
}

pub(crate) fn spawn_task_turn_thread(
    state: Arc<DesktopState>,
    session_id: String,
    req_json: Value,
    prompt: String,
) -> Result<(), (u16, String)> {
    spawn_turn_thread_inner(state, session_id, req_json, prompt, true)
}

fn spawn_turn_thread_inner(
    state: Arc<DesktopState>,
    session_id: String,
    mut req_json: Value,
    prompt: String,
    allow_task_spec: bool,
) -> Result<(), (u16, String)> {
    let ledger = state
        .open_ledger()
        .map_err(|e| (500, e))?;
    let pre_events = ledger
        .read_session(&session_id)
        .map_err(|e| (500, e.to_string()))?;
    if let Err(err) = crate::session_mode::profile_for_session(&pre_events) {
        return Err((400, err));
    }
    let pre_mode = crate::session_mode::session_mode(&pre_events);
    let is_solve = pre_mode == research_tools::paper_key::Mode::Solve;
    let is_explore = pre_mode == research_tools::paper_key::Mode::Explore;
    if is_solve
        && research_tools::solve_state::SolveState::from_events(&pre_events)
            .setup
            .is_none()
    {
        return Err((400, "Solve session requires setup before running a turn".to_string()));
    }
    if is_explore {
        crate::idea_chat::validate_explore_turn_preconditions(&state, &session_id, &pre_events, &req_json)?;
    }

    let activity = crate::session_lifecycle::reserve_turn(&state, &session_id)?;
    {
        let mut active = state
            .active_turns
            .lock()
            .map_err(|_| (500, "active turn lock poisoned".to_string()))?;
        if !active.insert(session_id.clone()) {
            return Err((409, format!("a turn is already running for `{session_id}`")));
        }
    }
    // `provider: "claude-cli"` / `"antigravity"` (or a session bound to one) runs on that
    // subscription-CLI route; anything else on the in-core API route. A session never mixes
    // routes.
    if allow_task_spec {
        let req_prov = req_json.get("provider").and_then(Value::as_str).map(str::trim);
        let bound_route = state.load_meta(&session_id).and_then(|m| m.route);
        if matches!(req_prov, Some("claude-cli" | "antigravity"))
            || matches!(bound_route.as_deref(), Some("claude-cli" | "antigravity"))
        {
            if let Ok(mut active) = state.active_turns.lock() {
                active.remove(&session_id);
            }
            return Err((
                400,
                "Investigate v2 tasks require an API or ChatGPT provider until `cli_turn.rs` passes `CORE_TOOL_PROFILE`.".to_string(),
            ));
        }
    }
    let on_cli_route = match crate::cli_turn::wants_cli_route(&state, &session_id, &req_json) {
        Ok(v) => v,
        Err(e) => {
            if let Ok(mut active) = state.active_turns.lock() {
                active.remove(&session_id);
            }
            return Err(e);
        }
    };
    if is_explore
        && on_cli_route.is_some()
        && !crate::session_mode::DESKTOP_MODE_EXPLORE_CLI_ENABLED
    {
        if let Ok(mut active) = state.active_turns.lock() {
            active.remove(&session_id);
        }
        return Err((400, crate::idea_chat::EXPLORE_CHAT_CLI_UNSUPPORTED_MSG.to_string()));
    }
    if allow_task_spec && on_cli_route.is_some() {
        if let Ok(mut active) = state.active_turns.lock() {
            active.remove(&session_id);
        }
        return Err((
            400,
            "Investigate v2 tasks require an API or ChatGPT provider until `cli_turn.rs` passes `CORE_TOOL_PROFILE`.".to_string(),
        ));
    }

    // Register stop handles before spawning the worker thread so an immediate `POST .../stop`
    // after `202 Accepted` reaches both CLI and in-core API/ChatGPT turns.
    let (registered_cli, registered_api) = if let Some(kind) = on_cli_route {
        match crate::cli_turn::Registered::new(&state, &session_id, kind) {
            Ok(r) => (Some((r, kind)), None),
            Err(e) => {
                if let Ok(mut active) = state.active_turns.lock() {
                    active.remove(&session_id);
                }
                return Err((500, e));
            }
        }
    } else {
        match ApiTurnGuard::new(&state, &session_id) {
            Ok(g) => (None, Some(g)),
            Err(e) => {
                if let Ok(mut active) = state.active_turns.lock() {
                    active.remove(&session_id);
                }
                return Err((500, e));
            }
        }
    };

    let paper_route = if on_cli_route.is_some() {
        crate::investigation::PaperRoute::Cli
    } else {
        crate::investigation::PaperRoute::InCore
    };
    let is_v6_task = if allow_task_spec {
        match crate::investigation_tasks::prepare_task(&state, &session_id, &mut req_json) {
            Ok(v) => v,
            Err(error) => {
                if let Ok(mut active) = state.active_turns.lock() { active.remove(&session_id); }
                return Err(error);
            }
        }
    } else {
        false
    };
    if !is_v6_task && !is_solve && !is_explore {
        if let Err(error) =
            crate::investigation::prepare(&state, &session_id, &mut req_json, &prompt, paper_route)
        {
            if let Ok(mut active) = state.active_turns.lock() { active.remove(&session_id); }
            return Err(error);
        }
    }

    let spawn_fail_req = is_v6_task.then(|| req_json.clone());
    let thread_state = Arc::clone(&state);
    let thread_session = session_id.clone();
    std::thread::Builder::new()
        .name(format!("turn-{session_id}"))
        .spawn(move || {
            let _activity = activity;
            let (outcome, cancelled) = match (&registered_cli, &registered_api) {
                (Some((reg, kind)), _) => {
                    let caller = format!("{}:{}", kind.ledger_route(), thread_session);
                    let res = crate::investigation_tasks::record_supplied_for_caller(
                        &thread_state, &thread_session, &req_json, &caller,
                    ).and_then(|()| {
                        crate::cli_turn::run_cli_turn(&thread_state, &thread_session, &req_json, &prompt, &reg.stop, *kind)
                    });
                    (res, reg.stop.is_stopped())
                }
                (_, Some(api_guard)) => {
                    let res = run_session_turn(&thread_state, &thread_session, &req_json, &prompt, &api_guard.cancel);
                    (res, api_guard.cancel.is_cancelled())
                }
                (None, None) => (Err("missing turn registration".into()), false),
            };
            let outcome = if is_explore {
                outcome
            } else {
                crate::investigation_finish::finish_with_cancel(
                    &thread_state, &thread_session, &req_json, outcome, cancelled,
                )
            };
            drop(registered_cli);
            drop(registered_api);
            if let Ok(mut active) = thread_state.active_turns.lock() {
                active.remove(&thread_session);
            }
            match outcome {
                Ok(text) => {
                    thread_state.sse.emit(
                        &thread_session,
                        "turn_complete",
                        json!({ "session": thread_session, "text": text }),
                    );
                }
                Err(err) => {
                    thread_state.sse.emit(
                        &thread_session,
                        "turn_error",
                        json!({ "session": thread_session, "error": err }),
                    );
                }
            }
        })
        .map_err(|e| {
            let err = format!("failed to spawn solver thread: {e}");
            if let Some(req_meta) = &spawn_fail_req {
                crate::investigation_tasks::fail_task_on_spawn_error(&state, &session_id, req_meta, &err);
            }
            if let Ok(mut active) = state.active_turns.lock() {
                active.remove(&session_id);
            }
            (500, err)
        })?;
    Ok(())
}

fn run_session_turn(
    state: &Arc<DesktopState>,
    session_id: &str,
    req: &Value,
    prompt: &str,
    cancel: &CancelToken,
) -> Result<String, String> {
    if cancel.is_cancelled() {
        return Err("stopped by user".into());
    }
    let pre_ledger = state.open_ledger()?;
    let pre_events = pre_ledger.read_session(session_id).map_err(|e| e.to_string())?;
    match crate::session_mode::session_mode(&pre_events) {
        research_tools::paper_key::Mode::Solve => {
            return crate::solve_turn_routes::run_desktop_solve_turn(state, session_id, req, prompt, cancel);
        }
        research_tools::paper_key::Mode::Explore => {
            return crate::idea_chat::run_desktop_explore_turn(state, session_id, req, prompt, cancel);
        }
        _ => {}
    }
    let meta = state.load_meta(session_id);
    let ui = state.load_ui_settings();
    let (reasoning_effort, subagent) =
        crate::subagents::resolve_turn_options(state, session_id, req, meta.clone());
    let (provider, model_requested, model) = crate::agent_models::resolve_orchestrator_model(
        subagent.as_ref(),
        req,
        meta.as_ref(),
        &ui,
    )?;

    let max_turns = parse_positive_limit(&req, "max_turns", DEFAULT_MAX_TURNS)?;
    let max_tokens = parse_positive_limit(&req, "max_tokens", DEFAULT_MAX_TOKENS)?;
    let model = agent::admit_turn_inputs(&model, max_turns, max_tokens, prompt)?;
    if cancel.is_cancelled() {
        return Err("stopped by user".into());
    }

    let env = Arc::new(state.research_env_for_session(session_id)?);
    let prepared_paper_reader = crate::paper_reader::prepare_for_turn(
        state,
        &env,
        &ui,
        req,
        session_id,
        provider,
        &model,
    )?;
    let project_context = crate::paper_reader::append_reader_guidance(
        crate::investigation::turn_context(crate::project_context::brief(state, session_id)?, req),
        prepared_paper_reader.is_some(),
    );
    let transport = state.build_transport(provider, &model)?;
    let in_core_caller = format!("agent:{}:{}", transport.info().provider, session_id);
    crate::investigation_tasks::record_supplied_for_caller(state, session_id, req, &in_core_caller)?;
    let v_built = crate::agent_models::resolve_optional_role_transport(
        state,
        &ui,
        req,
        "full_verifier",
        provider,
        &model,
    );
    let s_built = crate::agent_models::resolve_optional_role_transport(
        state,
        &ui,
        req,
        "strategist",
        provider,
        &model,
    );
    let compute_built = crate::agent_models::resolve_worker_transport(
        state,
        &ui,
        req,
        "compute_worker",
        provider,
        &model,
    );
    let lit_built = crate::agent_models::resolve_worker_transport(
        state,
        &ui,
        req,
        "literature_worker",
        provider,
        &model,
    );
    let lean_built = crate::agent_models::resolve_worker_transport(
        state,
        &ui,
        req,
        "lean_worker",
        provider,
        &model,
    );
    let explore_built = crate::agent_models::resolve_worker_transport(
        state,
        &ui,
        req,
        "explorer_worker",
        provider,
        &model,
    );
    let active_subagent_id = subagent.as_ref().map(|s| s.id.as_str());
    let custom_built: Vec<(crate::subagents::SubagentDef, crate::agent_models::BuiltWorkerTransport)> =
        crate::subagents::load_subagents(&state.cfg.data_dir)
            .into_iter()
            .filter(|sa| Some(sa.id.as_str()) != active_subagent_id)
            .filter_map(|sa| {
                crate::agent_models::resolve_custom_subagent_transport(state, &sa, provider, &model)
                    .map(|built| (sa, built))
            })
            .collect();
    let ledger = state.open_ledger()?;
    let existing = ledger.read_session(session_id).map_err(|e| e.to_string())?;
    let mode = crate::session_mode::session_mode(&existing);
    let profile = crate::session_mode::profile_for_session(&existing)?;
    let is_investigation = mode == research_tools::paper_key::Mode::Investigate;
    let lean_router = Some(build_lean_router(Arc::clone(state), Arc::clone(&env), session_id)?);

    let (router, containment, contained) = crate::routers::build_desktop_router_for_profile(
        Arc::clone(state),
        Arc::clone(&env),
        session_id,
        profile.name,
    )?;

    let guardrails = GuardrailConfig {
        verification_mode: req
            .get("verification_mode")
            .and_then(Value::as_bool)
            .or_else(|| meta.as_ref().map(|m| m.verification_mode))
            .unwrap_or(false),
        calculation_mode: req
            .get("calculation_mode")
            .and_then(Value::as_bool)
            .or_else(|| meta.as_ref().map(|m| m.calculation_mode))
            .unwrap_or(false),
        pinned_conventions: req
            .get("pinned_conventions")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| meta.as_ref().and_then(|m| m.pinned_conventions.clone()))
            .or(ui.pinned_conventions),
        ..GuardrailConfig::default()
    };
    let paper_reading_turn = req.get("_paper_map_request").is_some()
        || req.get("_paper_branch_request").is_some()
        || req.get("_paper_conventions_request").is_some()
        || crate::investigation_tasks::is_task_turn(req);
    let delegation_cfg = crate::turn_delegation::build_delegation_config(
        crate::turn_delegation::WorkerTransportSet {
            compute: compute_built.as_ref(),
            literature: lit_built.as_ref(),
            lean: lean_built.as_ref(),
            explorer: explore_built.as_ref(),
            lean_router: lean_router.as_ref(),
            paper_reader: prepared_paper_reader.as_ref(),
            custom_subagents: &custom_built,
            pinned_conventions: guardrails.pinned_conventions.clone(),
            is_investigation,
            paper_reading_turn,
        },
    );
    let interactive_plan_mode = req.get("interactive_plan_mode").and_then(Value::as_bool).unwrap_or(false);
    let pause_after_explore = req.get("pause_after_explore").and_then(Value::as_bool).unwrap_or(false);
    let human_channel = crate::hitl::DesktopHumanChannel::new(Arc::clone(state), session_id);
    let roles = AutonomousRoles {
        verifier: v_built.as_ref().map(|(t, m)| (&**t as &dyn agent::Transport, m.as_str())),
        strategist: s_built.as_ref().map(|(t, m)| (&**t as &dyn agent::Transport, m.as_str())),
        delegation: Some(delegation_cfg),
        human: Some(&human_channel),
    };
    let final_turn_tools = if crate::investigation_tasks::is_task_turn(req) {
        vec![
            research_tools::map_defs::RECORD_MAP_READING.to_string(),
            research_tools::map_defs::RECORD_CONTEXT_CARDS.to_string(),
        ]
    } else {
        Vec::new()
    };
    let auto_cfg = AutonomousConfig {
        guardrails,
        project_context,
        use_strategist: req.get("use_strategist").and_then(Value::as_bool).unwrap_or(false),
        interactive_plan_mode,
        pause_after_explore,
        final_turn_tools,
        ..AutonomousConfig::default()
    };

    let has_pinned_paper = is_investigation
        && crate::investigation::latest(&existing, crate::investigation_skeleton::EVENT_INVESTIGATION_PAPER)
            .is_some();
    let mut sink = SseEventSink::new(Arc::clone(&state.sse), session_id).with_model_title(
        !has_pinned_paper
            && meta.as_ref().is_some_and(crate::state::SessionMeta::allows_model_title)
            && crate::routes_session::model_session_title(&existing).is_none(),
    );

    let has_started = existing.iter().any(|e| e.kind == "session.start");
    let outcome = if !has_started {
        let base_prompt = crate::investigation_system_prompt::base_system_prompt(&existing);
        let system_prompt = match &subagent {
            Some(sa) => crate::subagents::apply_subagent_to_system_prompt(base_prompt, sa),
            None => base_prompt.to_string(),
        };
        let cfg = AgentConfig {
            prompt: prompt.to_string(),
            model_requested,
            model,
            system_prompt,
            max_turns,
            max_tokens,
            containment,
            contained,
            reasoning_effort,
        };
        run_autonomous_research_loop(
            &*transport,
            &roles,
            &router,
            &ledger,
            &env,
            &cfg,
            &auto_cfg,
            Some(cancel),
            &mut sink,
        )?
    } else {
        let defs = router.registry().defs();
        let expected_defs: Vec<tools::ToolDef> = defs.iter().map(|d| (*d).clone()).collect();
        inspect_session_for_resume_with_profile(
            &ledger,
            session_id,
            router.policy().version.as_str(),
            &expected_defs,
            router.tool_profile(),
        )
        .map_err(|e| e.to_string())?;
        let eff_prompt = match &subagent {
            Some(sa) => crate::subagents::apply_subagent_to_turn_prompt(sa, prompt),
            None => prompt.to_string(),
        };
        let cfg = ResumeConfig {
            prompt: eff_prompt,
            model_requested,
            model,
            system_prompt: None,
            max_turns,
            max_tokens,
            containment,
            contained,
            reasoning_effort,
        };
        resume_autonomous_research_loop(
            &*transport,
            &roles,
            &router,
            &ledger,
            &env,
            &cfg,
            &auto_cfg,
            Some(cancel),
            &mut sink,
        )?
    };

    match outcome {
        SessionOutcome::Aborted { reason, .. } => Err(reason),
        SessionOutcome::Completed { .. }
        | SessionOutcome::Refusal { .. }
        | SessionOutcome::Paused { .. } => Ok(sink.final_text().to_string()),
    }
}

fn parse_positive_limit(req: &Value, field: &str, default: u32) -> Result<u32, String> {
    match req.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(n) if n >= 1 => Ok(n),
            _ => Err(format!("{field} must be >= 1")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::parse_positive_limit;
    use serde_json::json;

    #[test]
    fn explicit_zero_limits_fail_closed_while_missing_or_null_default() {
        assert_eq!(parse_positive_limit(&json!({}), "max_turns", 16).unwrap(), 16);
        assert_eq!(parse_positive_limit(&json!({ "max_turns": null }), "max_turns", 16).unwrap(), 16);
        assert_eq!(parse_positive_limit(&json!({ "max_turns": 3 }), "max_turns", 16).unwrap(), 3);
        assert!(parse_positive_limit(&json!({ "max_turns": 0 }), "max_turns", 16).is_err());
        assert!(parse_positive_limit(&json!({ "max_tokens": 0 }), "max_tokens", 8192).is_err());
        assert!(parse_positive_limit(&json!({ "max_turns": -1 }), "max_turns", 16).is_err());
    }
}
