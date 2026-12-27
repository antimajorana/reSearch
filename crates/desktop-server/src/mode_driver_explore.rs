//! [`ModeDriver`] implementation, sub-routes, and static assets for `Mode::Explore` (`H1`).

use crate::cli_turn_setup::CliPromptBuild;
use crate::http_srv::{write_api_res, ParsedRequest};
use crate::mode_driver::{AssetEntry, CliPromptRequest, ModeDriver, RouteDispatch};
use crate::routes_session::{bad, internal, ApiResult};
use crate::session_lifecycle::is_turn_running;
use crate::session_mode::{DESKTOP_MODE_EXPLORE_CLI_ENABLED, LABEL_EXPLORE, MODE_API_EXPLORE};
use crate::state::DesktopState;
use crate::DesktopConfig;
use agent::CancelToken;
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::tool_profile::MARKER_IDEA_STARTED;
use research_tools::ResearchEnv;
use serde_json::Value;
use std::collections::BTreeMap;
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

pub struct ExploreModeDriver;

pub static EXPLORE_DRIVER: ExploreModeDriver = ExploreModeDriver;

const EXPLORE_ASSETS: &[AssetEntry] = &[
    AssetEntry {
        path: "/assets/idea_conversation.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_conversation.js"),
    },
    AssetEntry {
        path: "/assets/api_idea.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/api_idea.js"),
    },
    AssetEntry {
        path: "/assets/idea_state.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_state.js"),
    },
    AssetEntry {
        path: "/assets/idea_setup.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_setup.js"),
    },
    AssetEntry {
        path: "/assets/idea_search.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_search.js"),
    },
    AssetEntry {
        path: "/assets/idea_net_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_net_ui.js"),
    },
    AssetEntry {
        path: "/assets/idea.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea.js"),
    },
    AssetEntry {
        path: "/assets/idea.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/idea.css"),
    },
    AssetEntry {
        path: "/assets/idea_read_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_read_ui.js"),
    },
    AssetEntry {
        path: "/assets/idea_map.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_map.js"),
    },
    AssetEntry {
        path: "/assets/idea_verdict_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_verdict_ui.js"),
    },
    AssetEntry {
        path: "/assets/idea_directions.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_directions.js"),
    },
    AssetEntry {
        path: "/assets/idea_chat_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_chat_ui.js"),
    },
    AssetEntry {
        path: "/assets/idea_sharpen_ui.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_sharpen_ui.js"),
    },
    AssetEntry {
        path: "/assets/idea_actions.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/idea_actions.js"),
    },
];

impl ModeDriver for ExploreModeDriver {
    fn mode(&self) -> Mode {
        Mode::Explore
    }

