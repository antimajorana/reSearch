//! Compile-time [`ModeDriver`] trait and exhaustive static dispatch table (`H1`).
//!
//! Every session mode (`Research`, `Investigate`, `Explore`, `Solve`) implements
//! [`ModeDriver`] in its own module and is registered in [`MODE_DRIVERS`] and
//! [`driver_for`] with an exhaustive `match` so adding a new `Mode` variant fails
//! to compile until a driver is wired. Zero dynamic runtime plugin loading.

use crate::assets::StaticAsset;
use crate::cli_turn_setup::CliPromptBuild;
use crate::http_srv::ParsedRequest;
use crate::routes_session::ApiResult;
use crate::state::DesktopState;
use crate::DesktopConfig;
use agent::CancelToken;
use cli_route::StopHandle;
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::ResearchEnv;
use serde_json::Value;
use std::collections::BTreeMap;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Static asset entry declared either by the shared core shell or by a [`ModeDriver`].
#[derive(Clone, Copy)]
pub struct AssetEntry {
    pub path: &'static str,
    pub content_type: &'static str,
    pub bytes: &'static [u8],
}

impl AssetEntry {
    pub const fn into_static_asset(self) -> StaticAsset {
        StaticAsset {
            content_type: self.content_type,
            bytes: self.bytes,
        }
    }
}

/// Outcome returned by [`ModeDriver::dispatch_session_route`] and [`ModeDriver::dispatch_top_route`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteDispatch {
    Handled,
    NotMatched,
}

/// Inputs passed to [`ModeDriver::build_cli_prompt`].
pub struct CliPromptRequest<'a> {
    pub existing: &'a [Event],
    pub ledger: Option<&'a Ledger>,
    pub eff_msg: &'a str,
    pub conventions: Option<&'a str>,
    pub project_context: Option<&'a str>,
    pub needs_title: bool,
    pub has_python: bool,
    pub req: Option<&'a Value>,
}

/// Compile-time capability & dispatch contract for a re:Search session mode.
pub trait ModeDriver: Sync {
    /// Canonical `research_tools::paper_key::Mode` handled by this driver.
    fn mode(&self) -> Mode;

    /// Wire mode name emitted on `/api/sessions` and `/api/sessions/{id}`.
    fn api_name(&self) -> &'static str;

    /// Human-readable on-screen mode label (`session_mode::mode_label`).
    fn label(&self) -> &'static str;

    /// Host-written starting ledger event kind for a newly created session of this mode, if any.
    fn start_marker(&self) -> Option<&'static str>;

