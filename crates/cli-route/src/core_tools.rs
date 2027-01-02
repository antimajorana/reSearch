//! The tool set `core.exe` serves, in one place.
//!
//! `core.exe` registers its tools with [`register_core_tools`]; the supervisor computes
//! the list it expects the vendor CLI to offer with [`core_tool_set`], which runs the same
//! registration with stub handlers. So the `system/init` check compares against exactly
//! the registry `core.exe` will serve for the same research setting.

use policy::{Decision, EffectClass, Match, Policy, Rule};
use research_tools::policy_preset::SOLVE_VERIFIER_CALLER;
use research_tools::solve_defs;
use research_tools::solve_verifier_core::{
    report_verdict_tool_def, REPORT_VERDICT, VERIFIER_MCP_TOOL_IDS, VERIFIER_REGISTRY_TOOL_IDS,
};
use research_tools::tool_profile::{
    lookup as lookup_profile, register_profile, solve_v1, ProfileHostTools, SolveCheckHost,
    PROFILE_RESEARCH_V1, PROFILE_SOLVE_V1,
};
use research_tools::ResearchEnv;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use tools::{builtin, CallCtx, Registry, ToolDef, ToolHandler, WorkerEpoch};

/// Environment variable naming the frozen tool profile served by `core.exe` (`00-overview.md` 2.2, F1).
pub const CORE_TOOL_PROFILE_ENV: &str = "CORE_TOOL_PROFILE";
/// Optional Solve role specialization alongside `CORE_TOOL_PROFILE=solve/1`.
pub const CORE_SOLVE_ROLE_ENV: &str = "CORE_SOLVE_ROLE";
/// Role value activating the host-scoped Solve verifier tool surface over MCP.
pub const CORE_SOLVE_ROLE_VERIFIER: &str = "verifier";
/// Optional guided `Work together` action enforced server-side by `core`.
pub const CORE_GUIDED_ACTION_ENV: &str = "CORE_GUIDED_ACTION";

/// Host bindings for `CORE_TOOL_PROFILE=solve/1` + `CORE_SOLVE_ROLE=verifier`.
pub struct SolveVerifierHost {
    pub check_epoch: Arc<dyn WorkerEpoch>,
    pub check_handler: Option<Arc<dyn ToolHandler>>,
    pub ledger_query_handler: Option<Arc<dyn ToolHandler>>,
    pub report_verdict_handler: Option<Arc<dyn ToolHandler>>,
}

impl SolveVerifierHost {
    pub fn new(check_epoch: Arc<dyn WorkerEpoch>) -> Self {
        Self {
            check_epoch,
            check_handler: None,
            ledger_query_handler: None,
            report_verdict_handler: None,
        }
    }
}

/// True iff `core_env` explicitly selects both `CORE_TOOL_PROFILE=solve/1` and `CORE_SOLVE_ROLE=verifier`.
pub fn is_solve_verifier_role(core_env: &BTreeMap<String, String>) -> bool {
    let profile_is_solve = core_env
        .get(CORE_TOOL_PROFILE_ENV)
        .map(String::as_str)
        .map(str::trim)
        == Some(PROFILE_SOLVE_V1);
    let role_is_verifier = core_env
        .get(CORE_SOLVE_ROLE_ENV)
        .map(String::as_str)
        .map(str::trim)
        .is_some_and(|r| r.eq_ignore_ascii_case(CORE_SOLVE_ROLE_VERIFIER));
    profile_is_solve && role_is_verifier
}

