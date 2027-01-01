//! [`ModeDriver`] implementation, sub-routes, CLI prompt synthesis, and static assets
//! for `Mode::Solve` (`H1`).

use crate::cli_turn_setup::{
    check_sandbox_id, path_str, CliPromptBuild, CORE_CHECK_PYCACHE_ENV, CORE_CHECK_SCRATCH_ENV,
    CORE_CHECK_TIMEOUT_ENV, DEFAULT_SOLVE_CHECK_TIMEOUT_S, SOLVE_HANDLE_SURVIVAL_LINE,
};
use crate::http_srv::{write_api_res, ParsedRequest};
use crate::mode_driver::{AssetEntry, CliPromptRequest, ModeDriver, RouteDispatch};
use crate::routes_session::{bad, internal, ApiResult};
use crate::session_lifecycle::is_turn_running;
use crate::session_mode::{profile_for_mode, LABEL_SOLVE, MODE_API_SOLVE};
use crate::state::DesktopState;
use crate::DesktopConfig;
use agent::CancelToken;
use cli_route::StopHandle;
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::policy_preset::SOLVE_CHECK_CALLER;
use research_tools::solve_model::{CheckOutcome, ReviewVerdict, StepOrigin, TaskKind};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::Tier;
use research_tools::tool_profile::MARKER_SOLVE_STARTED;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct SolveModeDriver;

pub static SOLVE_DRIVER: SolveModeDriver = SolveModeDriver;

const SOLVE_ASSETS: &[AssetEntry] = &[
    AssetEntry {
        path: "/assets/solve_state.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_state.js"),
    },
    AssetEntry {
        path: "/assets/solve_prefill.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_prefill.js"),
    },
    AssetEntry {
        path: "/assets/solve_setup.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_setup.js"),
    },
    AssetEntry {
        path: "/assets/solve_setup_fields.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_setup_fields.js"),
    },
    AssetEntry {
        path: "/assets/solve_badges.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_badges.js"),
    },
    AssetEntry {
        path: "/assets/solve_steps.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_steps.js"),
    },
    AssetEntry {
        path: "/assets/solve_notebook.js", content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_notebook.js"),
    },
    AssetEntry {
        path: "/assets/solve_benchmarks.js", content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_benchmarks.js"),
    },
    AssetEntry {
        path: "/assets/solve_guidance.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_guidance.js"),
    },
    AssetEntry {
        path: "/assets/solve_discussion.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_discussion.js"),
    },
    AssetEntry {
        path: "/assets/solve_discussion.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/solve_discussion.css"),
    },
    AssetEntry {
        path: "/assets/solve_result_sheet.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_result_sheet.js"),
    },
    AssetEntry {
        path: "/assets/solve_why.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_why.js"),
    },
    AssetEntry {
        path: "/assets/solve_exprs.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_exprs.js"),
    },
    AssetEntry {
        path: "/assets/solve_transcribe.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_transcribe.js"),
    },
    AssetEntry {
        path: "/assets/solve_artifacts.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_artifacts.js"),
    },
    AssetEntry {
        path: "/assets/solve.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/solve.css"),
    },
    AssetEntry {
        path: "/assets/solve_why.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/solve_why.css"),
    },
    AssetEntry {
        path: "/assets/solve_handoff_seed.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_handoff_seed.js"),
    },
    AssetEntry {
        path: "/assets/solve_state_roles.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_state_roles.js"),
    },
    AssetEntry {
        path: "/assets/solve_why_helpers.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/solve_why_helpers.js"),
    },
];

impl ModeDriver for SolveModeDriver {
    fn mode(&self) -> Mode {
        Mode::Solve
    }