    /// Optional top-level field name on `GET /api/sessions/{id}` (`investigation`, `solve`, `idea`).
    fn view_field_name(&self) -> Option<&'static str> {
        None
    }

    /// Mode-specific validation or full takeover for `POST /api/sessions`.
    /// Returning `Ok(Some(res))` returns `res` directly; `Ok(None)` continues standard session creation.
    fn validate_create_session(
        &self,
        _state: &Arc<DesktopState>,
        _val: &Value,
    ) -> Result<Option<ApiResult>, (u16, String)> {
        Ok(None)
    }

    /// Synchronous pre-turn precondition check before reserving a turn slot.
    fn validate_turn_preconditions(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        _pre_events: &[Event],
        _req_json: &Value,
        _allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        Ok(())
    }

    /// Mode validation once a turn has resolved onto a subscription-CLI route.
    fn validate_cli_route(&self, allow_task_spec: bool) -> Result<(), (u16, String)>;

    /// Pre-spawn turn preparation hook run on the HTTP request thread before worker thread spawn.
    fn prepare_turn(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        _req_json: &mut Value,
        _prompt: &str,
        _on_cli_route: bool,
        _allow_task_spec: bool,
    ) -> Result<(), (u16, String)> {
        Ok(())
    }

    /// Cleanup hook invoked if spawning the turn thread fails after `prepare_turn`.
    fn on_spawn_error(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        _req_json: &Value,
        _err: &str,
    ) {
    }

    /// Hook invoked on the worker thread right before launching a subscription-CLI turn.
    fn before_cli_turn(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        _req_json: &Value,
        _caller: &str,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Execute an in-core API/ChatGPT desktop turn for this mode.
    fn run_desktop_turn(
        &self,
        state: &Arc<DesktopState>,
        session_id: &str,
        req: &Value,
        prompt: &str,
        cancel: &CancelToken,
    ) -> Result<String, String>;

    /// Post-turn finalization hook run after either an in-core or CLI turn completes/cancels.
    fn finish_turn(
        &self,
        _state: &DesktopState,
        _session_id: &str,
        _req: &Value,
        outcome: Result<String, String>,
        _cancelled: bool,
    ) -> Result<String, String> {
        outcome
    }

    /// Whether subscription-CLI turns in this mode allow an empty user prompt.
    fn allows_empty_cli_prompt(&self) -> bool {
        false
    }

    /// Whether active subagent prompt wrappers apply to CLI user messages in this mode.
    fn apply_subagent_to_cli_message(&self) -> bool {
        true
    }

    /// Whether subscription-CLI turns in this mode may request model auto-titling.
    fn allow_cli_model_title(&self) -> bool {
        true
    }

    /// Optional extra scratch/pycache directories provisioned for `core.exe` on CLI turns.
    fn cli_check_dirs(
        &self,
        _state: &DesktopState,
        _session_id: &str,
    ) -> Result<Option<(PathBuf, PathBuf)>, String> {
        Ok(None)
    }

    /// Caller IDs permitted on the CLI approval relay during a turn in this mode.
    fn cli_relay_callers(&self, vendor_caller: String) -> Vec<String> {
        vec![vendor_caller]
    }

    /// Optional mode-specific metadata fields merged into `session.start` / `session.resume` on CLI turns.
    fn enrich_cli_start_fields(
        &self,
        _start_kind: &str,
        _prompt: &str,
        _start_fields: &mut Value,
    ) {
    }

    /// Populate mode-specific environment variables passed to `core.exe`.
    fn configure_cli_core_env(
        &self,
        cfg: &DesktopConfig,
        env: &mut BTreeMap<String, String>,
        check_dirs: Option<(&Path, &Path)>,
    );

    /// Synthesize the mode-specific stdin prompt sent to a subscription CLI.
    fn build_cli_prompt(&self, ctx: &CliPromptRequest<'_>) -> CliPromptBuild;

    /// Post-CLI-turn completion hook invoked only after a zero-exit verified CLI turn.
    #[allow(clippy::too_many_arguments)]
    fn after_cli_turn_success(
        &self,
        _state: &Arc<DesktopState>,
        _research: &Arc<ResearchEnv>,
        _session_id: &str,
        _turn_start_seq: u64,
        _caller: &str,
        _final_text: &str,
        _stop: &StopHandle,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Read-only cached mode view snapshot for `GET /api/sessions/{id}` and callers (`H3`/`H4`).
    fn view_snapshot(
        &self,
        state: &DesktopState,
        session_id: &str,
        ledger: Option<&Ledger>,
        events: &[Event],
    ) -> Result<Option<Value>, (u16, String)>;

    /// Populate mode-owned view fields on `GET /api/sessions/{id}` (`H1`/`H3`/`H4`).
    fn apply_session_view(
        &self,
        state: &DesktopState,
        session_id: &str,
        ledger: Option<&Ledger>,
        events: &[Event],
        body: &mut Value,
    ) -> Result<(), (u16, String)> {
        let mode_view = self.view_snapshot(state, session_id, ledger, events)?;
        match self.view_field_name() {
            Some(field) => {
                if let Some(val) = mode_view {
                    body[field] = val;
                }
                if field != "investigation" {
                    let running = crate::session_lifecycle::is_turn_running(state, session_id);
                    body["investigation"] =
                        crate::investigation::view_cached(state, ledger, session_id, running)
                            .map_err(crate::routes_session::internal)?;
                }
            }
            None => {
                if let Some(val) = mode_view {
                    body["investigation"] = val;
                }
            }
        }
        Ok(())
    }

    /// Handle mode-owned sub-routes under `/api/sessions/{id}/...`.
    fn dispatch_session_route(
        &self,
        _stream: &mut TcpStream,
        _state: &Arc<DesktopState>,
        _method: &str,
        _session_id: &str,
        _rest: &[&str],
        _req: &ParsedRequest,
    ) -> RouteDispatch {
        RouteDispatch::NotMatched
    }

    /// Handle mode-owned top-level API routes (outside `/api/sessions/{id}`).
    fn dispatch_top_route(
        &self,
        _stream: &mut TcpStream,
        _state: &Arc<DesktopState>,
        _method: &str,
        _segs: &[&str],
        _req: &ParsedRequest,
    ) -> RouteDispatch {
        RouteDispatch::NotMatched
    }

    /// Static JS/CSS asset entries owned by this mode.
    fn assets(&self) -> &'static [AssetEntry];
}

/// Static compile-time table covering all 4 desktop session modes.
pub const MODE_DRIVERS: [&'static dyn ModeDriver; 4] = [
    &crate::mode_driver_research::RESEARCH_DRIVER,
    &crate::mode_driver_investigate::INVESTIGATE_DRIVER,
    &crate::mode_driver_explore::EXPLORE_DRIVER,
    &crate::mode_driver_solve::SOLVE_DRIVER,
];

/// Exhaustive compile-time resolver mapping each [`Mode`] variant to its static [`ModeDriver`].
pub fn driver_for(mode: Mode) -> &'static dyn ModeDriver {
    match mode {
        Mode::Research => &crate::mode_driver_research::RESEARCH_DRIVER,
        Mode::Investigate => &crate::mode_driver_investigate::INVESTIGATE_DRIVER,
        Mode::Explore => &crate::mode_driver_explore::EXPLORE_DRIVER,
        Mode::Solve => &crate::mode_driver_solve::SOLVE_DRIVER,
    }
}

/// Dispatch a `/api/sessions/{id}/<rest...>` sub-route across [`MODE_DRIVERS`].
pub(crate) fn dispatch_mode_session_route(
    stream: &mut TcpStream,
    state: &Arc<DesktopState>,
    method: &str,
    session_id: &str,
    rest: &[&str],
    req: &ParsedRequest,
) -> RouteDispatch {
    for driver in MODE_DRIVERS {
        if driver.dispatch_session_route(stream, state, method, session_id, rest, req)
            == RouteDispatch::Handled
        {
            return RouteDispatch::Handled;
        }
    }
    RouteDispatch::NotMatched
}

/// Dispatch top-level mode API routes across [`MODE_DRIVERS`].
pub(crate) fn dispatch_mode_top_route(
    stream: &mut TcpStream,
    state: &Arc<DesktopState>,
    method: &str,
    segs: &[&str],
    req: &ParsedRequest,
) -> RouteDispatch {
    for driver in MODE_DRIVERS {
        if driver.dispatch_top_route(stream, state, method, segs, req) == RouteDispatch::Handled {
            return RouteDispatch::Handled;
        }
    }
    RouteDispatch::NotMatched
}

/// Resolve a static asset path from the per-mode [`MODE_DRIVERS`] asset tables.
pub fn lookup_mode_asset(clean: &str) -> Option<StaticAsset> {
    for driver in MODE_DRIVERS {
        if let Some(entry) = driver.assets().iter().find(|entry| entry.path == clean) {
            return Some(entry.into_static_asset());
        }
    }
    None
}