/// Register strictly the 7 Solve verifier MCP tools (`VERIFIER_MCP_TOOL_IDS`) and return
/// the Solve policy augmented to permit `report_verdict` exclusively for `SOLVE_VERIFIER_CALLER`.
pub fn register_solve_verifier_tools(
    registry: &mut Registry,
    sympy_epoch: Arc<dyn WorkerEpoch>,
    sympy_handler: Arc<dyn ToolHandler>,
    env: Arc<ResearchEnv>,
    verifier_host: Option<SolveVerifierHost>,
) -> Result<Policy, String> {
    let profile = solve_v1();
    let vhost = verifier_host.unwrap_or_else(|| SolveVerifierHost::new(Arc::new(NoWorker)));
    let check_epoch = vhost.check_epoch;
    let check_handler = vhost
        .check_handler
        .unwrap_or_else(solve_defs::check_run_stub_handler);
    let ledger_query_override = vhost.ledger_query_handler;
    let report_verdict_handler = vhost.report_verdict_handler.unwrap_or_else(|| {
        Arc::new(|_: &CallCtx<'_>, _: &Value| {
            Err("report_verdict host handler is not configured".to_string())
        })
    });

    // Build a temporary `solve/1` registry using stub worker bindings so canonical `ToolDef`s
    // and stateless/read handlers (`expr_show`, `read_paper_lines`, `search_paper_passages`,
    // `ledger_query`) come from the single frozen profile definition without touching golden tables.
    let stub: Arc<dyn ToolHandler> =
        Arc::new(|_: &CallCtx<'_>, _: &Value| Err("solver worker unavailable in verifier".into()));
    let mut full = Registry::new();
    let mut policy = register_profile(
        &profile,
        &mut full,
        env,
        ProfileHostTools {
            sympy_epoch: Arc::new(NoWorker),
            sympy_handler: stub,
            session_title_handler: None,
            solve_check: None,
        },
    )?;

    registry.register_worker_session(builtin::sympy_eval_def(), sympy_epoch, sympy_handler);
    registry.register_worker_session(solve_defs::check_run_def(), check_epoch, check_handler);
    for &id in VERIFIER_REGISTRY_TOOL_IDS {
        if id == "sympy_eval" || id == solve_defs::CHECK_RUN {
            continue;
        }
        let (def, default_handler) = full
            .get(id)
            .ok_or_else(|| format!("solve/1 profile missing verifier tool `{id}`"))?;
        let handler = if id == "ledger_query" {
            ledger_query_override
                .clone()
                .unwrap_or_else(|| Arc::clone(default_handler))
        } else {
            Arc::clone(default_handler)
        };
        registry.register(def.clone(), handler);
    }
    registry.register(report_verdict_tool_def(), report_verdict_handler);

    let defs = registry.defs();
    let registered_ids: Vec<&str> = defs.iter().map(|d| d.id.as_str()).collect();
    let mut expected_ids: Vec<&str> = VERIFIER_MCP_TOOL_IDS.to_vec();
    expected_ids.sort_unstable();
    if registered_ids != expected_ids {
        return Err(format!(
            "verifier registry mismatch: expected {expected_ids:?}, got {registered_ids:?}"
        ));
    }

    policy.rules.push(Rule {
        id: "verifier-solve-report_verdict-allow".to_string(),
        caller: Match::Exact(SOLVE_VERIFIER_CALLER.to_string()),
        tool: Match::Exact(REPORT_VERDICT.to_string()),
        effect: Some(EffectClass::ObserveLocal),
        tool_def_hash: None,
        decision: Decision::Allow,
    });
    Ok(policy)
}

/// What `core.exe` serves under `CORE_TOOL_PROFILE=solve/1` + `CORE_SOLVE_ROLE=verifier`.
pub fn core_verifier_tool_set(env: Arc<ResearchEnv>) -> Result<CoreToolSet, String> {
    let mut registry = Registry::new();
    let stub: Arc<dyn ToolHandler> =
        Arc::new(|_: &CallCtx<'_>, _: &Value| Err("tool is served by core.exe, not here".into()));
    let policy = register_solve_verifier_tools(&mut registry, Arc::new(NoWorker), stub, env, None)?;
    Ok(CoreToolSet {
        defs: registry.defs().into_iter().cloned().collect(),
        policy_version: policy.version,
    })
}

fn cli_title_handler() -> Arc<dyn ToolHandler> {
    Arc::new(|ctx: &CallCtx<'_>, input: &Value| {
        let ledger = ctx.ledger.lock().map_err(|_| "ledger lock poisoned")?;
        record_cli_title(&ledger, ctx.session, input)
    })
}

#[path = "core_tools_ext.rs"]
mod core_tools_ext;

