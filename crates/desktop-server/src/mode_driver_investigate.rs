//! [`ModeDriver`] implementation, sub-routes, and static assets for `Mode::Investigate` (`H1`).

use crate::cli_turn_setup::{path_str, CliPromptBuild};
use crate::http_srv::{write_api_res, write_bytes, write_json, ParsedRequest};
use crate::investigation::PaperRoute;
use crate::investigation_system_prompt::INVESTIGATION_SYSTEM_PROMPT;
use crate::mode_driver::{AssetEntry, CliPromptRequest, ModeDriver, RouteDispatch};
use crate::routes_session::{internal, ApiResult};
use crate::session_lifecycle::is_turn_running;
use crate::session_mode::{profile_for_mode, LABEL_INVESTIGATE, MODE_API_INVESTIGATE};
use crate::state::DesktopState;
use crate::turn_runner::{run_autonomous_desktop_turn, AutonomousTurnPolicy};
use crate::DesktopConfig;
use agent::CancelToken;
use cli_route::history::{build_session_prompt, DEFAULT_HISTORY_BUDGET};
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::tool_profile::MARKER_INVESTIGATION_STARTED;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

pub struct InvestigateModeDriver;

pub static INVESTIGATE_DRIVER: InvestigateModeDriver = InvestigateModeDriver;

const TASK_CLI_UNSUPPORTED_MSG: &str =
    "Investigate v2 tasks require an API or ChatGPT provider until `cli_turn.rs` passes `CORE_TOOL_PROFILE`.";

const INVESTIGATE_ASSETS: &[AssetEntry] = &[
    AssetEntry {
        path: "/assets/investigation.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/investigation.css"),
    },
    AssetEntry {
        path: "/assets/investigation.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation.js"),
    },
    AssetEntry {
        path: "/assets/investigation_map.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_map.js"),
    },
    AssetEntry {
        path: "/assets/investigation_graph.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_graph.js"),
    },
    AssetEntry {
        path: "/assets/investigation_conventions.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_conventions.js"),
    },
    AssetEntry {
        path: "/assets/investigation_state.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_state.js"),
    },
    AssetEntry {
        path: "/assets/investigation_answer.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_answer.js"),
    },
    AssetEntry {
        path: "/assets/investigation_scope.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_scope.js"),
    },
    AssetEntry {
        path: "/assets/investigation_outline.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_outline.js"),
    },
    AssetEntry {
        path: "/assets/investigation_results.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_results.js"),
    },
    AssetEntry {
        path: "/assets/investigation_node.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_node.js"),
    },
    AssetEntry {
        path: "/assets/investigation_v3_shell.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_v3_shell.js"),
    },
    AssetEntry {
        path: "/assets/investigation_shell.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_shell.css"),
    },
    AssetEntry {
        path: "/assets/investigation_entry.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_entry.js"),
    },
    AssetEntry {
        path: "/assets/investigation_skip.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_skip.js"),
    },
    AssetEntry {
        path: "/assets/investigation_wholemap_model.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_wholemap_model.js"),
    },
    AssetEntry {
        path: "/assets/investigation_wholemap.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_wholemap.js"),
    },
    AssetEntry {
        path: "/assets/investigation_wholemap.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_wholemap.css"),
    },
    AssetEntry {
        path: "/assets/investigation_badges.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_badges.js"),
    },
    AssetEntry {
        path: "/assets/investigation_node_model.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_node_model.js"),
    },
    AssetEntry {
        path: "/assets/investigation_notes_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_notes_ui.js"),
    },
    AssetEntry {
        path: "/assets/investigation_context.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_context.js"),
    },
    AssetEntry {
        path: "/assets/investigation_context_cards.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_context_cards.js"),
    },
    AssetEntry {
        path: "/assets/investigation_orient_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_orient_ui.js"),
    },
    AssetEntry {
        path: "/assets/investigation_share_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_share_ui.js"),
    },
    AssetEntry {
        path: "/assets/investigation_handoff_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_handoff_ui.js"),
    },
    AssetEntry {
        path: "/assets/investigation_legacy.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_legacy.js"),
    },
    AssetEntry {
        path: "/assets/investigation_origin_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_origin_ui.js"),
    },
    AssetEntry {
        path: "/assets/investigation_v3_entry.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_v3_entry.js"),
    },
    AssetEntry {
        path: "/assets/investigation_context_helpers.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_context_helpers.js"),
    },
    AssetEntry {
        path: "/assets/investigation_labels.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/investigation_labels.js"),
    },
];

