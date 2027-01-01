//! Role resolution, connection checks, sandbox ID derivation, and CLI setup helpers for
//! Solve CLI Verifier routes (`#22`).

use crate::agent_models::{resolve_solve_verifier_transport, SolveVerifierTarget};
use crate::cli_turn_setup::{check_sandbox_id, CliRouteKind};
use crate::state::{DesktopState, UiSettings};
use agent::ProviderKind;
use cli_route::antigravity::Antigravity;
use cli_route::claude::ClaudeCode;
use cli_route::codex::CodexCli;
use cli_route::VendorCli;
use ledger::sha256_hex;
use research_tools::solve_model::{compute_review_independence, ReviewIndependence, RoleModel, SolveRoles};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct CliVerifierTarget {
    pub kind: CliRouteKind,
    pub role: RoleModel,
    pub independence: ReviewIndependence,
    pub routing_reason: String,
}

pub enum SolveVerifierRoute {
    InCore(SolveVerifierTarget),
    Cli(CliVerifierTarget),
}

impl SolveVerifierRoute {
    pub fn role(&self) -> &RoleModel {
        match self {
            Self::InCore(t) => &t.role,
            Self::Cli(t) => &t.role,
        }
    }

    pub fn transport_label(&self) -> &'static str {
        match self {
            Self::InCore(_) => "in_core_api",
            Self::Cli(t) => match t.kind {
                CliRouteKind::Claude => "claude_cli",
                CliRouteKind::Antigravity => "antigravity_cli",
                CliRouteKind::Codex => "codex_cli",
            },
        }
    }
}

/// Distinct AppContainer sandbox session id (`<= 43` chars `[a-z0-9._-]`) for isolated CLI verifier
/// turns — strictly separate from both Solver `<sid>` and Check `<sid>-chk`.
pub fn verifier_sandbox_id(session: &str) -> String {
    let lower = session.to_ascii_lowercase();
    let check_id = check_sandbox_id(session);
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
            })
    };
    let candidate = format!("{lower}-vrf");
    if valid(&candidate) && candidate.len() <= 43 && candidate != lower && candidate != check_id {
        candidate
    } else {
        format!("vrf-{}", &sha256_hex(session.as_bytes())[..16])
    }
}

fn default_cli_model(kind: CliRouteKind) -> &'static str {
    match kind {
        CliRouteKind::Claude => crate::cli_turn_setup::DEFAULT_CLI_MODEL,
        CliRouteKind::Antigravity => crate::antigravity::DEFAULT_AGY_MODEL,
        CliRouteKind::Codex => crate::codex_cli::DEFAULT_CODEX_MODEL,
    }
}

fn validate_cli_verifier_model(
    raw: &str,
    default_model: &str,
    allow_empty: bool,
) -> Result<String, (u16, String)> {
    let m = raw.trim();
    if m.is_empty() {
        return if allow_empty {
            Ok(default_model.to_string())
        } else {
            Err((400, "`verifier.model` must be a non-empty string".to_string()))
        };
    }
    if m.len() > 160 || m.starts_with('-') || m.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err((400, format!("invalid model `{m}` for Solve verifier")));
    }
    Ok(m.to_string())
}

pub fn check_cli_verifier_connected(state: &DesktopState, kind: CliRouteKind) -> Result<(), (u16, String)> {
    let ok = match kind {
        CliRouteKind::Claude => crate::connections::claude_status(state).connected,
        CliRouteKind::Antigravity => crate::antigravity::agy_status(state).connected,
        CliRouteKind::Codex => crate::codex_cli::codex_status(state).connected,
    };
    if ok {
        Ok(())
    } else {
        let msg = match kind {
            CliRouteKind::Claude => "Claude Code is configured as Verifier, but Claude Code CLI is not connected.",
            CliRouteKind::Antigravity => "Antigravity is configured as Verifier, but Antigravity CLI is not connected.",
            CliRouteKind::Codex => "OpenAI Codex is configured as Verifier, but Codex CLI is not connected.",
        };
        Err((400, msg.to_string()))
    }
}

fn resolve_solver_role(
    ui: &UiSettings,
    setup_roles: Option<&SolveRoles>,
    solver_fallback: Option<&RoleModel>,
) -> RoleModel {
    setup_roles
        .map(|r| &r.solver)
        .filter(|s| !s.provider.trim().is_empty())
        .cloned()
        .or_else(|| solver_fallback.filter(|s| !s.provider.trim().is_empty()).cloned())
        .unwrap_or_else(|| RoleModel {
            provider: ui.default_provider.clone().unwrap_or_default(),
            model: ui.default_model.clone().unwrap_or_default(),
        })
}