    fn api_name(&self) -> &'static str {
        MODE_API_SOLVE
    }

    fn label(&self) -> &'static str {
        LABEL_SOLVE
    }

    fn start_marker(&self) -> Option<&'static str> {
        Some(MARKER_SOLVE_STARTED)
    }

    fn view_field_name(&self) -> Option<&'static str> {
        Some("solve")
    }

    fn validate_create_session(
        &self,
        _state: &Arc<DesktopState>,
        val: &Value,
    ) -> Result<Option<ApiResult>, (u16, String)> {
        profile_for_mode(Mode::Solve).map_err(bad)?;
        if val
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|p| !p.trim().is_empty())
        {
            return Err(bad(
                "Create the Solve session and confirm its setup before starting a run.",
            ));
        }
        Ok(None)
    }

    fn validate_turn_preconditions(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        pre_events: &[Event],
        req_json: &Value,
        allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err(bad("Open an Investigation session before starting an Investigate task."));
        }
        if SolveState::from_events(pre_events).setup.is_none() {
            return Err(bad("Solve session requires setup before running a turn"));
        }
        if crate::solve_projection::SolveDiscussion::enabled(pre_events) && req_json.get("guided_action").and_then(Value::as_str).is_none() {
            return Err(bad("Use the Work together panel in Solve to direct the next step."));
        }
        if let Some((used, max)) = research_tools::solve_gates::exhausted_run_budget(pre_events) {
            return Err((409, research_tools::solve_gates::run_budget_exhausted_message(used, max)));
        }
        Ok(())
    }

    fn validate_cli_route(&self, allow_task_spec: bool) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err(bad(
                "Investigate v2 tasks require an API or ChatGPT provider until `cli_turn.rs` passes `CORE_TOOL_PROFILE`.",
            ));
        }
        Ok(())
    }

    fn run_desktop_turn(
        &self,
        state: &Arc<DesktopState>,
        session_id: &str,
        req: &Value,
        prompt: &str,
        cancel: &CancelToken,
    ) -> Result<String, String> {
        crate::solve_turn_routes::run_desktop_solve_turn(state, session_id, req, prompt, cancel)
    }

    fn allows_empty_cli_prompt(&self) -> bool {
        true
    }

    fn cli_check_dirs(
        &self,
        state: &DesktopState,
        session_id: &str,
    ) -> Result<Option<(PathBuf, PathBuf)>, String> {
        let check_sdir = state
            .cfg
            .data_dir
            .join("sessions")
            .join(check_sandbox_id(session_id));
        let (check_scratch, check_pycache) =
            (check_sdir.join("scratch"), check_sdir.join("pycache"));
        for d in [&check_scratch, &check_pycache] {
            std::fs::create_dir_all(d)
                .map_err(|e| format!("could not create {}: {e}", d.display()))?;
        }
        Ok(Some((check_scratch, check_pycache)))
    }

    fn cli_relay_callers(&self, vendor_caller: String) -> Vec<String> {
        vec![vendor_caller, SOLVE_CHECK_CALLER.to_string()]
    }

    fn enrich_cli_start_fields(
        &self,
        start_kind: &str,
        prompt: &str,
        start_fields: &mut Value,
    ) {
        if start_kind == "session.resume" {
            start_fields["resume_mode"] = json!("brief");
            start_fields["brief_sha256"] = json!(ledger::sha256_hex(prompt.as_bytes()));
        }
    }

    fn configure_cli_core_env(
        &self,
        cfg: &DesktopConfig,
        env: &mut BTreeMap<String, String>,
        check_dirs: Option<(&Path, &Path)>,
    ) {
        env.insert(
            CORE_CHECK_TIMEOUT_ENV.into(),
            DEFAULT_SOLVE_CHECK_TIMEOUT_S.to_string(),
        );
        if let Some((check_scratch, check_pycache)) = check_dirs {
            env.insert(CORE_CHECK_SCRATCH_ENV.into(), path_str(check_scratch));
            env.insert(CORE_CHECK_PYCACHE_ENV.into(), path_str(check_pycache));
        }
        if let (Some(py), Some(script)) = (&cfg.python, &cfg.worker_script) {
            env.insert("CORE_PYTHON".into(), path_str(py));
            env.insert("CORE_WORKER_SCRIPT".into(), path_str(script));
        }
    }

    fn build_cli_prompt(&self, ctx: &CliPromptRequest<'_>) -> CliPromptBuild {
        let mut prompt = build_solve_cli_prompt(
            ctx.existing,
            ctx.ledger,
            ctx.eff_msg,
            ctx.conventions,
            ctx.project_context,
            ctx.needs_title,
        );
        if !ctx.has_python || !crate::solve_runtime::host_sandbox_available() {
            prompt.push_str(agent::solve_prompts::SOLVE_NO_COMPUTE);
        }
        crate::solve_projection::SolveDiscussion::apply_cli_guided_prompt(&mut prompt, ctx.req);
        CliPromptBuild {
            prompt,
            replayed: false,
            history_chars: 0,
            turns_included: 0,
            turns_dropped: 0,
        }
    }

    fn after_cli_turn_success(
        &self,
        state: &Arc<DesktopState>,
        research: &Arc<ResearchEnv>,
        session_id: &str,
        _turn_start_seq: u64,
        caller: &str,
        _final_text: &str,
        stop: &StopHandle,
    ) -> Result<(), String> {
        let review = crate::cli_turn_solve::maybe_run_post_cli_solve_review(
            state, research, session_id, stop,
        );
        if review.is_ok()
            && crate::cli_turn_solve::maybe_run_cli_solve_repair_turn(
                state, research, session_id, caller, stop,
            )?
        {
            return Ok(());
        }
        crate::cli_turn_solve::emit_cli_leg_pause(state, research, session_id)?;
        review
    }

    fn view_snapshot(
        &self,
        state: &DesktopState,
        session_id: &str,
        ledger: Option<&Ledger>,
        events: &[Event],
    ) -> Result<Option<Value>, (u16, String)> {
        let running = is_turn_running(state, session_id);
        let view = if ledger.is_some() || events.is_empty() {
            crate::solve::session_solve_view_cached(state, session_id, ledger, running)
                .map_err(internal)?
        } else {
            crate::solve::session_solve_view(state, session_id, events, running)
        };
        Ok(Some(view))
    }

    fn dispatch_session_route(
        &self,
        stream: &mut TcpStream,
        state: &Arc<DesktopState>,
        method: &str,
        session_id: &str,
        rest: &[&str],
        req: &ParsedRequest,
    ) -> RouteDispatch {
        match (method, rest) {
            ("POST", ["open-in-solve"]) => {
                write_api_res(
                    stream,
                    crate::solve_migrate::handle_open_in_solve(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("GET", ["solve", "artifacts", artifact_id]) => {
                crate::solve_artifacts_route::serve_solve_artifact(
                    stream,
                    state,
                    session_id,
                    artifact_id,
                );
                RouteDispatch::Handled
            }
            ("POST", ["solve", "continue"]) => {
                write_api_res(
                    stream,
                    crate::solve_turn_routes::handle_continue(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("POST", ["solve", "reconcile"]) => {
                write_api_res(
                    stream,
                    crate::solve_turn_routes::handle_reconcile(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("POST", ["solve", "review"]) => {
                write_api_res(
                    stream,
                    crate::solve_workers::handle_solve_review(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            (method, ["solve", solve_rest @ ..]) => {
                write_api_res(
                    stream,
                    crate::solve::handle_solve(state, method, session_id, solve_rest, &req.body),
                );
                RouteDispatch::Handled
            }
            _ => RouteDispatch::NotMatched,
        }
    }

    fn assets(&self) -> &'static [AssetEntry] {
        SOLVE_ASSETS
    }
}

/// Pure deterministic Solve CLI prompt synthesized from `SolveState` (setup + active steps +
/// open items + handles + frozen `lessons.supplied` notes), never replaying Research transcripts.
pub fn build_solve_cli_prompt(
    events: &[Event],
    ledger: Option<&Ledger>,
    user_message: &str,
    conventions: Option<&str>,
    project_context: Option<&str>,
    needs_title: bool,
) -> String {
    let state = SolveState::from_events(events);
    let mut out = String::new();
    out.push_str(
        "Solve mode (`solve/1`): use `sympy_eval` (`save_expr`/`expr`), `expr_show`, `step_record`, \
         `check_run`, `solve_finish`, `ledger_note`, `ledger_query`, and `ledger_supersede`. \
         Host auto-checks run after `step_record` only on its `claims`: each claim names two saved \
         handles, e.g. {\"form\":\"equation\",\"lhs\":\"integral_lhs@1\",\"relation\":\"eq\",\"rhs\":\"closed_form@1\"}. \
         A step without `claims` stays Unchecked. Keep the side under test unevaluated \
         (`Integral(...)`, `Derivative(...)`, `Sum(...)`, `UnevaluatedExpr(...)`) and build the \
         other side independently; identical sides return `trivial` and earn no tier. \
         If a tool returns `GATE <id>: ...`, follow the gate instruction (record via `step_record` \
         or discard via `ledger_note` starting with `discard:`). \
         Tool keys: `sympy_eval` takes `{\"code\"}`; `step_record` requires `{\"entry_type\",\"summary\",\"details\"}` \
         plus optional `\"depends_on\"` and `\"claims\"`; `solve_finish` requires `{\"final_entry_id\",\"summary_markdown\"}`. \
         Call `solve_finish` when done.\n",
    );
    out.push_str(agent::solve_prompts::SOLVE_EXPLANATION);
    if needs_title {
        out.push_str("Use `set_session_title` once with a concise title in the user's language.\n");
    }
    if let Some(ctx) = project_context.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = writeln!(out, "\nProject context\n{ctx}");
    }

    if let Some(setup) = &state.setup {
        let _ = writeln!(
            out,
            "\n## Solve setup (rev {}, kind: {:?})",
            setup.revision, setup.task_kind
        );
        let _ = writeln!(out, "Statement: {}", setup.statement);
        if !setup.target.description.trim().is_empty() {
            let _ = writeln!(
                out,
                "Target ({:?}): {}",
                setup.target.form, setup.target.description
            );
        }
        if !setup.conventions.trim().is_empty() {
            let _ = writeln!(out, "Conventions: {}", setup.conventions);
        }
        if !setup.symbols.is_empty() {
            let syms: Vec<String> = setup
                .symbols
                .iter()
                .map(|s| {
                    if s.assumptions.is_empty() {
                        s.name.clone()
                    } else {
                        format!("{} ({})", s.name, s.assumptions.join(", "))
                    }
                })
                .collect();
            let _ = writeln!(out, "Symbols: {}", syms.join("; "));
        }
        if !setup.done.is_empty() {
            let ids: Vec<&str> = setup.done.iter().map(|c| c.id.as_str()).collect();
            let _ = writeln!(out, "Done criteria: {}", ids.join(", "));
        }
        let workflow = match setup.task_kind {
            TaskKind::Calculate => "Record cited computation steps first (`symbolic_computation`) with saved handles and `claims`, then a `final_answer` whose `claims` state the target before calling `solve_finish` (put derivation prose in those steps' `details` rather than claim-less intermediate `derivation` steps, which lower `effective_tier` below Verified).",
            TaskKind::Prove => "Decompose the proof into steps, attach saved-handle `claims` wherever symbolic sub-identities occur, and conclude with a `final_answer` step before calling `solve_finish`.",
            TaskKind::CheckDerivation => "Record one `verification` step per derivation step with `claims` (lhs = the step's left side kept unevaluated, rhs = its stated right side; for a wrong step use the corrected rhs and give the stated value in `details`), then a `final_answer` whose own `claims` restate the decisive (corrected) identity before calling `solve_finish`; a `final_answer` without `claims` stays Unchecked even when its dependencies are Verified (use a `result` step for a prose verdict).",
        };
        let _ = writeln!(out, "Workflow: {workflow}");
    } else if let Some(conv) = conventions.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = writeln!(out, "\nPinned conventions\n{conv}");
    }

    let active = state.active_entries();
    if !active.is_empty() {
        out.push_str("\n## Active steps\n");
        for e in &active {
            let tier = state.tier(&e.entry_id);
            let own = tier.map_or("Unchecked", |t| t.own.label());
            let eff = tier.map_or("Unchecked", |t| t.effective.label());
            let deps = if e.depends_on.is_empty() {
                "-".to_string()
            } else {
                e.depends_on.join(",")
            };
            let _ = writeln!(
                out,
                "- {} [{}] own={own} eff={eff} deps=[{deps}]: {}",
                e.entry_id,
                e.entry_type.as_str(),
                e.summary
            );
        }
    }

    let mut open_items: Vec<String> = Vec::new();
    for chk in &state.checks {
        if chk.outcome == CheckOutcome::Fail {
            let eid = chk.entry_id.as_deref().unwrap_or("unknown");
            open_items.push(format!(
                "failed check `{}` on `{eid}`: {}",
                chk.name, chk.evidence
            ));
        }
    }
    for rev in &state.reviews {
        if rev.verdict == ReviewVerdict::Rejected {
            let detail = serde_json::to_string(&rev.issues).unwrap_or_default();
            open_items.push(format!(
                "rejected review on `{}`: {detail}",
                rev.target_entry_id
            ));
        }
    }
    for e in &active {
        if state
            .tier(&e.entry_id)
            .is_some_and(|t| t.stale || t.effective == Tier::Stale)
        {
            open_items.push(format!("stale step `{}` needs re-check", e.entry_id));
        }
        if e.origin == Some(StepOrigin::Solver)
            && state
                .tier(&e.entry_id)
                .is_some_and(|t| t.own == Tier::AssumedByModel)
        {
            open_items.push(format!("unacknowledged model assumption `{}`", e.entry_id));
        }
    }
    if !state.pending_runs.is_empty() {
        open_items.push(format!(
            "uninterpreted sympy_eval runs: {}",
            state.pending_runs.join(", ")
        ));
    }
    if !open_items.is_empty() {
        out.push_str("\n## Open items\n");
        for item in &open_items {
            let _ = writeln!(out, "- {item}");
        }
    }

    if !state.handles.is_empty() {
        out.push_str("\n## Handles\n");
        for (h, expr) in &state.handles {
            if expr.portable {
                let _ = writeln!(out, "- {h}: {}", expr.str_preview);
            } else {
                let _ = writeln!(out, "- {h} (non-portable)");
            }
        }
    }

    // Rule R24: read frozen `lessons.supplied` events from the ledger only (never live lessons.db).
    if let Some(l) = ledger {
        let mut supplied_blocks = Vec::new();
        for ev in events.iter().filter(|e| e.kind == "lessons.supplied") {
            if let Some(blob_hash) = ev.payload.get("blob").and_then(Value::as_str) {
                if let Ok(bytes) = l.get_blob(blob_hash) {
                    if let Ok(text) = String::from_utf8(bytes) {
                        if !text.trim().is_empty() {
                            supplied_blocks.push(text);
                        }
                    }
                }
            }
        }
        if !supplied_blocks.is_empty() {
            out.push_str("\n## Notes from the user's earlier corrections\n");
            for block in supplied_blocks {
                let _ = writeln!(out, "> {}", block.replace('\n', "\n> "));
            }
        }
    }

    let _ = writeln!(out, "\n{SOLVE_HANDLE_SURVIVAL_LINE}");
    if !user_message.trim().is_empty() {
        let _ = write!(out, "\n## Current request\n{user_message}");
    }
    out
}

#[cfg(test)]
#[path = "mode_driver_solve_prompt_tests.rs"]
mod prompt_tests;
