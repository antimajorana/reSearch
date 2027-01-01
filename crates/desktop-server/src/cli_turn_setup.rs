//! Subscription-CLI turn setup helpers: route detection, model selection,
//! `core.exe` resolution, and launch environment construction.
//!
//! Split out of `cli_turn.rs` (Checkpoint S15a, shared seam with Explore X18)
//! so both files stay well below the 600-line limit.

use crate::mode_driver::{driver_for, CliPromptRequest};
use crate::state::{DesktopState, SessionMeta, ANTIGRAVITY_ROUTE, CLAUDE_CLI_ROUTE, CODEX_CLI_ROUTE};
use crate::DesktopConfig;
use cli_route::core_tools::CORE_TOOL_PROFILE_ENV;
use ledger::Ledger;
use research_tools::paper_key::Mode;
use research_tools::tool_profile::{
    active_profile_for_session_events, session_mode_from_events, ToolProfile,
};
use research_tools::{strip_verbatim_prefix, LiteratureEndpoints};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use crate::mode_driver_solve::build_solve_cli_prompt;

/// Model alias used when neither the request nor the session names one.
pub const DEFAULT_CLI_MODEL: &str = "sonnet";

/// Solve check-process environment variable names passed to `core.exe` (`solve.md` 5.1, S15).
pub const CORE_CHECK_SCRATCH_ENV: &str = "CORE_CHECK_SCRATCH";
pub const CORE_CHECK_PYCACHE_ENV: &str = "CORE_CHECK_PYCACHE";
pub const CORE_CHECK_TIMEOUT_ENV: &str = "CORE_CHECK_TIMEOUT_S";
/// Default host auto-check timeout in seconds (`solve.md` 5.1).
pub const DEFAULT_SOLVE_CHECK_TIMEOUT_S: u64 = 10;
/// Fixed Solve resume-brief reminder (`solve.md` 5.5).
pub const SOLVE_HANDLE_SURVIVAL_LINE: &str = "Python variables do not survive; only handles do.";

/// Which subscription CLI a session runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliRouteKind {
    Claude,
    Antigravity,
    Codex,
}

impl CliRouteKind {
    /// The `provider` value (and [`SessionMeta::route`]) of the route.
    pub fn provider_id(self) -> &'static str {
        match self {
            Self::Claude => CLAUDE_CLI_ROUTE,
            Self::Antigravity => ANTIGRAVITY_ROUTE,
            Self::Codex => CODEX_CLI_ROUTE,
        }
    }

    /// The route label its ledger start events carry.
    pub fn ledger_route(self) -> &'static str {
        match self {
            Self::Claude => cli_route::claude::ROUTE,
            Self::Antigravity => cli_route::antigravity::ROUTE,
            Self::Codex => cli_route::codex::ROUTE,
        }
    }

    pub fn from_provider(p: &str) -> Option<Self> {
        [Self::Claude, Self::Antigravity, Self::Codex]
            .into_iter()
            .find(|k| k.provider_id() == p)
    }

    pub fn from_ledger_route(r: &str) -> Option<Self> {
        [Self::Claude, Self::Antigravity, Self::Codex]
            .into_iter()
            .find(|k| k.ledger_route() == r)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::Codex => "OpenAI Codex",
        }
    }

    pub(crate) fn cli_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Antigravity => "The Antigravity CLI",
            Self::Codex => "The Codex CLI",
        }
    }
}

pub(crate) fn route_of_first_start(events: &[ledger::Event]) -> Option<String> {
    events
        .iter()
        .find(|e| {
            (e.kind == "session.start" || e.kind == "session.resume")
                && e.payload.get("route").and_then(Value::as_str).is_some()
        })
        .and_then(|e| e.payload.get("route").and_then(Value::as_str))
        .map(str::to_string)
}

/// The subscription CLI a session's metadata binds it to, if any.
pub(crate) fn meta_kind(meta: Option<&SessionMeta>) -> Option<CliRouteKind> {
    let m = meta?;
    match m.route.as_deref() {
        Some(r) => CliRouteKind::from_provider(r),
        None => m.default_provider.as_deref().and_then(CliRouteKind::from_provider),
    }
}

/// Route (and provenance) to show for a session: what its first start event recorded, or
/// the subscription-CLI route the session is bound to when it has no turn yet.
pub fn session_route(meta: Option<&SessionMeta>, events: &[ledger::Event]) -> (Value, Value) {
    if let Some(start) = events.iter().find(|e| {
        (e.kind == "session.start" || e.kind == "session.resume")
            && e.payload.get("route").and_then(Value::as_str).is_some()
    }) {
        return (
            start.payload.get("route").cloned().unwrap_or(Value::Null),
            start.payload.get("provenance").cloned().unwrap_or(Value::Null),
        );
    }
    if let Some(kind) = meta_kind(meta) {
        return (json!(kind.ledger_route()), json!(cli_route::PROVENANCE));
    }
    (Value::Null, Value::Null)
}

