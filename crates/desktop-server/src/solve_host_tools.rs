//! Host-side Solve extension tools (`explore_approaches`, `lean_verify`, `external_cas_eval`,
//! workspace manuscript tools, and read-only-discovered `mcp_ext__*` stdio MCP tools).
//!
//! All mutating or code-executing host tools route through `tools::Router` with
//! `research_policy()` and `UiApprover` (uncontained host, `ApprovalScope::Once`).

use crate::agent_models::resolve_in_core_role_model;
use crate::approver::UiApprover;
use crate::cli_turn::CliRouteKind;
use crate::solve_workers::DesktopIsolatedWorkerFactory;
use crate::state::DesktopState;
use agent::solve_swarm::{
    explore_approaches_tool_spec, run_solve_swarm, SolveSwarmRunCtx, EXPLORE_APPROACHES,
};
use agent::verifier_tools::IsolatedWorkerFactory;
use agent::{CancelToken, ProviderKind, ToolSpec, Transport, DEFAULT_MAX_TOKENS, SOLVE_ROUTER_CALLER};
use ledger::Ledger;
use policy::EffectClass;
use research_tools::external_engines::{
    external_cas_eval_def, run_external_cas_eval, EXTERNAL_CAS_EVAL,
};
use research_tools::latex_compile::{latex_compile_def, LATEX_COMPILE};
use research_tools::lean_axiom_audit::{lean_verify_def, run_lean_verify, LEAN_VERIFY};
use research_tools::mcp_client::{
    call_external_mcp_tool, discover_mcp_tools, load_mcp_configs_readonly,
    parse_external_mcp_tool_name, DiscoveredMcpTool, ExternalMcpServerConfig, MCP_EXT_PREFIX,
};
use research_tools::solve_state::SolveState;
use research_tools::write_tools::{fs_write_def, latex_patch_def, FS_WRITE, LATEX_PATCH};
use research_tools::{research_policy, ResearchEnv};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tools::{ApprovalScope, CallCtx, CallOutcome, Registry, Router, ToolDef};

const HOST_TOOL_CONTAINMENT: &str = "host tool (outside Python sandbox)";

/// Cached per-hook discovery results for configured external stdio MCP servers.
#[derive(Default)]
pub(super) struct HostMcpCache(Mutex<Option<Vec<DiscoveredMcpTool>>>);

impl HostMcpCache {
    fn discover(&self, configs: &[ExternalMcpServerConfig]) -> Vec<DiscoveredMcpTool> {
        if configs.is_empty() {
            return Vec::new();
        }
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            return cached.clone();
        }
        let per_server: Vec<Vec<DiscoveredMcpTool>> = std::thread::scope(|s| {
            let handles: Vec<_> = configs
                .iter()
                .map(|cfg| s.spawn(move || discover_mcp_tools(cfg).unwrap_or_default()))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        let flat: Vec<DiscoveredMcpTool> = per_server.into_iter().flatten().collect();
        *guard = Some(flat.clone());
        flat
    }
}

fn tool_spec_from_def(def: ToolDef) -> ToolSpec {
    ToolSpec {
        name: def.id,
        description: def.description,
        input_schema: def.input_schema,
    }
}

pub(super) fn extra_host_tool_specs(
    state: &DesktopState,
    env: &ResearchEnv,
    mcp_cache: &HostMcpCache,
) -> Vec<ToolSpec> {
    let mut specs = vec![
        explore_approaches_tool_spec(),
        tool_spec_from_def(lean_verify_def()),
        tool_spec_from_def(external_cas_eval_def()),
    ];
    if env.workspace_root.is_some() {
        specs.push(tool_spec_from_def(fs_write_def()));
        specs.push(tool_spec_from_def(latex_patch_def()));
        specs.push(tool_spec_from_def(latex_compile_def()));
    }
    let configs = load_mcp_configs_readonly(&state.cfg.data_dir);
    for tool in mcp_cache.discover(&configs) {
        let description = if tool.description.trim().is_empty() {
            format!("External MCP tool `{}` on server `{}`.", tool.name, tool.server_id)
        } else {
            format!("[MCP:{}] {}", tool.server_id, tool.description)
        };
        specs.push(ToolSpec {
            name: tool.namespaced_name,
            description,
            input_schema: tool.input_schema,
        });
    }
    specs
}

fn run_through_host_router(
    state: &Arc<DesktopState>,
    session: &str,
    tool_name: &str,
    input: &Value,
    cancel: Option<&CancelToken>,
    register_fn: impl FnOnce(&mut Registry),
) -> (bool, String) {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return (true, json!({ "error": "stopped by user" }).to_string());
    }
    let ledger = match state.open_ledger() {
        Ok(l) => l,
        Err(e) => return (true, json!({ "error": e }).to_string()),
    };
    let mut registry = Registry::new();
    register_fn(&mut registry);
    let approver = Arc::new(UiApprover::new(
        Arc::clone(state),
        HOST_TOOL_CONTAINMENT.to_string(),
        false,
    ));
    let router = Router::new(registry, research_policy(), ledger, session, approver);
    match router.try_call(SOLVE_ROUTER_CALLER, tool_name, input) {
        Ok(CallOutcome::Ok(val)) => (false, val.to_string()),
        Ok(CallOutcome::Denied(reason)) => {
            (true, json!({ "error": format!("DENIED: {reason}") }).to_string())
        }
        Ok(CallOutcome::Error(err)) => (true, json!({ "error": err }).to_string()),
        Err(e) => (true, json!({ "error": e }).to_string()),
    }
}