    fn api_name(&self) -> &'static str {
        MODE_API_EXPLORE
    }

    fn label(&self) -> &'static str {
        LABEL_EXPLORE
    }

    fn start_marker(&self) -> Option<&'static str> {
        Some(MARKER_IDEA_STARTED)
    }

    fn view_field_name(&self) -> Option<&'static str> {
        Some("idea")
    }

    fn validate_create_session(
        &self,
        state: &Arc<DesktopState>,
        val: &Value,
    ) -> Result<Option<ApiResult>, (u16, String)> {
        if val.get("text").is_some() {
            return Ok(Some(crate::routes_idea::create_explore_session(state, val)));
        }
        Err(bad(
            "Explore sessions require an idea `text` at creation; bare Explore sessions (tool profile `explore/1`) are not built yet.",
        ))
    }

    fn validate_turn_preconditions(
        &self,
        state: &DesktopState,
        session_id: &str,
        pre_events: &[Event],
        req_json: &Value,
        allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err(bad("Open an Investigation session before starting an Investigate task."));
        }
        crate::idea_chat::validate_explore_turn_preconditions(state, session_id, pre_events, req_json)
    }

    fn validate_cli_route(&self, allow_task_spec: bool) -> Result<(), (u16, String)> {
        if allow_task_spec {
            return Err(bad(
                "Investigate v2 tasks require an API or ChatGPT provider until `cli_turn.rs` passes `CORE_TOOL_PROFILE`.",
            ));
        }
        if !DESKTOP_MODE_EXPLORE_CLI_ENABLED {
            return Err(bad(crate::idea_chat::EXPLORE_CHAT_CLI_UNSUPPORTED_MSG));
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
        crate::idea_chat::run_desktop_explore_turn(state, session_id, req, prompt, cancel)
    }

    fn apply_subagent_to_cli_message(&self) -> bool {
        false
    }

    fn allow_cli_model_title(&self) -> bool {
        false
    }

    fn configure_cli_core_env(
        &self,
        _cfg: &DesktopConfig,
        _env: &mut BTreeMap<String, String>,
        _check_dirs: Option<(&Path, &Path)>,
    ) {
        // Explore CLI turns use `explore/1` read-only tools and never set Python/Research env vars.
    }

    fn build_cli_prompt(&self, ctx: &CliPromptRequest<'_>) -> CliPromptBuild {
        let focus_node = ctx
            .req
            .and_then(|r| r["focus_node_id"].as_str().or_else(|| r["node_id"].as_str()));
        crate::cli_turn_explore::build_explore_cli_prompt(
            ctx.existing,
            ctx.ledger,
            ctx.eff_msg,
            ctx.conventions,
            None,
            focus_node,
        )
    }

    fn after_cli_turn_success(
        &self,
        state: &Arc<DesktopState>,
        _research: &Arc<ResearchEnv>,
        session_id: &str,
        turn_start_seq: u64,
        caller: &str,
        final_text: &str,
        _stop: &cli_route::StopHandle,
    ) -> Result<(), String> {
        crate::cli_turn_explore::record_explore_cli_citations(
            state,
            session_id,
            turn_start_seq,
            caller,
            final_text,
        )
        .map(|_| ())
    }

    fn view_snapshot(
        &self,
        state: &DesktopState,
        session_id: &str,
        ledger: Option<&Ledger>,
        events: &[Event],
    ) -> Result<Option<Value>, (u16, String)> {
        let running = is_turn_running(state, session_id);
        let mut view = if ledger.is_some() || events.is_empty() {
            crate::idea_view::view_cached(state, ledger, session_id, running).map_err(internal)?
        } else {
            crate::idea_view::view(events, running)
        };
        if !events.is_empty() {
            crate::idea_view::attach_conversation(&mut view, events);
        }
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
            ("GET", ["idea", "export"]) => {
                crate::routes_idea_export::serve_idea_export(stream, state, session_id, &req.query);
                RouteDispatch::Handled
            }
            ("POST", ["idea", op @ ("cited-since" | "more" | "round2")]) => {
                write_api_res(
                    stream,
                    crate::routes_idea_net::handle_idea_net_op(state, session_id, op, &req.body),
                );
                RouteDispatch::Handled
            }
            ("POST", ["idea", op]) => {
                write_api_res(
                    stream,
                    crate::routes_idea::handle_idea_op(state, session_id, op, &req.body),
                );
                RouteDispatch::Handled
            }
            _ => RouteDispatch::NotMatched,
        }
    }

    fn dispatch_top_route(
        &self,
        stream: &mut TcpStream,
        state: &Arc<DesktopState>,
        method: &str,
        segs: &[&str],
        req: &ParsedRequest,
    ) -> RouteDispatch {
        match (method, segs) {
            ("POST", ["api", "idea", "preview"]) => {
                write_api_res(stream, crate::routes_idea::handle_idea_preview(state, &req.body));
                RouteDispatch::Handled
            }
            _ => RouteDispatch::NotMatched,
        }
    }

    fn assets(&self) -> &'static [AssetEntry] {
        EXPLORE_ASSETS
    }
}