/// Which subscription-CLI route this turn runs on, if any. Binds an unbound session that
/// has no turns yet when the request asks for `claude-cli` or `antigravity`; refuses to mix
/// routes in one session (409). The binding is final only once a `session.start` is in the
/// ledger: until then (a first turn refused before it started) another provider may take
/// the session.
pub(crate) fn wants_cli_route(
    state: &DesktopState,
    session_id: &str,
    req: &Value,
) -> Result<Option<CliRouteKind>, (u16, String)> {
    let requested = req.get("provider").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let meta = state.load_meta(session_id);
    let bound = meta_kind(meta.as_ref());
    let events = state
        .open_ledger_readonly()
        .and_then(|opt| match opt {
            Some(l) => l.read_session(session_id).map_err(|e| e.to_string()),
            None => Ok(Vec::new()),
        })
        .map_err(|e| (500, e))?;
    let recorded = route_of_first_start(&events);
    let recorded_kind = recorded.as_deref().and_then(CliRouteKind::from_ledger_route);
    if let Some(kind) = requested.and_then(CliRouteKind::from_provider) {
        if recorded.is_some() && recorded_kind != Some(kind) {
            return Err((409, format!(
                "session `{session_id}` already has turns on another route; start a new session for {}",
                kind.name()
            )));
        }
        if bound != Some(kind) {
            // Provisional until the turn records `session.start` (see the rebinding below).
            let mut m = meta.ok_or_else(|| (404, format!("session `{session_id}` has no metadata to bind")))?;
            m.route = Some(kind.provider_id().to_string());
            m.default_provider = Some(kind.provider_id().to_string());
            m.default_model = req.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            state.save_meta(&m).map_err(|e| (500, e))?;
        }
        return Ok(Some(kind));
    }
    let runs_on = |kind: CliRouteKind, other: &str| {
        (409, format!(
            "session `{session_id}` runs on {} ({}); start a new session to use `{other}`",
            kind.name(),
            kind.provider_id()
        ))
    };
    match (requested, recorded_kind, bound) {
        (Some(other), Some(kind), _) => Err(runs_on(kind, other)),
        // Bound in its metadata, but no turn ever started there (refused before
        // `session.start`, for example by the billing check or a missing CLI): the binding
        // was only provisional, so the session may move to the API route.
        (Some(_), None, Some(kind)) if recorded.is_none() => {
            if let Some(mut m) = meta {
                m.route = None;
                if m.default_provider.as_deref() == Some(kind.provider_id()) {
                    m.default_provider = None;
                    m.default_model = None;
                }
                state.save_meta(&m).map_err(|e| (500, e))?;
            }
            Ok(None)
        }
        (Some(other), None, Some(kind)) => Err(runs_on(kind, other)),
        (Some(_), None, None) => Ok(None),
        (None, recorded_kind, bound) => {
            let mut resolved = recorded_kind.or(bound);
            let meta_provider_unset = meta
                .as_ref()
                .and_then(|m| m.default_provider.as_deref())
                .is_none_or(|s| s.trim().is_empty());
            if resolved.is_none() && recorded.is_none() && meta_provider_unset {
                resolved = crate::agent_models::orchestrator_cli_override(state).map(|(k, _)| k);
            }
            Ok(resolved)
        }
    }
}

/// A model alias, full model name or slug: never something the CLI could read as a flag.
pub(crate) fn pick_model_for_turn(
    state: Option<&DesktopState>,
    req: &Value,
    meta: Option<&SessionMeta>,
    ui: &crate::state::UiSettings,
    kind: CliRouteKind,
    effort: Option<&str>,
) -> Result<String, String> {
    let default = match kind {
        CliRouteKind::Claude => DEFAULT_CLI_MODEL,
        CliRouteKind::Antigravity => crate::antigravity::DEFAULT_AGY_MODEL,
        CliRouteKind::Codex => crate::codex_cli::DEFAULT_CODEX_MODEL,
    };
    let mut model = req
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| meta.filter(|m| meta_kind(Some(m)) == Some(kind)).and_then(|m| m.default_model.clone()))
        .or_else(|| {
            ui.agent_models
                .get("orchestrator")
                .filter(|s| CliRouteKind::from_provider(&s.provider) == Some(kind))
                .map(|s| s.model.clone())
        })
        .unwrap_or_else(|| default.to_string());
    if kind == CliRouteKind::Antigravity {
        model = crate::antigravity::resolve_model_for_effort(state, &model, effort);
    }
    let ok = match kind {
        CliRouteKind::Claude => {
            !model.starts_with('-')
                && model.len() <= 100
                && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '[' | ']' | '@'))
        }
        CliRouteKind::Antigravity => cli_route::antigravity::valid_model_id(&model),
        CliRouteKind::Codex => crate::codex_cli::valid_model_id(&model),
    };
    if ok {
        Ok(model)
    } else {
        Err(format!("invalid model `{model}` for {}", kind.name()))
    }
}