fn build_assigned_cli_target(
    state: &DesktopState,
    kind: CliRouteKind,
    model_raw: &str,
    allow_empty_model: bool,
    solver_role: &RoleModel,
    routing_reason: &str,
) -> Result<SolveVerifierRoute, (u16, String)> {
    let model = validate_cli_verifier_model(model_raw, default_cli_model(kind), allow_empty_model)?;
    check_cli_verifier_connected(state, kind)?;
    let model = if kind == CliRouteKind::Antigravity {
        crate::antigravity::resolve_model_for_effort(Some(state), &model, None)
    } else {
        model
    };
    let verifier_role = RoleModel {
        provider: kind.provider_id().to_string(),
        model,
    };
    let independence = compute_review_independence(solver_role, &verifier_role);
    Ok(SolveVerifierRoute::Cli(CliVerifierTarget {
        kind,
        role: verifier_role,
        independence,
        routing_reason: routing_reason.to_string(),
    }))
}

fn build_assigned_incore_target(
    state: &DesktopState,
    provider_raw: &str,
    model_raw: &str,
    solver_role: &RoleModel,
    routing_reason: &str,
) -> Result<SolveVerifierRoute, (u16, String)> {
    let pk = ProviderKind::parse(provider_raw.trim())
        .map_err(|e| (400, format!("invalid verifier provider `{}`: {e}", provider_raw.trim())))?;
    let model = if model_raw.trim().is_empty() {
        pk.default_model().to_string()
    } else {
        let m = model_raw.trim();
        if m.len() > 160 || m.starts_with('-') || m.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err((400, format!("invalid model `{m}` for Solve verifier")));
        }
        pk.resolve_model(m)
    };
    let transport = state
        .build_transport(pk, &model)
        .map_err(|e| (400, format!("failed to build Solve verifier transport: {e}")))?;
    let role = RoleModel {
        provider: pk.cli_name().to_string(),
        model,
    };
    let independence = compute_review_independence(solver_role, &role);
    Ok(SolveVerifierRoute::InCore(SolveVerifierTarget {
        transport,
        role,
        independence,
        routing_reason: routing_reason.to_string(),
    }))
}

/// Resolve ONLY explicitly configured Solve Verifier roles (`override` -> `setup.roles.verifier` ->
/// `ui.agent_models.{step_verifier,full_verifier,verifier}`). Never fabricates a fallback verifier
/// when user left Verifier unassigned (`Ok(None)`). Supports both CLI and in-core providers.
pub fn resolve_assigned_solve_verifier(
    state: &DesktopState,
    ui: &UiSettings,
    setup_roles: Option<&SolveRoles>,
    verifier_override: Option<&RoleModel>,
    solver_fallback: Option<&RoleModel>,
) -> Result<Option<SolveVerifierRoute>, (u16, String)> {
    let solver_role = resolve_solver_role(ui, setup_roles, solver_fallback);
    let candidate: Option<(String, String, &str)> = verifier_override
        .filter(|r| !r.provider.trim().is_empty())
        .map(|r| (r.provider.trim().to_string(), r.model.trim().to_string(), "request_override"))
        .or_else(|| {
            setup_roles
                .map(|r| &r.verifier)
                .filter(|r| !r.provider.trim().is_empty())
                .map(|r| (r.provider.trim().to_string(), r.model.trim().to_string(), "setup_verifier_role"))
        })
        .or_else(|| {
            ui.agent_models
                .get("step_verifier")
                .or_else(|| ui.agent_models.get("full_verifier"))
                .or_else(|| ui.agent_models.get("verifier"))
                .filter(|s| !s.provider.trim().is_empty())
                .map(|s| (s.provider.trim().to_string(), s.model.trim().to_string(), "assigned_in_settings"))
        });

    let Some((prov, model, reason)) = candidate else {
        return Ok(None);
    };
    if let Some(kind) = CliRouteKind::from_provider(&prov.to_ascii_lowercase()) {
        build_assigned_cli_target(state, kind, &model, true, &solver_role, reason).map(Some)
    } else {
        build_assigned_incore_target(state, &prov, &model, &solver_role, reason).map(Some)
    }
}

