//! [`ModeDriver`] implementation and static assets for `Mode::Research` (`H1`).

use crate::cli_turn_setup::{path_str, CliPromptBuild};
use crate::investigation::PaperRoute;
use crate::mode_driver::{AssetEntry, CliPromptRequest, ModeDriver};
use crate::routes_session::{internal, ApiResult};
use crate::session_lifecycle::is_turn_running;
use crate::session_mode::{profile_for_mode, LABEL_RESEARCH, MODE_API_RESEARCH};
use crate::state::DesktopState;
use crate::turn_runner::{run_autonomous_desktop_turn, AutonomousTurnPolicy};
use crate::DesktopConfig;
use agent::CancelToken;
use cli_route::history::{build_session_prompt, DEFAULT_HISTORY_BUDGET};
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

pub struct ResearchModeDriver;

pub static RESEARCH_DRIVER: ResearchModeDriver = ResearchModeDriver;

const RESEARCH_ASSETS: &[AssetEntry] = &[
    AssetEntry {
        path: "/assets/claim_trace.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/claim_trace.js"),
    },
    AssetEntry {
        path: "/assets/formal_library.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/formal_library.js"),
    },
];

impl ModeDriver for ResearchModeDriver {
    fn mode(&self) -> Mode {
        Mode::Research
    }

    fn api_name(&self) -> &'static str {
        MODE_API_RESEARCH
    }

    fn label(&self) -> &'static str {
        LABEL_RESEARCH
    }

    fn start_marker(&self) -> Option<&'static str> {
        None
    }

    fn validate_create_session(
        &self,
        _state: &Arc<DesktopState>,
        _val: &Value,
    ) -> Result<Option<ApiResult>, (u16, String)> {
        profile_for_mode(Mode::Research).map_err(|e| (400, e))?;
        Ok(None)
    }

    fn validate_turn_preconditions(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        _pre_events: &[Event],
        _req_json: &Value,
        allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err((
                400,
                "Open an Investigation session before starting an Investigate task.".to_string(),
            ));
        }
        Ok(())
    }

    fn validate_cli_route(&self, allow_task_spec: bool) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err((
                400,
                "Investigate v2 tasks require an API or ChatGPT provider until `cli_turn.rs` passes `CORE_TOOL_PROFILE`.".to_string(),
            ));
        }
        Ok(())
    }

    fn prepare_turn(
        &self,
        state: &DesktopState,
        session_id: &str,
        req_json: &mut Value,
        prompt: &str,
        on_cli_route: bool,
        _allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        // Preserves `investigation.handoff` context injection on Research child sessions.
        let paper_route = if on_cli_route {
            PaperRoute::Cli
        } else {
            PaperRoute::InCore
        };
        crate::investigation::prepare(state, session_id, req_json, prompt, paper_route)
    }

    fn run_desktop_turn(
        &self,
        state: &Arc<DesktopState>,
        session_id: &str,
        req: &Value,
        prompt: &str,
        cancel: &CancelToken,
    ) -> Result<String, String> {
        run_autonomous_desktop_turn(
            state,
            session_id,
            req,
            prompt,
            cancel,
            AutonomousTurnPolicy {
                base_system_prompt: agent::RESEARCH_SYSTEM_PROMPT,
                is_investigation: false,
                paper_reading_turn: false,
                final_turn_tools: Vec::new(),
                check_pinned_paper_for_title: false,
                record_supplied_context: false,
            },
        )
    }

    fn configure_cli_core_env(
        &self,
        cfg: &DesktopConfig,
        env: &mut BTreeMap<String, String>,
        _check_dirs: Option<(&Path, &Path)>,
    ) {
        env.insert("CORE_ENABLE_RESEARCH_TOOLS".into(), "1".into());
        if let (Some(py), Some(script)) = (&cfg.python, &cfg.worker_script) {
            env.insert("CORE_PYTHON".into(), path_str(py));
            env.insert("CORE_WORKER_SCRIPT".into(), path_str(script));
        }
    }

    fn build_cli_prompt(&self, ctx: &CliPromptRequest<'_>) -> CliPromptBuild {
        let mut msg = ctx.eff_msg.to_string();
        if ctx.needs_title {
            msg = format!(
                "Once you can state the main research question, use set_session_title once with a concise title in the user's language.\n\n{msg}"
            );
        }
        if let Some(text) = ctx.conventions.map(str::trim).filter(|t| !t.is_empty()) {
            msg = format!("Pinned research conventions\n{text}\n\n{msg}");
        }
        msg = format!(
            "Use `search_paper_passages` to locate exact passages in ingested papers and \
             `search_formal_library` to discover Lean declarations in the attached workspace. \
             Cite recorded source locations, and type-check any intended formal application.\n\n{msg}"
        );
        if ctx.has_python {
            msg = format!(
                "The re:Search compute worker exposes `check_symbolic_identity(lhs, rhs, variable=x, domain=...)` \
                 and `check_convergence(run, levels, axis=..., atol=..., rtol=..., reference=...)` in `sympy_eval`. \
                 Return the report as the final Python expression and record its `tool_call_ref` with the proof entry. \
                 Report excluded points, counterexamples, and the scope of numerical evidence. \n\n{msg}"
            );
        }
        if let Some(context) = ctx.project_context {
            msg = format!("{context}\n\nCurrent user request\n{msg}");
        }
        let replay = build_session_prompt(ctx.existing, &msg, DEFAULT_HISTORY_BUDGET);
        CliPromptBuild {
            prompt: replay.prompt,
            replayed: replay.replayed,
            history_chars: replay.history_chars,
            turns_included: replay.turns_included,
            turns_dropped: replay.turns_dropped,
        }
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
            crate::investigation::view_cached(state, ledger, session_id, running).map_err(internal)?
        } else {
            crate::investigation_view::view(events, running)
        };
        Ok((!view.is_null()).then_some(view))
    }

    fn assets(&self) -> &'static [AssetEntry] {
        RESEARCH_ASSETS
    }
}
