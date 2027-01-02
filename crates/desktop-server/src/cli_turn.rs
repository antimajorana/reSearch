//! Desktop turns on the subscription-CLI routes: the Claude subscription route
//! (`provider: "claude-cli"`) and the Antigravity route (`provider: "antigravity"`).
//!
//! An unmodified vendor CLI the user signed into runs the agent loop through `cli_route`.
//! re:Search's tools are served by `core.exe` over MCP (with the session's workspace and
//! the research policy), every call of them goes through the router in `core.exe`, and
//! approvals are answered by a person on the desktop approval cards. Events go to the
//! ledger and to the same SSE events the API route emits. Later turns replay a bounded
//! transcript of the session.
//!
//! On the Claude route the model gets ONLY those tools. On the Antigravity route the CLI
//! keeps its built-in tools, which re:Search asks it to deny ([`cli_route::antigravity`]).

use crate::cli_relay::UiRelay;
pub use crate::cli_turn_setup::{session_route, CliRouteKind, DEFAULT_CLI_MODEL};
pub(crate) use crate::cli_turn_setup::wants_cli_route;
use crate::cli_turn_cap::CapWatchSink;
use crate::cli_turn_setup::{
    core_env_for_profile, path_str, pick_model_for_turn, resolve_cli_turn_profile,
    resolve_core_exe, route_of_first_start,
};
use crate::mode_driver::{driver_for, CliPromptRequest};
use crate::routes_session::ApiResult;
use crate::state::{DesktopState, SessionMeta};
use crate::turn_runner::SseEventSink;
use cli_route::antigravity::Antigravity;
use cli_route::claude::ClaudeCode;
use cli_route::codex::CodexCli;
use cli_route::core_tools::core_tool_set_for_profile;
use cli_route::{run_turn, CoreLaunch, Recorder, SessionGuard, StopHandle, TurnEnd, TurnSpec, VendorCli};
use research_tools::tool_profile::TOOL_PROFILE_FIELD;
use research_tools::{strip_verbatim_prefix, validate_session_id};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tools::canon::random_hex;

/// A subscription-CLI turn's stop handle, registered in [`DesktopState::cli_turns`] before its
/// thread is spawned (so a stop right after the 202 reaches it); removed when dropped.
pub(crate) struct Registered {
    state: Arc<DesktopState>,
    session: String,
    pub(crate) stop: StopHandle,
}

impl Registered {
    pub(crate) fn new(state: &Arc<DesktopState>, session_id: &str, kind: CliRouteKind) -> Result<Registered, String> {
        let stop = StopHandle::new();
        state
            .cli_turns
            .lock()
            .map_err(|_| "turn registry poisoned".to_string())?
            .insert(session_id.to_string(), (kind, stop.clone()));
        Ok(Registered { state: Arc::clone(state), session: session_id.to_string(), stop })
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        if let Ok(mut map) = self.state.cli_turns.lock() {
            map.remove(&self.session);
        }
    }
}