pub(crate) fn resolve_core_exe(cfg: &DesktopConfig) -> Result<PathBuf, String> {
    let check = |p: PathBuf, from: &str| {
        if p.is_file() {
            Ok(p)
        } else {
            Err(format!("{} not found ({from})", p.display()))
        }
    };
    if let Some(p) = &cfg.core_exe {
        return check(p.clone(), "--core-exe");
    }
    if let Some(p) = std::env::var_os("RE_SEARCH_CORE_EXE").filter(|v| !v.is_empty()) {
        return check(PathBuf::from(p), "RE_SEARCH_CORE_EXE");
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let beside = exe
        .parent()
        .ok_or("executable has no directory")?
        .join(format!("core{}", std::env::consts::EXE_SUFFIX));
    check(beside, "beside the running executable; pass --core-exe or set RE_SEARCH_CORE_EXE")
}

pub(crate) fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Detect the session's mode and active frozen [`ToolProfile`] from its ledger events.
pub fn resolve_cli_turn_profile(events: &[ledger::Event]) -> Result<(Mode, ToolProfile), String> {
    let mode = session_mode_from_events(events);
    driver_for(mode)
        .validate_cli_route(false)
        .map_err(|(_, msg)| msg)?;
    let profile = active_profile_for_session_events(events)?;
    Ok((mode, profile))
}

/// Distinct AppContainer sandbox session id (`1..=43` lowercase ASCII `[a-z0-9._-]`) for the
/// isolated Solve check worker; mirrors `mcp-server/src/solve_wire::check_sandbox_id`.
pub fn check_sandbox_id(session: &str) -> String {
    let lower = session.to_ascii_lowercase();
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
    };
    let candidate = format!("{lower}-chk");
    if valid(&candidate) && candidate.len() <= 43 && candidate != lower {
        candidate
    } else {
        format!("chk-{}", &ledger::sha256_hex(session.as_bytes())[..16])
    }
}

/// Mode-aware environment for `core.exe`: always propagates `CORE_TOOL_PROFILE` and
/// delegates mode-specific environment setup to `driver_for(mode)`.
#[allow(clippy::too_many_arguments)]
pub fn core_env_for_profile(
    cfg: &DesktopConfig,
    session: &str,
    token: &str,
    relay_addr: &str,
    scratch: &Path,
    pycache: &Path,
    workspace: Option<&Path>,
    mode: Mode,
    profile_name: &str,
    check_dirs: Option<(&Path, &Path)>,
) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = [
        ("CORE_SESSION", session.to_string()),
        ("CORE_SESSION_TOKEN", token.to_string()),
        ("CORE_DATA_DIR", path_str(&cfg.data_dir)),
        ("CORE_APPROVAL_ADDR", relay_addr.to_string()),
        ("CORE_SCRATCH", path_str(scratch)),
        ("CORE_PYCACHE", path_str(pycache)),
        (CORE_TOOL_PROFILE_ENV, profile_name.to_string()),
        ("CORE_EVAL_TIMEOUT_S", cfg.eval_timeout_s.max(30).to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    driver_for(mode).configure_cli_core_env(cfg, &mut env, check_dirs);
    if let Some(ws) = workspace {
        env.insert("CORE_WORKSPACE".into(), path_str(&strip_verbatim_prefix(ws)));
    }
    let ep = &cfg.literature_endpoints;
    let def = LiteratureEndpoints::default();
    for (name, val, default) in [
        ("RE_SEARCH_ARXIV_BASE", &ep.arxiv_api_base, &def.arxiv_api_base),
        ("RE_SEARCH_INSPIRE_BASE", &ep.inspire_api_base, &def.inspire_api_base),
        ("RE_SEARCH_CROSSREF_BASE", &ep.crossref_api_base, &def.crossref_api_base),
        ("RE_SEARCH_S2_BASE", &ep.semantic_scholar_api_base, &def.semantic_scholar_api_base),
        ("RE_SEARCH_OPENALEX_BASE", &ep.openalex_api_base, &def.openalex_api_base),
    ] {
        if val != default {
            env.insert(name.into(), val.clone());
        }
    }
    env
}

/// Constructed CLI prompt and history-replay metadata recorded on `session.start`/`session.resume`.
#[derive(Debug, Clone)]
pub struct CliPromptBuild {
    pub prompt: String,
    pub replayed: bool,
    pub history_chars: usize,
    pub turns_included: usize,
    pub turns_dropped: usize,
}

/// Build the mode-specific prompt sent to a subscription CLI on stdin by dispatching
/// through `driver_for(mode)`.
#[allow(clippy::too_many_arguments)]
pub fn build_cli_prompt(
    mode: Mode,
    existing: &[ledger::Event],
    ledger: Option<&Ledger>,
    eff_msg: &str,
    conventions: Option<&str>,
    project_context: Option<&str>,
    needs_title: bool,
    has_python: bool,
) -> CliPromptBuild {
    driver_for(mode).build_cli_prompt(&CliPromptRequest {
        existing,
        ledger,
        eff_msg,
        conventions,
        project_context,
        needs_title,
        has_python,
        req: None,
    })
}