impl ModeDriver for InvestigateModeDriver {
    fn mode(&self) -> Mode {
        Mode::Investigate
    }

    fn api_name(&self) -> &'static str {
        MODE_API_INVESTIGATE
    }

    fn label(&self) -> &'static str {
        LABEL_INVESTIGATE
    }

    fn start_marker(&self) -> Option<&'static str> {
        Some(MARKER_INVESTIGATION_STARTED)
    }

    fn view_field_name(&self) -> Option<&'static str> {
        Some("investigation")
    }

    fn validate_create_session(
        &self,
        _state: &Arc<DesktopState>,
        val: &Value,
    ) -> Result<Option<ApiResult>, (u16, String)> {
        profile_for_mode(Mode::Investigate).map_err(|e| (400, e))?;
        if val
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|p| !p.trim().is_empty())
        {
            return Err((
                400,
                "Create the Investigation and upload its primary paper before starting a turn."
                    .to_string(),
            ));
        }
        Ok(None)
    }

    fn validate_turn_preconditions(
        &self,
        state: &DesktopState,
        session_id: &str,
        _pre_events: &[Event],
        req_json: &Value,
        allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        if allow_task_spec {
            let req_prov = req_json.get("provider").and_then(Value::as_str).map(str::trim);
            let bound_route = state.load_meta(session_id).and_then(|m| m.route);
            if matches!(req_prov, Some("claude-cli" | "antigravity"))
                || matches!(bound_route.as_deref(), Some("claude-cli" | "antigravity"))
            {
                return Err((400, TASK_CLI_UNSUPPORTED_MSG.to_string()));
            }
        }
        Ok(())
    }

    fn validate_cli_route(&self, allow_task_spec: bool) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err((400, TASK_CLI_UNSUPPORTED_MSG.to_string()));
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
        allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        let is_v6_task = if allow_task_spec {
            crate::investigation_tasks::prepare_task(state, session_id, req_json)?
        } else {
            false
        };
        if !is_v6_task {
            let paper_route = if on_cli_route {
                PaperRoute::Cli
            } else {
                PaperRoute::InCore
            };
            crate::investigation::prepare(state, session_id, req_json, prompt, paper_route)?;
        }
        Ok(())
    }

    fn on_spawn_error(
        &self,
        state: &DesktopState,
        session_id: &str,
        req_json: &Value,
        err: &str,
    ) {
        if crate::investigation_tasks::is_task_turn(req_json) {
            crate::investigation_tasks::fail_task_on_spawn_error(state, session_id, req_json, err);
        }
    }

    fn before_cli_turn(
        &self,
        state: &DesktopState,
        session_id: &str,
        req_json: &Value,
        caller: &str,
    ) -> Result<(), String> {
        crate::investigation_tasks::record_supplied_for_caller(state, session_id, req_json, caller)
    }

    fn run_desktop_turn(
        &self,
        state: &Arc<DesktopState>,
        session_id: &str,
        req: &Value,
        prompt: &str,
        cancel: &CancelToken,
    ) -> Result<String, String> {
        let paper_reading_turn = req.get("_paper_map_request").is_some()
            || req.get("_paper_branch_request").is_some()
            || req.get("_paper_conventions_request").is_some()
            || crate::investigation_tasks::is_task_turn(req);
        let final_turn_tools = if crate::investigation_tasks::is_task_turn(req) {
            vec![
                research_tools::map_defs::RECORD_MAP_READING.to_string(),
                research_tools::map_defs::RECORD_CONTEXT_CARDS.to_string(),
            ]
        } else {
            Vec::new()
        };
        run_autonomous_desktop_turn(
            state,
            session_id,
            req,
            prompt,
            cancel,
            AutonomousTurnPolicy {
                base_system_prompt: INVESTIGATION_SYSTEM_PROMPT,
                is_investigation: true,
                paper_reading_turn,
                final_turn_tools,
                check_pinned_paper_for_title: true,
                record_supplied_context: true,
            },
        )
    }

    fn finish_turn(
        &self,
        state: &DesktopState,
        session_id: &str,
        req: &Value,
        outcome: Result<String, String>,
        cancelled: bool,
    ) -> Result<String, String> {
        crate::investigation_finish::finish_with_cancel(state, session_id, req, outcome, cancelled)
    }

    fn allow_cli_model_title(&self) -> bool {
        false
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
            (method, ["investigation", op @ ("skeleton" | "mapview" | "node-text")]) => {
                let inm = req.header("if-none-match");
                match crate::investigation_skeleton::handle_with_etag(
                    state, method, session_id, op, &req.query, &req.body, inm,
                ) {
                    Ok((304, Some(etag), _)) => {
                        let quoted = format!("\"{etag}\"");
                        write_bytes(
                            stream,
                            304,
                            "application/json; charset=utf-8",
                            b"",
                            &[("ETag", quoted.as_str())],
                        );
                    }
                    Ok((st, Some(etag), val)) => {
                        let quoted = format!("\"{etag}\"");
                        write_json(stream, st, val, &[("ETag", quoted.as_str())]);
                    }
                    Ok((st, None, val)) => write_json(stream, st, val, &[]),
                    Err((st, msg)) => write_json(stream, st, json!({ "error": msg }), &[]),
                }
                RouteDispatch::Handled
            }
            (method, ["investigation", op @ ("open" | "open-status")]) => {
                write_api_res(
                    stream,
                    crate::investigation_open::handle(
                        state, method, session_id, op, &req.query, &req.body,
                    ),
                );
                RouteDispatch::Handled
            }
            ("GET", ["investigation", "legacy"]) => {
                write_api_res(
                    stream,
                    crate::investigation_legacy_view::handle_get_legacy(state, session_id),
                );
                RouteDispatch::Handled
            }
            ("POST", ["investigation", "tasks"]) => {
                write_api_res(
                    stream,
                    crate::investigation_tasks::handle(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("POST", ["investigation", "notes"]) => {
                write_api_res(
                    stream,
                    crate::investigation_notes::handle(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("POST", ["investigation", "cited"]) => {
                write_api_res(
                    stream,
                    crate::investigation_cited::handle(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("GET", ["investigation", "export"]) => {
                match crate::investigation_share::handle_export(state, session_id, &req.query) {
                    Ok((filename, ct, bytes)) => {
                        let disp = format!("attachment; filename=\"{filename}\"");
                        let csp = if ct.starts_with("text/html") {
                            "default-src 'none'; style-src 'unsafe-inline'"
                        } else {
                            "sandbox"
                        };
                        write_bytes(
                            stream,
                            200,
                            ct,
                            &bytes,
                            &[
                                ("Content-Disposition", disp.as_str()),
                                ("Cache-Control", "no-store"),
                                ("Content-Security-Policy", csp),
                            ],
                        );
                    }
                    Err((st, msg)) => write_json(stream, st, json!({ "error": msg }), &[]),
                }
                RouteDispatch::Handled
            }
            ("POST", ["investigation", "import"]) => {
                write_api_res(
                    stream,
                    crate::investigation_share::handle_import(state, session_id, &req.body),
                );
                RouteDispatch::Handled
            }
            ("POST", ["investigation", "handoff-packet"]) => {
                write_api_res(
                    stream,
                    crate::investigation_handoff::handle_build_handoff_packet(
                        state, session_id, &req.body,
                    ),
                );
                RouteDispatch::Handled
            }
            ("POST", ["investigation", operation]) => {
                write_api_res(
                    stream,
                    crate::investigation::handle(state, session_id, operation, &req.body),
                );
                RouteDispatch::Handled
            }
            _ => RouteDispatch::NotMatched,
        }
    }

    fn assets(&self) -> &'static [AssetEntry] {
        INVESTIGATE_ASSETS
    }
}