/// Run one desktop turn on a subscription-CLI route; returns the final reply text.
pub(crate) fn run_cli_turn(
    state: &Arc<DesktopState>,
    session_id: &str,
    req: &Value,
    message: &str,
    stop: &StopHandle,
    kind: CliRouteKind,
) -> Result<String, String> {
    if stop.is_stopped() {
        return Err("turn stopped by the user".to_string());
    }
    // Locating the CLI follows the configured environment (tests point it at a fake).
    let env_lookup = |n: &str| state.env_var(n);
    // Billing safety checks credential vars against both the real process environment and
    // `connection_env` (a test map can add a blocked credential var, never hide a real one),
    // while opt-in bypass flags come strictly from the real process environment.
    let auth_env = |n: &str| {
        if n == cli_route::env_auth::ALLOW_ENV_AUTH_VAR
            || n == cli_route::antigravity::ALLOW_ENV_AUTH_VAR
            || n == cli_route::codex::ALLOW_CODEX_ENV_AUTH_VAR
        {
            std::env::var_os(n)
        } else {
            std::env::var_os(n).or_else(|| state.env_var(n))
        }
    };
    // Billing safety: nothing is started while blocked environment credentials are set.
    let (vendor, allowed_env, allow_env_auth, explicit_exe): (Box<dyn VendorCli>, Vec<&str>, bool, Option<&Path>) =
        match kind {
            CliRouteKind::Claude => {
                let allowed = cli_route::env_auth::check(ClaudeCode.env_auth_vars(), &auth_env)?;
                (Box::new(ClaudeCode), allowed, cli_route::env_auth::opted_in(&auth_env), state.cfg.claude_exe.as_deref())
            }
            CliRouteKind::Antigravity => {
                let allowed = cli_route::antigravity::check_env_auth(&auth_env)?;
                let opted = cli_route::env_auth::flag_set(cli_route::antigravity::ALLOW_ENV_AUTH_VAR, &auth_env);
                (Box::new(Antigravity::new()), allowed, opted, state.cfg.agy_exe.as_deref())
            }
            CliRouteKind::Codex => {
                let allowed = cli_route::codex::check_env_auth(&auth_env)?;
                let opted = cli_route::env_auth::flag_set(cli_route::codex::ALLOW_CODEX_ENV_AUTH_VAR, &auth_env);
                (Box::new(CodexCli), allowed, opted, state.cfg.codex_exe.as_deref())
            }
        };
    if stop.is_stopped() {
        return Err("turn stopped by the user".to_string());
    }
    let meta = state.load_meta(session_id);
    let allow_model_title = meta.as_ref().is_some_and(SessionMeta::allows_model_title);
    let ui = state.load_ui_settings();
    let (reasoning_effort, subagent) =
        crate::subagents::resolve_turn_options(state, session_id, req, meta.clone());
    let model = pick_model_for_turn(Some(state), req, meta.as_ref(), &ui, kind, reasoning_effort.as_deref())?;
    let conventions = req["pinned_conventions"].as_str()
        .or_else(|| meta.as_ref().and_then(|session| session.pinned_conventions.as_deref()))
        .or(ui.pinned_conventions.as_deref()).map(str::to_owned);
    let model = model.trim().to_string();
    if model.is_empty() {
        return Err("model name is empty".to_string());
    }
    if message.trim().is_empty() {
        let allows_empty = ledger::Ledger::open_readonly(&state.cfg.data_dir)
            .ok()
            .flatten()
            .and_then(|l| l.read_session(session_id).ok())
            .is_some_and(|evs| {
                driver_for(research_tools::tool_profile::session_mode_from_events(&evs))
                    .allows_empty_cli_prompt()
            });
        if !allows_empty {
            return Err("prompt must not be empty".to_string());
        }
    }
    if stop.is_stopped() {
        return Err("turn stopped by the user".to_string());
    }
    let cli_exe = vendor.locate(explicit_exe, &env_lookup)?;
    let core_exe = resolve_core_exe(&state.cfg)?;
    let research = Arc::new(state.research_env_for_session(session_id)?);
    let project_context = crate::investigation::turn_context(crate::project_context::brief(state, session_id)?, req);

    let ledger = state.open_ledger()?;
    let existing = ledger.read_session(session_id).map_err(|e| e.to_string())?;
    if let Some(route) = route_of_first_start(&existing).filter(|r| r != kind.ledger_route()) {
        return Err(format!("session `{session_id}` was started on route `{route}`; it cannot continue on {}", kind.name()));
    }
    if !existing.is_empty() {
        ledger.verify_session(session_id).map_err(|e| format!("cannot continue session `{session_id}`: {e}"))?;
    }
    let (mode, profile) = resolve_cli_turn_profile(&existing)?;
    let driver = driver_for(mode);
    if message.trim().is_empty() && !driver.allows_empty_cli_prompt() {
        return Err("prompt must not be empty".to_string());
    }
    let turn_start_seq = existing.last().map_or(0, |e| e.seq);
    let eff_msg = if driver.apply_subagent_to_cli_message() {
        match &subagent {
            Some(sa) => crate::subagents::apply_subagent_to_turn_prompt(sa, message),
            None => message.to_string(),
        }
    } else {
        message.to_string()
    };
    let needs_title = allow_model_title
        && crate::routes_session::model_session_title(&existing).is_none()
        && driver.allow_cli_model_title();
    let prompt_build = driver.build_cli_prompt(&CliPromptRequest {
        existing: &existing,
        ledger: Some(&ledger),
        eff_msg: &eff_msg,
        conventions: conventions.as_deref(),
        project_context: project_context.as_deref(),
        needs_title,
        has_python: state.cfg.python.is_some(),
        req: Some(req),
    });

    if prompt_build.prompt.trim().is_empty() {
        return Err("prompt must not be empty".to_string());
    }
    if stop.is_stopped() {
        return Err("turn stopped by the user".to_string());
    }

    validate_session_id(session_id).map_err(|e| e.to_string())?;
    let sdir = state.session_dir(session_id)?;
    // The CLI's working directory, an empty per-session folder; for Antigravity also the
    // CLI's workspace, holding `.agents/mcp_config.json` during the turn.
    let work = sdir.join(match kind {
        CliRouteKind::Claude => "work",
        CliRouteKind::Antigravity => "agy",
        CliRouteKind::Codex => "codex",
    });
    let (scratch, pycache) = (sdir.join("scratch"), sdir.join("pycache"));
    for d in [&work, &scratch, &pycache] {
        std::fs::create_dir_all(d).map_err(|e| format!("could not create {}: {e}", d.display()))?;
    }
    let check_dirs = driver.cli_check_dirs(state, session_id)?;
    let check_dir_refs = check_dirs
        .as_ref()
        .map(|(check_scratch, check_pycache)| (check_scratch.as_path(), check_pycache.as_path()));
    let session_guard = SessionGuard::create(&state.cfg.data_dir, &sdir, session_id)?;

    let token = random_hex(32);
    let relay_decider = Arc::new(UiRelay { state: Arc::clone(state) });
    let relay_callers = driver.cli_relay_callers(vendor.caller(session_id));
    let relay = if relay_callers.len() > 1 {
        cli_route::relay::start_for_callers(
            state.open_ledger()?,
            session_id.to_string(),
            token.clone(),
            relay_callers,
            relay_decider,
        )
    } else {
        cli_route::relay::start_for_caller(
            state.open_ledger()?,
            session_id.to_string(),
            token.clone(),
            relay_callers.into_iter().next().unwrap_or_else(|| vendor.caller(session_id)),
            relay_decider,
        )
    }
    .map_err(|e| format!("could not start the approval relay: {e}"))?;
    let workspace = research.workspace_root.clone();
    let mut core = CoreLaunch {
        exe: core_exe,
        env: core_env_for_profile(
            &state.cfg,
            session_id,
            &token,
            &relay.addr,
            &scratch,
            &pycache,
            workspace.as_deref(),
            mode,
            profile.name,
            check_dir_refs,
        ),
    };
    core.env.insert("CORE_CALLER_ROUTE".into(), kind.ledger_route().into());
    let tools = core_tool_set_for_profile(Arc::clone(&research), profile.name)?;

    let start_kind = if !existing.iter().any(|e| e.kind == "session.start") {
        "session.start"
    } else {
        "session.resume"
    };
    let mut start_fields = json!({
        "prompt": message,
        "provider": kind.provider_id(),
        "surface": "desktop",
        "allow_model_title": needs_title,
        "history_replayed": prompt_build.replayed,
        "history_chars": prompt_build.history_chars,
        "history_turns": prompt_build.turns_included,
        "history_turns_dropped": prompt_build.turns_dropped,
        "workspace_root": workspace.as_deref().map(|w| path_str(&strip_verbatim_prefix(w))),
        "workspace_revision": workspace.as_deref().and_then(agent::workspace_revision),
        "project_context": project_context,
        TOOL_PROFILE_FIELD: profile.name,
    });
    driver.enrich_cli_start_fields(start_kind, &prompt_build.prompt, &mut start_fields);
    if kind == CliRouteKind::Antigravity {
        start_fields["route_label"] = json!(crate::antigravity::AGY_LABEL);
        start_fields["vendor_builtin_tools"] = json!({
            "policy": "not removable from CLI init; denied via session --settings and aborted fail-closed if executed",
            "denied_permission_kinds": cli_route::antigravity::DENIED_KINDS,
            "fail_closed_on_builtin_execution": true,
        });
    } else if kind == CliRouteKind::Codex {
        start_fields["route_label"] = json!(crate::codex_cli::CODEX_LABEL);
    }
    if !allowed_env.is_empty() {
        start_fields["env_auth_vars_allowed"] = json!(allowed_env);
    }
    if req.get("solve_repair_continuation").and_then(Value::as_bool) == Some(true) {
        start_fields["repair_round"] = json!(true);
    }
    if let Some(ga) = req
        .get("guided_action")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        core.env
            .insert(cli_route::core_tools::CORE_GUIDED_ACTION_ENV.into(), ga.to_string());
        start_fields["guided_action"] = json!(ga);
    }
    let tool_config = match kind {
        CliRouteKind::Claude => sdir.join(cli_route::TOOL_CONFIG_FILE),
        CliRouteKind::Antigravity => work.join(cli_route::antigravity::TOOL_CONFIG_REL),
        CliRouteKind::Codex => sdir.join("codex-mcp.toml"),
    };
    let spec = TurnSpec {
        session: session_id,
        exe: &cli_exe,
        work_dir: &work,
        tool_config: &tool_config,
        core: &core,
        model: &model,
        reasoning_effort: reasoning_effort.as_deref(),
        prompt: &prompt_build.prompt,
        tool_defs: &tools.defs,
        policy_version: &tools.policy_version,
        start_kind,
        start_fields,
        inherit_stderr: false,
        allow_env_auth,
    };
    let rec = Recorder { ledger, session: session_id.to_string() };
    let mut sink = SseEventSink::new(Arc::clone(&state.sse), session_id);
    // F5-C2: a Solve turn is stopped at its model-call cap before another generation starts.
    let watch_cap = mode == research_tools::paper_key::Mode::Solve;
    let mut cap_sink = CapWatchSink::new(&mut sink, watch_cap, &state.cfg.data_dir, session_id, stop);
    let outcome = run_turn(vendor.as_ref(), &rec, &mut cap_sink, &spec, stop);
    drop(cap_sink);
    drop(relay);
    // Re-arm a cap stop (a user stop is kept) so the post-turn review, repair and pause run.
    let cap_stop = stop.clear_cap_stop();
    let report = outcome?;
    record_cli_turn_auth(state, kind, &report.end);
    let cli = kind.cli_name();
    // A turn stopped at the cap ended its leg like a completed turn, never like a user stop.
    let capped = cap_stop.is_some() && report.end == TurnEnd::Stopped;
    if capped || report.end == (TurnEnd::Completed { exit_code: Some(0), init_verified: true }) {
        drop(session_guard);
        let text = sink.final_text().to_string();
        let final_text = if text.is_empty() { report.final_text } else { text };
        let caller = vendor.caller(session_id);
        let post = driver.after_cli_turn_success(state, &research, session_id, turn_start_seq, &caller, &final_text, stop);
        if watch_cap {
            crate::cli_turn_cap::finalize_cli_done_calls(state, session_id);
        }
        return post.map(|()| final_text);
    }
    if watch_cap {
        crate::cli_turn_cap::finalize_cli_done_calls(state, session_id);
    }
    match report.end {
        TurnEnd::Completed { init_verified: false, .. } => match kind {
            CliRouteKind::Claude => Err("Claude Code ended without a verified system/init event; turn aborted".to_string()),
            CliRouteKind::Antigravity => Err(format!("{cli} ended without a verified init event; turn aborted")),
            CliRouteKind::Codex => Err(format!("{cli} ended without a verified handshake event; turn aborted")),
        },
        TurnEnd::Completed { exit_code, .. } => Err(format!("{cli} exited with code {exit_code:?}")),
        TurnEnd::Aborted(reason) => Err(format!("turn aborted: {reason}")),
        TurnEnd::Stopped => Err("turn stopped by the user".to_string()),
    }
}