fn build_swarm_transport(
    state: &DesktopState,
    solver_fallback: &research_tools::solve_model::RoleModel,
) -> Result<(Box<dyn Transport>, String), String> {
    let p_raw = solver_fallback.provider.trim();
    if !p_raw.is_empty() && CliRouteKind::from_provider(&p_raw.to_ascii_lowercase()).is_none() {
        if let Ok(pk) = ProviderKind::parse(p_raw) {
            let m = if solver_fallback.model.trim().is_empty() {
                pk.default_model().to_string()
            } else {
                pk.resolve_model(solver_fallback.model.trim())
            };
            if let Ok(transport) = state.build_transport(pk, &m) {
                return Ok((transport, m));
            }
        }
    }
    let (pk, m) = resolve_in_core_role_model(state, "orchestrator", None, true)
        .map_err(|(_, msg)| msg)?;
    let transport = state
        .build_transport(pk, &m)
        .map_err(|e| format!("failed to build Solve swarm transport: {e}"))?;
    Ok((transport, m))
}

#[allow(clippy::too_many_arguments)]
fn exec_explore_approaches(
    state: &DesktopState,
    env: &Arc<ResearchEnv>,
    req: &Value,
    solver_fallback: &research_tools::solve_model::RoleModel,
    factory: &Arc<dyn IsolatedWorkerFactory>,
    ledger: &Ledger,
    session: &str,
    input: &Value,
    cancel: Option<&CancelToken>,
) -> (bool, String) {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return (true, json!({ "error": "stopped by user" }).to_string());
    }
    let conventions = ledger
        .read_session(session)
        .ok()
        .and_then(|evs| SolveState::from_events(&evs).setup.map(|s| s.conventions));
    let (transport, model) = match build_swarm_transport(state, solver_fallback) {
        Ok(pair) => pair,
        Err(err) => return (true, json!({ "error": err }).to_string()),
    };
    let max_tokens = req
        .get("max_tokens")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n >= 1)
        .unwrap_or(DEFAULT_MAX_TOKENS);
    let ctx = SolveSwarmRunCtx {
        transport: transport.as_ref(),
        model,
        max_tokens,
        ledger,
        env: Arc::clone(env),
        session,
        factory,
        cancel,
        conventions: conventions.as_deref(),
    };
    match run_solve_swarm(&ctx, input) {
        Ok(val) => (false, val.to_string()),
        Err(err) => (true, json!({ "error": err }).to_string()),
    }
}

