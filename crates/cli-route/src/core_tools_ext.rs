//! Extended CLI/MCP tool registration (`lean_verify`, `external_cas_eval`, and outbound stdio
//! `mcp_ext__*` tools) for `research/1` and `solve/1` only (never `explore/1` or verifier roles).

use policy::{Decision, EffectClass, Match, Policy, Rule};
use research_tools::external_engines::{external_cas_eval_def, run_external_cas_eval};
use research_tools::lean_axiom_audit::{lean_verify_def, run_lean_verify};
use research_tools::mcp_client::{
    call_external_mcp_tool, discover_mcp_tools, load_mcp_configs_readonly, DiscoveredMcpTool,
    ExternalMcpServerConfig,
};
use research_tools::policy_preset::{SOLVE_CHECK_CALLER, SOLVE_VERIFIER_CALLER};
use research_tools::tool_profile::{PROFILE_RESEARCH_V1, PROFILE_SOLVE_V1};
use research_tools::ResearchEnv;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use tools::{ApprovalScope, CallCtx, Registry, ToolDef, ToolHandler};

fn append_solve_ext_policy_rules(policy: &mut Policy, tool_id: &str) {
    policy.rules.push(Rule {
        id: format!("solve-{tool_id}-ask"),
        caller: Match::Any,
        tool: Match::Exact(tool_id.to_string()),
        effect: Some(EffectClass::ExecuteCode),
        tool_def_hash: None,
        decision: Decision::Ask,
    });
    policy.rules.push(Rule {
        id: format!("host-check-deny-{tool_id}"),
        caller: Match::Exact(SOLVE_CHECK_CALLER.to_string()),
        tool: Match::Exact(tool_id.to_string()),
        effect: None,
        tool_def_hash: None,
        decision: Decision::Deny,
    });
    policy.rules.push(Rule {
        id: format!("verifier-solve-deny-{tool_id}"),
        caller: Match::Exact(SOLVE_VERIFIER_CALLER.to_string()),
        tool: Match::Exact(tool_id.to_string()),
        effect: None,
        tool_def_hash: None,
        decision: Decision::Deny,
    });
}

fn discover_all_mcp_tools(
    configs: &[ExternalMcpServerConfig],
) -> Vec<(ExternalMcpServerConfig, DiscoveredMcpTool)> {
    if configs.is_empty() {
        return Vec::new();
    }
    let per_server: Vec<Vec<(ExternalMcpServerConfig, DiscoveredMcpTool)>> = std::thread::scope(|s| {
        let handles: Vec<_> = configs
            .iter()
            .map(|cfg| {
                s.spawn(move || {
                    discover_mcp_tools(cfg)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|t| (cfg.clone(), t))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut ordered: BTreeMap<String, (ExternalMcpServerConfig, DiscoveredMcpTool)> = BTreeMap::new();
    for (cfg, tool) in per_server.into_iter().flatten() {
        ordered.entry(tool.namespaced_name.clone()).or_insert((cfg, tool));
    }
    ordered.into_values().collect()
}

/// Register `lean_verify`, `external_cas_eval`, and configured `mcp_ext__*` tools on `research/1`
/// and `solve/1` CLI/MCP routers without mutating frozen `ToolProfile` definitions or `policy.version`.
pub(crate) fn register_extended_cli_tools(
    registry: &mut Registry,
    policy: &mut Policy,
    env: &Arc<ResearchEnv>,
    profile_name: &str,
) {
    if profile_name != PROFILE_RESEARCH_V1 && profile_name != PROFILE_SOLVE_V1 {
        return;
    }
    let is_solve = profile_name == PROFILE_SOLVE_V1;
    let mut added_ids: Vec<String> = Vec::new();

    let lean_def = lean_verify_def();
    if registry.get(&lean_def.id).is_none() {
        let env_c = Arc::clone(env);
        let id = lean_def.id.clone();
        let handler: Arc<dyn ToolHandler> =
            Arc::new(move |ctx: &CallCtx<'_>, args: &Value| run_lean_verify(&env_c, ctx.session, args));
        registry.register(lean_def, handler);
        added_ids.push(id);
    }

    let cas_def = external_cas_eval_def();
    if registry.get(&cas_def.id).is_none() {
        let env_c = Arc::clone(env);
        let id = cas_def.id.clone();
        let handler: Arc<dyn ToolHandler> =
            Arc::new(move |ctx: &CallCtx<'_>, args: &Value| run_external_cas_eval(&env_c, ctx.session, args));
        registry.register(cas_def, handler);
        added_ids.push(id);
    }

    let configs = load_mcp_configs_readonly(&env.data_dir);
    for (cfg, tool) in discover_all_mcp_tools(&configs) {
        if registry.get(&tool.namespaced_name).is_some() {
            continue;
        }
        let description = if tool.description.trim().is_empty() {
            format!("External MCP tool `{}` on server `{}`.", tool.name, tool.server_id)
        } else {
            format!("[MCP:{}] {}", tool.server_id, tool.description)
        };
        let def = ToolDef {
            id: tool.namespaced_name.clone(),
            description,
            input_schema: tool.input_schema,
            effect: EffectClass::ExecuteCode,
            approval_scope: ApprovalScope::Once,
        };
        let remote_name = tool.name;
        let handler: Arc<dyn ToolHandler> =
            Arc::new(move |_ctx: &CallCtx<'_>, args: &Value| call_external_mcp_tool(&cfg, &remote_name, args));
        registry.register(def, handler);
        added_ids.push(tool.namespaced_name);
    }

    if is_solve {
        for id in &added_ids {
            append_solve_ext_policy_rules(policy, id);
        }
    }
}
