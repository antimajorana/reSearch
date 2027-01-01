//! Solve CLI Verifier (`#22`): supports `claude-cli` and `antigravity` as first-class Solve
//! Verifier routes alongside in-core API/ChatGPT/Ollama providers.
//!
//! Launches the vendor CLI against `core.exe` with `CORE_TOOL_PROFILE=solve/1` and
//! `CORE_SOLVE_ROLE=verifier`, isolated `<sid>-vrf` sandbox & Python worker, relay callers
//! `[verifier:solve, host:check]`, and host-enforced `report_verdict` ledger persistence.

#[path = "solve_cli_verifier_flow.rs"]
mod flow;
#[path = "solve_cli_verifier_resolve.rs"]
mod resolve;

pub use self::flow::{handle_cli_review_steps, run_cli_finish_review_batches, run_solve_review_route};
pub use self::resolve::{
    check_cli_verifier_connected, resolve_assigned_solve_verifier, resolve_solve_verifier,
    verifier_sandbox_id, CliVerifierTarget, SolveVerifierRoute,
};

use self::flow::collect_batch_outcome;
use self::resolve::cli_setup_for_kind;
use crate::cli_relay::UiRelay;
use crate::cli_turn_setup::{check_sandbox_id, core_env_for_profile, path_str, resolve_core_exe, CliRouteKind};
use crate::state::DesktopState;
use agent::verifier_loop::{SolveReviewOutcome, SOLVE_VERIFIER_KIND};
use agent::CancelToken;
use cli_route::core_tools::{
    core_verifier_tool_set, CORE_SOLVE_ROLE_ENV, CORE_SOLVE_ROLE_VERIFIER,
};
use cli_route::{run_turn, CoreLaunch, EventSink, Recorder, SessionGuard, StopHandle, TurnSpec};
use ledger::AppendedEvent;
use research_tools::policy_preset::{SOLVE_CHECK_CALLER, SOLVE_VERIFIER_CALLER};
use research_tools::proof_closure::closure_entries;
use research_tools::solve_model::compute_review_independence;
use research_tools::solve_state::SolveState;
use research_tools::solve_verifier_core::{
    build_solve_review_prompt_with_code, effective_solver_role, extract_sympy_code_by_call,
    solve_verifier_system_prompt, validate_target_batch, SOLVE_VERIFIER_CLOSURE_CHAR_BUDGET,
};
use research_tools::tool_profile::PROFILE_SOLVE_V1;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::Arc;
use tools::canon::random_hex;

const CORE_VERIFIER_TARGETS_ENV: &str = "CORE_VERIFIER_TARGETS";
const CORE_VERIFIER_BATCH_ID_ENV: &str = "CORE_VERIFIER_BATCH_ID";
const CORE_VERIFIER_PROVIDER_ENV: &str = "CORE_VERIFIER_PROVIDER";
const CORE_VERIFIER_MODEL_ENV: &str = "CORE_VERIFIER_MODEL";
const CORE_VERIFIER_RAW_BLOB_ENV: &str = "CORE_VERIFIER_RAW_BLOB";
const CORE_VERIFIER_SCRATCH_ENV: &str = "CORE_VERIFIER_SCRATCH";
const CORE_VERIFIER_PYCACHE_ENV: &str = "CORE_VERIFIER_PYCACHE";
pub(crate) const VERIFIER_EVENT_VERSION: u32 = 1;

struct CliTurnStopGuard<'a> {
    state: &'a DesktopState,
    session_id: String,
}

impl<'a> CliTurnStopGuard<'a> {
    fn register(state: &'a DesktopState, session_id: &str, kind: CliRouteKind, stop: &StopHandle) -> Option<Self> {
        let mut map = state.cli_turns.lock().ok()?;
        if map.contains_key(session_id) {
            return None;
        }
        map.insert(session_id.to_string(), (kind, stop.clone()));
        Some(Self { state, session_id: session_id.to_string() })
    }
}

impl Drop for CliTurnStopGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.state.cli_turns.lock() {
            map.remove(&self.session_id);
        }
    }
}

struct VerifierCliSink<'a> {
    cancel: Option<&'a CancelToken>,
    stop: &'a StopHandle,
}