/// Resolve the active Solve Verifier route for review execution (`POST /solve/review` and
/// `SolveHostHooks`), honoring CLI providers (`claude-cli`, `antigravity`) at every priority tier
/// including explicit request overrides, setup role, settings role, and connected CLI solver fallback.
pub fn resolve_solve_verifier(
    state: &DesktopState,
    ui: &UiSettings,
    setup_roles: Option<&SolveRoles>,
    req: Option<&Value>,
    solver_fallback: Option<&RoleModel>,
) -> Result<SolveVerifierRoute, (u16, String)> {
    let solver_role = resolve_solver_role(ui, setup_roles, solver_fallback);

    if let Some(r) = req {
        if let Some(v) = r.get("verifier").filter(|v| !v.is_null()) {
            let obj = v.as_object().ok_or_else(|| {
                (400, "`verifier` must be an object `{ provider, model }`".to_string())
            })?;
            let p_raw = obj
                .get("provider")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| (400, "`verifier.provider` must be a non-empty string".to_string()))?;
            if let Some(kind) = CliRouteKind::from_provider(&p_raw.to_ascii_lowercase()) {
                let m_raw = obj
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                return build_assigned_cli_target(state, kind, m_raw, false, &solver_role, "request_override");
            }
            return resolve_solve_verifier_transport(state, ui, setup_roles, req, solver_fallback)
                .map(SolveVerifierRoute::InCore);
        }
        if let (Some(p), Some(m)) = (
            r.get("provider").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()),
            r.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()),
        ) {
            if let Some(kind) = CliRouteKind::from_provider(&p.to_ascii_lowercase()) {
                return build_assigned_cli_target(state, kind, m, false, &solver_role, "request_override");
            }
        }
    }

    if let Some(v) = setup_roles.map(|r| &r.verifier).filter(|r| !r.provider.trim().is_empty()) {
        if let Some(kind) = CliRouteKind::from_provider(&v.provider.trim().to_ascii_lowercase()) {
            return build_assigned_cli_target(state, kind, &v.model, true, &solver_role, "setup_verifier_role");
        }
    } else if let Some((spec, reason)) = ui
        .agent_models
        .get("verifier")
        .filter(|s| !s.provider.trim().is_empty())
        .map(|s| (s, "assigned_in_settings"))
        .or_else(|| {
            ui.agent_models
                .get("full_verifier")
                .or_else(|| ui.agent_models.get("step_verifier"))
                .filter(|s| !s.provider.trim().is_empty())
                .map(|s| (s, "assigned_legacy_verifier"))
        })
    {
        if let Some(kind) = CliRouteKind::from_provider(&spec.provider.trim().to_ascii_lowercase()) {
            return build_assigned_cli_target(state, kind, &spec.model, true, &solver_role, reason);
        }
    } else if let Some(kind) = CliRouteKind::from_provider(&solver_role.provider.trim().to_ascii_lowercase()) {
        return build_assigned_cli_target(
            state,
            kind,
            &solver_role.model,
            true,
            &solver_role,
            "same_model_fallback",
        );
    }

    resolve_solve_verifier_transport(state, ui, setup_roles, req, solver_fallback)
        .map(SolveVerifierRoute::InCore)
}

type CliSetupTuple = (Box<dyn VendorCli>, Vec<&'static str>, bool, PathBuf);

pub(crate) fn cli_setup_for_kind(
    state: &DesktopState,
    kind: CliRouteKind,
) -> Result<CliSetupTuple, String> {
    let env_lookup = |n: &str| state.env_var(n);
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
    let (vendor, allowed_env, allow_env_auth, explicit_exe): (
        Box<dyn VendorCli>,
        Vec<&'static str>,
        bool,
        Option<&Path>,
    ) = match kind {
        CliRouteKind::Claude => {
            let allowed = cli_route::env_auth::check(ClaudeCode.env_auth_vars(), &auth_env)?;
            (
                Box::new(ClaudeCode),
                allowed,
                cli_route::env_auth::opted_in(&auth_env),
                state.cfg.claude_exe.as_deref(),
            )
        }
        CliRouteKind::Antigravity => {
            let allowed = cli_route::antigravity::check_env_auth(&auth_env)?;
            let opted = cli_route::env_auth::flag_set(cli_route::antigravity::ALLOW_ENV_AUTH_VAR, &auth_env);
            (
                Box::new(Antigravity::new()),
                allowed,
                opted,
                state.cfg.agy_exe.as_deref(),
            )
        }
        CliRouteKind::Codex => {
            let allowed = cli_route::codex::check_env_auth(&auth_env)?;
            let opted = cli_route::env_auth::flag_set(cli_route::codex::ALLOW_CODEX_ENV_AUTH_VAR, &auth_env);
            (
                Box::new(CodexCli),
                allowed,
                opted,
                state.cfg.codex_exe.as_deref(),
            )
        }
    };
    let cli_exe = vendor.locate(explicit_exe, &env_lookup)?;
    Ok((vendor, allowed_env, allow_env_auth, cli_exe))
}