/// Whether a CLI abort reason indicates an authentication / sign-in failure.
pub fn is_cli_auth_error(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    [
        "failed to authenticate",
        "oauth",
        "not logged in",
        "/login",
        "authentication required",
        "you are not logged into",
        "invalid api key",
        "sign-in expired",
        "sign-in required",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Update [`DesktopState::claude_auth_error`], [`DesktopState::agy_auth_error`], or [`DesktopState::codex_auth_error`] from a CLI turn outcome.
pub fn record_cli_turn_auth(state: &DesktopState, kind: CliRouteKind, end: &TurnEnd) {
    if kind == CliRouteKind::Claude {
        if let Ok(mut cache) = state.claude_auth_cache.lock() {
            *cache = None;
        }
    }
    let slot = match kind {
        CliRouteKind::Claude => &state.claude_auth_error,
        CliRouteKind::Antigravity => &state.agy_auth_error,
        CliRouteKind::Codex => &state.codex_auth_error,
    };
    let mut changed = false;
    match end {
        TurnEnd::Completed { .. } => {
            if let Ok(mut guard) = slot.lock() {
                changed = guard.take().is_some();
            }
        }
        TurnEnd::Aborted(reason) if is_cli_auth_error(reason) => {
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(reason.clone());
                changed = true;
            }
        }
        _ => {}
    }
    if changed {
        state.persist_cli_auth_errors();
    }
}

/// Delete the session's tool configs if no live turn owns them (left behind when re:Search was
/// killed before its cleanup ran). Called when a session is opened.
pub fn sweep_session_tool_config(state: &DesktopState, session_id: &str) {
    let live = state.active_turns.lock().map(|a| a.contains(session_id)).unwrap_or(true);
    if let Ok(dir) = state.session_dir(session_id) {
        cli_route::remove_stale_tool_config(&dir, live);
        if !live {
            let codex_cfg = dir.join("codex-mcp.toml");
            if codex_cfg.is_file() {
                let _ = std::fs::remove_file(codex_cfg);
            }
        }
    }
}

/// [`sweep_session_tool_config`] for every session, at server start.
pub fn sweep_all_tool_configs(state: &DesktopState) -> usize {
    let mut removed = cli_route::sweep_stale_tool_configs(&state.cfg.data_dir, &|id| {
        state.active_turns.lock().map(|a| a.contains(id)).unwrap_or(true)
    });
    if let Ok(rd) = std::fs::read_dir(state.cfg.data_dir.join("sessions")) {
        for entry in rd.flatten() {
            let name = entry.file_name();
            let id = name.to_string_lossy();
            let live = state.active_turns.lock().map(|a| a.contains(id.as_ref())).unwrap_or(true);
            let codex_cfg = entry.path().join("codex-mcp.toml");
            if !live && codex_cfg.is_file() && std::fs::remove_file(codex_cfg).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// `POST /api/sessions/{id}/stop`: delegates to [`crate::turn_control::handle_stop_turn`].
pub fn handle_stop_turn(state: &DesktopState, session_id: &str) -> ApiResult {
    crate::turn_control::handle_stop_turn(state, session_id)
}

#[cfg(test)]
#[path = "cli_turn_tests.rs"]
mod tests;