impl EventSink for VerifierCliSink<'_> {
    fn on_event(&mut self, _receipt: &AppendedEvent, _kind: &str, _data: &Value) -> Result<(), String> {
        if self.cancel.is_some_and(CancelToken::is_cancelled) {
            self.stop.stop();
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_cli_solve_verifier_batch(
    state: &Arc<DesktopState>,
    research: &Arc<ResearchEnv>,
    session_id: &str,
    target: &CliVerifierTarget,
    target_entry_ids: &[String],
    batch_idx: u32,
    stop_opt: Option<&StopHandle>,
    cancel: Option<&CancelToken>,
) -> Result<SolveReviewOutcome, String> {
    if target.role.model.trim().is_empty() {
        return Err("verifier model name must not be empty".into());
    }
    let targets = validate_target_batch(target_entry_ids)?;
    let ledger = state.open_ledger()?;
    let events = ledger
        .read_session(session_id)
        .map_err(|e| format!("cannot read session `{session_id}`: {e}"))?;
    let folded = SolveState::from_events(&events);
    let setup = folded
        .setup
        .as_ref()
        .ok_or("cannot run Solve verifier before `solve.setup` is recorded")?
        .clone();

    for tid in &targets {
        let entry = folded
            .entry(tid)
            .ok_or_else(|| format!("target step `{tid}` not found in session `{session_id}`"))?;
        if entry.superseded_by.is_some() {
            return Err(format!("target step `{tid}` is superseded; review its replacement instead"));
        }
    }

    let is_cancelled = || {
        stop_opt.is_some_and(StopHandle::is_stopped) || cancel.is_some_and(CancelToken::is_cancelled)
    };
    if is_cancelled() {
        let _ = ledger.append_with_hash(
            session_id,
            "verifier.cancelled",
            VERIFIER_EVENT_VERSION,
            &json!({
                "kind": SOLVE_VERIFIER_KIND,
                "caller": SOLVE_VERIFIER_CALLER,
                "target_entry_ids": targets,
                "model_calls_used": 0,
            }),
        );
        return Err("Solve review cancelled.".into());
    }

    let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
    let closure = closure_entries(&folded.entries, &target_refs);
    let code_by_call = extract_sympy_code_by_call(&events, Some(&ledger));
    let sys_prompt = solve_verifier_system_prompt(&targets);
    let review_prompt = build_solve_review_prompt_with_code(
        &setup,
        &folded,
        &targets,
        &closure,
        &code_by_call,
        SOLVE_VERIFIER_CLOSURE_CHAR_BUDGET,
    );
    let full_prompt = format!(
        "{sys_prompt}\n\n## Verification batch ({})\n\
         Use your scoped MCP tools (`ledger_query`, `expr_show`, `sympy_eval`, `check_run`, \
         `read_paper_lines`, `search_paper_passages`) to verify the target step(s), then call \
         `report_verdict` before ending your turn.\n\n{review_prompt}",
        targets.join(", ")
    );
    let effective_solver = effective_solver_role(&setup, &events);
    let independence = compute_review_independence(&effective_solver, &target.role);

    let (vendor, allowed_env, allow_env_auth, cli_exe) = cli_setup_for_kind(state, target.kind)?;
    let core_exe = resolve_core_exe(&state.cfg)?;

    let vrf_sid = verifier_sandbox_id(session_id);
    let audit_session = format!("verifier:{vrf_sid}");
    let vrf_sdir = state.cfg.data_dir.join("sessions").join(&vrf_sid);
    let vrf_work = vrf_sdir.join(match target.kind {
        CliRouteKind::Claude => "work",
        CliRouteKind::Antigravity => "agy",
        CliRouteKind::Codex => "codex",
    });
    let (vrf_scratch, vrf_pycache) = (vrf_sdir.join("scratch"), vrf_sdir.join("pycache"));
    let check_sdir = state.cfg.data_dir.join("sessions").join(check_sandbox_id(session_id));
    let (check_scratch, check_pycache) = (check_sdir.join("scratch"), check_sdir.join("pycache"));
    for d in [&vrf_work, &vrf_scratch, &vrf_pycache, &check_scratch, &check_pycache] {
        std::fs::create_dir_all(d).map_err(|e| format!("could not create {}: {e}", d.display()))?;
    }
    let session_guard = SessionGuard::create(&state.cfg.data_dir, &vrf_sdir, &vrf_sid)?;

    let token = random_hex(32);
    let relay_decider = Arc::new(UiRelay { state: Arc::clone(state) });
    let relay = cli_route::relay::start_for_callers(
        state.open_ledger()?,
        session_id.to_string(),
        token.clone(),
        vec![SOLVE_VERIFIER_CALLER.to_string(), SOLVE_CHECK_CALLER.to_string()],
        relay_decider,
    )
    .map_err(|e| format!("could not start verifier approval relay: {e}"))?;

    let batch_id = format!("rv-cli-{batch_idx}-{}", random_hex(4));
    let prompt_blob = ledger
        .put_blob(full_prompt.as_bytes())
        .map_err(|e| format!("verifier prompt put_blob failed: {e}"))?;

    let before_seq = ledger
        .append_with_hash(
            session_id,
            "verifier.request",
            VERIFIER_EVENT_VERSION,
            &json!({
                "kind": SOLVE_VERIFIER_KIND,
                "caller": SOLVE_VERIFIER_CALLER,
                "batch_id": batch_id,
                "target_entry_ids": targets,
                "provider": target.role.provider,
                "model": target.role.model,
                "call_index": 1,
                "audit_session": audit_session,
                "raw_blob": prompt_blob,
            }),
        )
        .map_err(|e| format!("failed to record verifier.request: {e}"))?
        .seq;

    let mut core = CoreLaunch {
        exe: core_exe,
        env: core_env_for_profile(
            &state.cfg,
            session_id,
            &token,
            &relay.addr,
            &vrf_scratch,
            &vrf_pycache,
            research.workspace_root.as_deref(),
            research_tools::paper_key::Mode::Solve,
            PROFILE_SOLVE_V1,
            Some((&check_scratch, &check_pycache)),
        ),
    };
    core.env.insert("CORE_CALLER_ROUTE".into(), target.kind.ledger_route().into());
    core.env.insert(CORE_SOLVE_ROLE_ENV.into(), CORE_SOLVE_ROLE_VERIFIER.into());
    core.env.insert(
        CORE_VERIFIER_TARGETS_ENV.into(),
        serde_json::to_string(&targets).unwrap_or_else(|_| targets.join(",")),
    );
    core.env.insert(CORE_VERIFIER_BATCH_ID_ENV.into(), batch_id.clone());
    core.env.insert(CORE_VERIFIER_PROVIDER_ENV.into(), target.role.provider.clone());
    core.env.insert(CORE_VERIFIER_MODEL_ENV.into(), target.role.model.clone());
    core.env.insert(CORE_VERIFIER_RAW_BLOB_ENV.into(), prompt_blob.clone());
    core.env.insert(CORE_VERIFIER_SCRATCH_ENV.into(), path_str(&vrf_scratch));
    core.env.insert(CORE_VERIFIER_PYCACHE_ENV.into(), path_str(&vrf_pycache));

    let verifier_tools = core_verifier_tool_set(Arc::clone(research))?;
    let mut start_fields = json!({
        "caller": SOLVE_VERIFIER_CALLER,
        "role": "verifier",
        "target_session": session_id,
        "batch_id": batch_id,
        "target_entry_ids": targets,
        "tool_profile": PROFILE_SOLVE_V1,
    });
    if !allowed_env.is_empty() {
        start_fields["env_auth_vars_allowed"] = json!(allowed_env);
    }
    let tool_config = match target.kind {
        CliRouteKind::Claude => vrf_sdir.join(cli_route::TOOL_CONFIG_FILE),
        CliRouteKind::Antigravity => vrf_work.join(cli_route::antigravity::TOOL_CONFIG_REL),
        CliRouteKind::Codex => vrf_sdir.join("codex-mcp.toml"),
    };

    let fallback_stop = StopHandle::new();
    let stop_ref = stop_opt.unwrap_or(&fallback_stop);
    let _stop_guard = if stop_opt.is_none() {
        CliTurnStopGuard::register(state, session_id, target.kind, stop_ref)
    } else {
        None
    };

    let spec = TurnSpec {
        session: &audit_session,
        exe: &cli_exe,
        work_dir: &vrf_work,
        tool_config: &tool_config,
        core: &core,
        model: &target.role.model,
        reasoning_effort: None,
        prompt: &full_prompt,
        tool_defs: &verifier_tools.defs,
        policy_version: &verifier_tools.policy_version,
        start_kind: "verifier.cli_start",
        start_fields,
        inherit_stderr: false,
        allow_env_auth,
    };
    let rec = Recorder {
        ledger: state.open_ledger()?,
        session: audit_session.clone(),
    };
    let mut sink = VerifierCliSink { cancel, stop: stop_ref };
    let turn_res = run_turn(vendor.as_ref(), &rec, &mut sink, &spec, stop_ref);
    drop(_stop_guard);
    drop(relay);
    drop(session_guard);

    collect_batch_outcome(
        &ledger,
        session_id,
        before_seq,
        &batch_id,
        &audit_session,
        &prompt_blob,
        targets,
        target,
        independence,
        is_cancelled(),
        turn_res,
    )
}