fn exec_external_mcp_tool(
    state: &Arc<DesktopState>,
    mcp_cache: &HostMcpCache,
    session: &str,
    tool_name: &str,
    input: &Value,
    cancel: Option<&CancelToken>,
) -> (bool, String) {
    let Some((server_id, remote_name)) = parse_external_mcp_tool_name(tool_name) else {
        return (true, json!({ "error": format!("invalid external MCP tool name `{tool_name}`") }).to_string());
    };
    let configs = load_mcp_configs_readonly(&state.cfg.data_dir);
    let Some(cfg) = configs.iter().find(|c| c.id == server_id).cloned() else {
        return (true, json!({ "error": format!("external MCP server `{server_id}` is not configured") }).to_string());
    };
    let discovered = mcp_cache.discover(&configs);
    let Some(spec) = discovered.into_iter().find(|t| t.namespaced_name == tool_name) else {
        return (true, json!({ "error": format!("external MCP tool `{tool_name}` was not discovered on `{server_id}`") }).to_string());
    };
    let def = ToolDef {
        id: spec.namespaced_name,
        description: spec.description,
        input_schema: spec.input_schema,
        effect: EffectClass::ExecuteCode,
        approval_scope: ApprovalScope::Once,
    };
    run_through_host_router(state, session, tool_name, input, cancel, move |registry| {
        registry.register(
            def,
            Arc::new(move |_ctx: &CallCtx<'_>, args: &Value| {
                call_external_mcp_tool(&cfg, &remote_name, args)
            }),
        );
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_host_extension_tool(
    state: &Arc<DesktopState>,
    env: &Arc<ResearchEnv>,
    req: &Value,
    solver_fallback: &research_tools::solve_model::RoleModel,
    mcp_cache: &HostMcpCache,
    ledger: &Ledger,
    session: &str,
    tool_name: &str,
    input: &Value,
    cancel: Option<&CancelToken>,
) -> Option<Result<(bool, String), String>> {
    match tool_name {
        EXPLORE_APPROACHES => {
            let factory: Arc<dyn IsolatedWorkerFactory> =
                Arc::new(DesktopIsolatedWorkerFactory::new(Arc::clone(state)));
            Some(Ok(exec_explore_approaches(
                state,
                env,
                req,
                solver_fallback,
                &factory,
                ledger,
                session,
                input,
                cancel,
            )))
        }
        LEAN_VERIFY => {
            let env_c = Arc::clone(env);
            let sid = session.to_string();
            Some(Ok(run_through_host_router(
                state,
                session,
                LEAN_VERIFY,
                input,
                cancel,
                move |registry| {
                    registry.register(
                        lean_verify_def(),
                        Arc::new(move |_ctx: &CallCtx<'_>, args: &Value| {
                            run_lean_verify(&env_c, &sid, args)
                        }),
                    );
                },
            )))
        }
        EXTERNAL_CAS_EVAL => {
            let env_c = Arc::clone(env);
            let sid = session.to_string();
            Some(Ok(run_through_host_router(
                state,
                session,
                EXTERNAL_CAS_EVAL,
                input,
                cancel,
                move |registry| {
                    registry.register(
                        external_cas_eval_def(),
                        Arc::new(move |_ctx: &CallCtx<'_>, args: &Value| {
                            run_external_cas_eval(&env_c, &sid, args)
                        }),
                    );
                },
            )))
        }
        FS_WRITE | LATEX_PATCH | LATEX_COMPILE => {
            if env.workspace_root.is_none() {
                return Some(Ok((
                    true,
                    json!({ "error": "no workspace directory is attached to this session" }).to_string(),
                )));
            }
            let env_c = Arc::clone(env);
            Some(Ok(run_through_host_router(
                state,
                session,
                tool_name,
                input,
                cancel,
                move |registry| {
                    research_tools::write_tools::register(registry, env_c);
                },
            )))
        }
        name if name.starts_with(MCP_EXT_PREFIX) => Some(Ok(exec_external_mcp_tool(
            state, mcp_cache, session, name, input, cancel,
        ))),
        _ => None,
    }
}