/// Register the tools for `profile_name` plus MCP `set_session_title`, with optional Solve check
/// host bindings, returning the profile's policy. Fails closed if `profile_name` is unbuilt or unknown.
pub fn register_core_tools_for_profile_with_solve(
    registry: &mut Registry,
    sympy_epoch: Arc<dyn WorkerEpoch>,
    sympy_handler: Arc<dyn ToolHandler>,
    env: Arc<ResearchEnv>,
    profile_name: &str,
    solve_check: Option<SolveCheckHost>,
) -> Result<Policy, String> {
    let profile = lookup_profile(profile_name).map_err(|e| e.to_string())?;
    let mut policy = register_profile(
        &profile,
        registry,
        Arc::clone(&env),
        ProfileHostTools {
            sympy_epoch,
            sympy_handler,
            session_title_handler: Some(cli_title_handler()),
            solve_check,
        },
    )?;
    core_tools_ext::register_extended_cli_tools(registry, &mut policy, &env, profile_name);
    Ok(policy)
}

/// Register the tools for `profile_name` plus MCP `set_session_title`, returning the profile's
/// policy. Fails closed if `profile_name` is unbuilt or unknown.
pub fn register_core_tools_for_profile(
    registry: &mut Registry,
    sympy_epoch: Arc<dyn WorkerEpoch>,
    sympy_handler: Arc<dyn ToolHandler>,
    env: Arc<ResearchEnv>,
    profile_name: &str,
) -> Result<Policy, String> {
    register_core_tools_for_profile_with_solve(
        registry,
        sympy_epoch,
        sympy_handler,
        env,
        profile_name,
        None,
    )
}

/// Register `sympy_eval` (with the caller's worker), `ledger_note`, and, when `research`
/// is given, the `research/1` profile tools; return the matching policy (`v0.4-research` with
/// research tools, the built-in `v0.2` otherwise).
pub fn register_core_tools(
    registry: &mut Registry,
    sympy_epoch: Arc<dyn WorkerEpoch>,
    sympy_handler: Arc<dyn ToolHandler>,
    research: Option<Arc<ResearchEnv>>,
) -> Policy {
    match research {
        Some(env) => register_core_tools_for_profile(
            registry,
            sympy_epoch,
            sympy_handler,
            env,
            PROFILE_RESEARCH_V1,
        )
        .unwrap_or_else(|e| panic!("built-in profile `{PROFILE_RESEARCH_V1}` failed to register: {e}")),
        None => {
            registry.register_worker_session(builtin::sympy_eval_def(), sympy_epoch, sympy_handler);
            registry.register(builtin::ledger_note_def(), builtin::ledger_note_handler());
            builtin::default_policy()
        }
    }
}

fn record_cli_title(ledger: &ledger::Ledger, session: &str, input: &Value) -> Result<Value, String> {
    let events = ledger.read_session(session).map_err(|e| e.to_string())?;
    let turn = events.iter().rev().find(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"));
    if !turn.is_some_and(|e| e.payload["allow_model_title"] == true)
        || events.iter().any(|e| e.kind == builtin::SESSION_TITLE_EVENT) {
        return Ok(serde_json::json!({"recorded":false,"reason":"The session title is already fixed."}));
    }
    let title = builtin::normalize_session_title(input)?;
    let head = &events.last().ok_or("Start the session first.")?.event_hash;
    let receipt = ledger.append_at_head(session, builtin::SESSION_TITLE_EVENT, tools::EVENT_SCHEMA_VERSION,
        &serde_json::json!({"title":title}), head).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"recorded":true,"seq":receipt.seq,"title":title}))
}

/// Tool definitions and policy version `core.exe` will serve.
#[derive(Debug, Clone)]
pub struct CoreToolSet {
    pub defs: Vec<ToolDef>,
    pub policy_version: String,
}

struct NoWorker;

impl WorkerEpoch for NoWorker {
    fn live_epoch(&self) -> Option<u64> {
        None
    }

    fn is_contained(&self) -> bool {
        false
    }
}

/// What `core.exe` serves for a named tool profile (definitions in id order).
pub fn core_tool_set_for_profile(
    env: Arc<ResearchEnv>,
    profile_name: &str,
) -> Result<CoreToolSet, String> {
    let mut registry = Registry::new();
    let stub: Arc<dyn ToolHandler> =
        Arc::new(|_: &CallCtx<'_>, _: &Value| Err("tool is served by core.exe, not here".to_string()));
    let policy = register_core_tools_for_profile(&mut registry, Arc::new(NoWorker), stub, env, profile_name)?;
    Ok(CoreToolSet { defs: registry.defs().into_iter().cloned().collect(), policy_version: policy.version })
}

/// What `core.exe` serves with or without research tools (definitions in id order).
pub fn core_tool_set(research: Option<Arc<ResearchEnv>>) -> CoreToolSet {
    let mut registry = Registry::new();
    let stub: Arc<dyn ToolHandler> =
        Arc::new(|_: &CallCtx<'_>, _: &Value| Err("tool is served by core.exe, not here".to_string()));
    let policy = register_core_tools(&mut registry, Arc::new(NoWorker), stub, research);
    CoreToolSet { defs: registry.defs().into_iter().cloned().collect(), policy_version: policy.version }
}

/// Ids of the tools `core.exe` serves for a launch environment:
/// - If `CORE_TOOL_PROFILE` is set and non-empty, resolves via [`core_tool_set_for_profile`]
///   (tolerating `NoWorker` cleanly during tool-ID enumeration); falls back fail-closed to the
///   minimal built-in pair (`ledger_note`, `sympy_eval`) without panicking on unknown/unbuilt
///   profiles so it never widens permissions.
/// - Otherwise honours legacy `CORE_ENABLE_RESEARCH_TOOLS=1`, else the built-in pair.
///
/// Used where a tool config must name the tools (Antigravity's `enabledTools`).
pub fn core_tool_ids_for(core_env: &std::collections::BTreeMap<String, String>) -> Vec<String> {
    let data_dir = core_env
        .get("CORE_DATA_DIR")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("re-search-no-mcp-dir"));
    if is_solve_verifier_role(core_env) {
        let env = Arc::new(ResearchEnv::new(data_dir));
        return match core_verifier_tool_set(env) {
            Ok(set) => set.defs.into_iter().map(|d| d.id).collect(),
            Err(_) => core_tool_set(None).defs.into_iter().map(|d| d.id).collect(),
        };
    }
    if let Some(profile_name) = core_env
        .get(CORE_TOOL_PROFILE_ENV)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let env = Arc::new(ResearchEnv::new(data_dir));
        return match core_tool_set_for_profile(env, profile_name) {
            Ok(set) => set.defs.into_iter().map(|d| d.id).collect(),
            Err(_) => core_tool_set(None).defs.into_iter().map(|d| d.id).collect(),
        };
    }
    let research = core_env.get("CORE_ENABLE_RESEARCH_TOOLS").is_some_and(|v| v == "1");
    let env = research.then(|| Arc::new(ResearchEnv::new(data_dir)));
    core_tool_set(env).defs.into_iter().map(|d| d.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn cli_can_title_an_eligible_session_once() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = ledger::Ledger::open(dir.path()).unwrap();
        let args = serde_json::json!({"title":"  Boundary   conditions "});
        let id = "s-title";
        ledger.append(id, "session.start", 1, &serde_json::json!({})).unwrap();
        assert_eq!(record_cli_title(&ledger, id, &args).unwrap()["recorded"], false);
        ledger.append(id, "session.resume", 1, &serde_json::json!({"allow_model_title":true})).unwrap();
        assert!(record_cli_title(&ledger, id, &serde_json::json!({"title":"  "})).is_err());
        assert_eq!(record_cli_title(&ledger, id, &args).unwrap()["title"], "Boundary conditions");
        assert_eq!(record_cli_title(&ledger, id, &args).unwrap()["recorded"], false);
        assert_eq!(ledger.read_verified_session(id).unwrap().1.iter().filter(|e| e.kind == builtin::SESSION_TITLE_EVENT).count(), 1);
    }

    #[test]
    fn builtin_set_matches_the_v0_definitions() {
        let set = core_tool_set(None);
        let ids: Vec<&str> = set.defs.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["ledger_note", "sympy_eval"]);
        assert_eq!(set.policy_version, builtin::POLICY_VERSION);
    }

    #[test]
    fn research_set_adds_the_research_tools_and_policy() {
        let set = core_tool_set(Some(Arc::new(ResearchEnv::new(std::env::temp_dir().join("re-search-no-mcp-dir")))));
        let ids: Vec<&str> = set.defs.iter().map(|d| d.id.as_str()).collect();
        for id in ["sympy_eval", "ledger_note", "fs_read", "fs_write", "arxiv_search", "literature_search", "tex_audit", "record_paper_map", "record_paper_summary", "record_paper_branch", "record_paper_conventions", "lean_verify", "external_cas_eval"] {
            assert!(ids.contains(&id), "{id} missing from {ids:?}");
        }
        assert_eq!(set.policy_version, research_tools::RESEARCH_POLICY_VERSION);
    }

    #[test]
    fn profile_set_builds_known_profiles_and_rejects_unbuilt() {
        let env = Arc::new(ResearchEnv::new(std::env::temp_dir().join("re-search-no-mcp-dir")));
        let r1 = core_tool_set_for_profile(Arc::clone(&env), PROFILE_RESEARCH_V1).unwrap();
        let i1 = core_tool_set_for_profile(
            Arc::clone(&env),
            research_tools::tool_profile::PROFILE_INVESTIGATION_V1,
        )
        .unwrap();
        assert_eq!(r1.defs.len(), i1.defs.len() + 2);
        assert!(r1.defs.iter().any(|d| d.id == "lean_verify") && r1.defs.iter().any(|d| d.id == "external_cas_eval"));
        assert!(!i1.defs.iter().any(|d| d.id == "lean_verify" || d.id == "external_cas_eval"));
        assert_eq!(r1.defs, core_tool_set(Some(Arc::clone(&env))).defs);
        let s1 = core_tool_set_for_profile(
            Arc::clone(&env),
            research_tools::tool_profile::PROFILE_SOLVE_V1,
        )
        .unwrap();
        assert_eq!(s1.defs.len(), 19);
        assert_eq!(s1.policy_version, research_tools::SOLVE_POLICY_VERSION);
        let e1 = core_tool_set_for_profile(
            Arc::clone(&env),
            research_tools::tool_profile::PROFILE_EXPLORE_V1,
        )
        .unwrap();
        assert_eq!(e1.defs.len(), 5);
        assert_eq!(e1.policy_version, research_tools::RESEARCH_POLICY_VERSION);
        let err = core_tool_set_for_profile(env, "unknown/99").unwrap_err();
        assert!(err.contains("unknown tool profile"), "{err}");
    }

    #[test]
    fn core_tool_ids_for_honors_solve_v1_profile_and_excludes_non_solve_tools() {
        let env = BTreeMap::from([(
            CORE_TOOL_PROFILE_ENV.to_string(),
            research_tools::tool_profile::PROFILE_SOLVE_V1.to_string(),
        )]);
        let ids = core_tool_ids_for(&env);
        let mut expected: Vec<String> = research_tools::tool_profile::solve_v1()
            .mcp_defs()
            .into_iter()
            .map(|d| d.id)
            .collect();
        expected.push("external_cas_eval".to_string());
        expected.push("lean_verify".to_string());
        expected.sort();
        assert_eq!(ids.len(), 19);
        assert_eq!(ids, expected);
        assert!(ids.iter().any(|id| id == builtin::SET_SESSION_TITLE));
        for forbidden in ["doc_ingest", "ledger_append", "lean_check", "fs_write", "search_formal_library"] {
            assert!(!ids.iter().any(|id| id == forbidden), "solve/1 must exclude {forbidden}");
        }
    }

    #[test]
    fn core_tool_ids_for_falls_back_cleanly_on_invalid_or_unbuilt_profile() {
        let explore_env = BTreeMap::from([(
            CORE_TOOL_PROFILE_ENV.to_string(),
            research_tools::tool_profile::PROFILE_EXPLORE_V1.to_string(),
        )]);
        let explore_ids = core_tool_ids_for(&explore_env);
        let expected_explore: Vec<String> = research_tools::tool_profile::explore_v1()
            .mcp_defs()
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(explore_ids.len(), 5);
        assert_eq!(explore_ids, expected_explore);
        assert!(!explore_ids.iter().any(|id| id == "fs_write" || id == "sympy_eval"));

        let env = BTreeMap::from([
            (CORE_TOOL_PROFILE_ENV.to_string(), "unknown/99".to_string()),
            ("CORE_ENABLE_RESEARCH_TOOLS".to_string(), "1".to_string()),
        ]);
        let ids = core_tool_ids_for(&env);
        assert_eq!(ids, vec!["ledger_note".to_string(), "sympy_eval".to_string()]);
    }

    #[test]
    fn core_tool_ids_for_preserves_legacy_research_flag_when_profile_absent() {
        let legacy_on = BTreeMap::from([("CORE_ENABLE_RESEARCH_TOOLS".to_string(), "1".to_string())]);
        let ids_on = core_tool_ids_for(&legacy_on);
        assert!(ids_on.iter().any(|id| id == "fs_write"));
        assert!(ids_on.iter().any(|id| id == builtin::SET_SESSION_TITLE));

        let legacy_off = BTreeMap::new();
        assert_eq!(core_tool_ids_for(&legacy_off), vec!["ledger_note".to_string(), "sympy_eval".to_string()]);
    }

    #[test]
    fn verifier_role_restricts_solve_v1_to_7_verifier_tools_and_requires_solve_profile() {
        let verifier_env = BTreeMap::from([
            (CORE_TOOL_PROFILE_ENV.to_string(), PROFILE_SOLVE_V1.to_string()),
            (CORE_SOLVE_ROLE_ENV.to_string(), CORE_SOLVE_ROLE_VERIFIER.to_string()),
        ]);
        let ids = core_tool_ids_for(&verifier_env);
        assert_eq!(ids.len(), 7, "expected exact 7 verifier tools: {ids:?}");
        for req in VERIFIER_MCP_TOOL_IDS {
            assert!(ids.iter().any(|id| id == req), "missing verifier tool `{req}` in {ids:?}");
        }
        for forbidden in [
            "step_record",
            "solve_finish",
            "ledger_supersede",
            builtin::SET_SESSION_TITLE,
            "fs_read",
            "fs_write",
            "arxiv_search",
            "literature_search",
        ] {
            assert!(!ids.iter().any(|id| id == forbidden), "verifier must exclude `{forbidden}`");
        }

        // Setting CORE_SOLVE_ROLE=verifier without CORE_TOOL_PROFILE=solve/1 must fail closed.
        let stray_role_env = BTreeMap::from([(
            CORE_SOLVE_ROLE_ENV.to_string(),
            CORE_SOLVE_ROLE_VERIFIER.to_string(),
        )]);
        assert!(!is_solve_verifier_role(&stray_role_env));
        assert_eq!(
            core_tool_ids_for(&stray_role_env),
            vec!["ledger_note".to_string(), "sympy_eval".to_string()]
        );

        let mut reg = Registry::new();
        let env = Arc::new(ResearchEnv::new(std::env::temp_dir()));
        let stub: Arc<dyn ToolHandler> = Arc::new(|_: &CallCtx<'_>, _: &Value| Ok(serde_json::json!({})));
        let policy = register_solve_verifier_tools(&mut reg, Arc::new(NoWorker), stub, env, None).unwrap();
        let report_hash = reg.get(REPORT_VERDICT).unwrap().0.def_hash();
        let allow_req = policy::Request {
            schema_version: policy::SCHEMA_VERSION,
            caller: SOLVE_VERIFIER_CALLER.to_string(),
            tool_id: REPORT_VERDICT.to_string(),
            tool_def_hash: report_hash.clone(),
            effect: EffectClass::ObserveLocal,
            canonical_args: "{}".into(),
            policy_version: policy.version.clone(),
        };
        assert_eq!(policy::evaluate(&policy, &allow_req).decision, Decision::Allow);

        for other in ["solver:solve", research_tools::policy_preset::SOLVE_CHECK_CALLER] {
            let deny_req = policy::Request {
                caller: other.to_string(),
                ..allow_req.clone()
            };
            assert_eq!(policy::evaluate(&policy, &deny_req).decision, Decision::Deny);
        }
        let step_req = policy::Request {
            tool_id: solve_defs::STEP_RECORD.to_string(),
            tool_def_hash: "0".repeat(64),
            ..allow_req
        };
        assert_eq!(policy::evaluate(&policy, &step_req).decision, Decision::Deny);
    }
}
