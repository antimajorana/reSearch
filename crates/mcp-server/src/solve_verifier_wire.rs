//! Solve Verifier (`CORE_TOOL_PROFILE=solve/1` + `CORE_SOLVE_ROLE=verifier`) MCP router
//! wiring (`#22`): isolated `<sid>-vrf` Python worker, closure-clamped `ledger_query` and
//! `check_run`, host-validated `report_verdict`, and zero solver mutation tools.

use crate::solve_wire::check_sandbox_id;
use cli_route::core_tools::{register_solve_verifier_tools, SolveVerifierHost};
use ledger::{sha256_hex, Ledger};
use research_tools::proof_closure::closure_entries;
use research_tools::solve_checks::{check_run_handler, CheckProcessRunner};
use research_tools::solve_defs::CHECK_RUN;
use research_tools::solve_exprs::stage_exprs_in;
use research_tools::solve_model::{compute_review_independence, RoleModel};
use research_tools::solve_state::SolveState;
use research_tools::solve_verifier_core::{
    clamp_ledger_query_output, effective_solver_role, entry_digest, persist_solve_verdicts,
    validate_report_verdict, validate_target_batch, REPORT_VERDICT,
};
use research_tools::tool_profile::PROFILE_SOLVE_V1;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tools::{
    Approver, CallCtx, CallOutcome, Registry, Router, ToolHandler, WorkerEpoch,
};
#[cfg(windows)]
use worker::{appcontainer::AppContainerSandbox, sandbox::Sandbox};
#[cfg(unix)]
use worker::unix_sandbox::build_default_unix_sandbox;
#[cfg(any(windows, unix))]
use worker::WorkerConfig;
use worker::Worker;

/// Env var carrying target step IDs (JSON array or comma-separated) for MCP Solve verifier runs.
pub const CORE_VERIFIER_TARGETS_ENV: &str = "CORE_VERIFIER_TARGETS";
/// Env var carrying the host batch ID for `proof.verification` correlation.
pub const CORE_VERIFIER_BATCH_ID_ENV: &str = "CORE_VERIFIER_BATCH_ID";
/// Env var naming the Verifier provider (`claude-cli`, `antigravity`, ...).
pub const CORE_VERIFIER_PROVIDER_ENV: &str = "CORE_VERIFIER_PROVIDER";
/// Env var naming the Verifier model ID.
pub const CORE_VERIFIER_MODEL_ENV: &str = "CORE_VERIFIER_MODEL";
/// Optional env var naming a blob/trace identifier for `proof.verification.raw_blob`.
pub const CORE_VERIFIER_RAW_BLOB_ENV: &str = "CORE_VERIFIER_RAW_BLOB";
/// Optional env overrides for the isolated `<sid>-vrf` scratch/pycache directories.
pub const CORE_VERIFIER_SCRATCH_ENV: &str = "CORE_VERIFIER_SCRATCH";
pub const CORE_VERIFIER_PYCACHE_ENV: &str = "CORE_VERIFIER_PYCACHE";

/// Distinct AppContainer sandbox session id (`1..=43` lowercase ASCII `[a-z0-9._-]`)
/// for the isolated Solve verifier worker — distinct from both solver `<sid>` and check `<sid>-chk`.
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

/// Parse `CORE_VERIFIER_TARGETS` (JSON array or comma-separated list of 1..=5 step IDs).
pub fn parse_verifier_targets(raw: Option<&str>) -> Result<Vec<String>, String> {
    let raw = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("CORE_VERIFIER_TARGETS must be set when CORE_SOLVE_ROLE=verifier")?;
    let ids = if raw.starts_with('[') {
        serde_json::from_str::<Vec<String>>(raw)
            .map_err(|e| format!("invalid CORE_VERIFIER_TARGETS JSON array: {e}"))?
    } else {
        raw.split(',').map(|s| s.trim().to_string()).collect()
    };
    validate_target_batch(&ids)
}

#[cfg(any(windows, unix))]
pub fn build_verifier_worker(
    data_dir: &Path,
    session: &str,
    python: &str,
    script: &str,
    verifier_scratch: Option<String>,
    verifier_pycache: Option<String>,
) -> Result<Option<Worker>, String> {
    let vrf_sid = verifier_sandbox_id(session);
    let sdir = data_dir.join("sessions").join(&vrf_sid);
    let scratch = verifier_scratch
        .map(PathBuf::from)
        .filter(|p| p.starts_with(&sdir))
        .unwrap_or_else(|| sdir.join("scratch"));
    let pycache = verifier_pycache
        .map(PathBuf::from)
        .filter(|p| p.starts_with(&sdir))
        .unwrap_or_else(|| sdir.join("pycache"));
    #[cfg(windows)]
    let sandbox: Box<dyn Sandbox> = Box::new(
        AppContainerSandbox::new(
            data_dir.to_path_buf(),
            &vrf_sid,
            PathBuf::from(python),
            PathBuf::from(script),
            scratch.clone(),
            pycache.clone(),
        )
        .map_err(|e| format!("AppContainer verifier sandbox setup failed: {e}"))?,
    );
    #[cfg(unix)]
    let sandbox = build_default_unix_sandbox(scratch.clone(), pycache.clone());
    Ok(Some(Worker::new(
        WorkerConfig {
            python: PathBuf::from(python),
            script: PathBuf::from(script),
            scratch,
            pycache,
            startup_timeout: Duration::from_secs(90),
            job_memory_limit_bytes: None,
        },
        sandbox,
    )))
}

#[cfg(not(any(windows, unix)))]
pub fn build_verifier_worker(
    _data_dir: &Path,
    _session: &str,
    _python: &str,
    _script: &str,
    _verifier_scratch: Option<String>,
    _verifier_pycache: Option<String>,
) -> Result<Option<Worker>, String> {
    Ok(None)
}

/// Build the Verifier's `sympy_eval` handler: stages portable ledger handles into `expr(name)`
/// from a separate isolated worker process without exposing solver Python state.
pub fn verifier_sympy_handler(
    worker: Arc<Mutex<Option<Worker>>>,
    data_dir: PathBuf,
    timeout: Duration,
) -> Arc<dyn ToolHandler> {
    Arc::new(move |ctx: &CallCtx<'_>, args: &Value| {
        let code = args["code"].as_str().ok_or("`code` must be a string")?;
        let staged = {
            let l = Ledger::open(&data_dir).map_err(|e| e.to_string())?;
            stage_exprs_in(&l, ctx.session)?
        };
        let exprs_arg = (!staged.is_empty()).then_some(&staged);
        let started = Instant::now();
        let mut guard = worker.lock().map_err(|_| "verifier worker lock poisoned".to_string())?;
        let w = guard
            .as_mut()
            .ok_or("no isolated verifier compute worker is configured for this session")?;
        let (mut result, ran_epoch) = w
            .evaluate_with_exprs(code, exprs_arg, timeout, ctx.required_epoch)
            .map_err(|e| e.to_string())?;
        let wall_ms = started.elapsed().as_millis() as u64;
        ctx.record_worker_execution(ran_epoch, w.last_request_id());
        if let Some(hello) = w.hello() {
            ctx.record_worker_environment(hello);
        }
        if let Some(obj) = result.as_object_mut() {
            obj.entry("code_sha256".to_string())
                .or_insert_with(|| json!(sha256_hex(code.as_bytes())));
            obj.entry("wall_ms".to_string()).or_insert_with(|| json!(wall_ms));
            obj.insert("process".to_string(), json!("verifier"));
        }
        Ok(result)
    })
}

/// Assemble the closure-scoped Solve Verifier MCP `Router` exposing strictly the 7
/// `VERIFIER_MCP_TOOL_IDS`, clamping `ledger_query`/`check_run` to the target closure,
/// and validating/persisting `report_verdict` server-side before returning tool success.
#[allow(clippy::too_many_arguments)]
pub fn build_solve_verifier_router_with_bindings(
    env: Arc<ResearchEnv>,
    ledger: Ledger,
    session: &str,
    targets: &[String],
    batch_id: &str,
    verifier_role: RoleModel,
    raw_blob: &str,
    sympy_epoch: Arc<dyn WorkerEpoch>,
    sympy_handler: Arc<dyn ToolHandler>,
    check_epoch: Arc<dyn WorkerEpoch>,
    check_runner: Arc<dyn CheckProcessRunner>,
    approver: Arc<dyn Approver>,
) -> Result<Router, String> {
    if verifier_role.model.trim().is_empty() || verifier_role.provider.trim().is_empty() {
        return Err("verifier provider and model must not be empty".into());
    }
    let targets = validate_target_batch(targets)?;
    let events = ledger.read_session(session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let setup = state
        .setup
        .as_ref()
        .ok_or("cannot start Solve verifier before `solve.setup` is recorded")?;

    let mut initial_shas: BTreeMap<String, String> = BTreeMap::new();
    for tid in &targets {
        let entry = state
            .entry(tid)
            .ok_or_else(|| format!("target step `{tid}` not found in session `{session}`"))?;
        if entry.superseded_by.is_some() {
            return Err(format!(
                "target step `{tid}` is superseded; review its replacement instead"
            ));
        }
        initial_shas.insert(tid.clone(), entry_digest(entry));
    }

    let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
    let closure_list = closure_entries(&state.entries, &target_refs);
    let closure_ids: Arc<BTreeSet<String>> = Arc::new(
        closure_list
            .iter()
            .map(|e| e.entry_id.clone())
            .collect(),
    );
    let effective_solver = effective_solver_role(setup, &events);
    let independence = compute_review_independence(&effective_solver, &verifier_role);

    let mut proof_reg = Registry::new();
    research_tools::proof_dag::register(&mut proof_reg);
    let (_, raw_ledger_query) = proof_reg
        .get("ledger_query")
        .ok_or("proof_dag failed to register ledger_query")?;
    let base_ledger_query = Arc::clone(raw_ledger_query);
    let closure_for_query = Arc::clone(&closure_ids);
    let ledger_query_handler: Arc<dyn ToolHandler> = Arc::new(move |ctx: &CallCtx<'_>, args: &Value| {
        if let Some(eid) = args
            .get("entry_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !closure_for_query.contains(eid) {
                return Err(format!(
                    "ledger_query refused: step `{eid}` is outside the target review closure"
                ));
            }
        }
        let mut val = base_ledger_query.call(ctx, args)?;
        clamp_ledger_query_output(&mut val, &closure_for_query);
        Ok(val)
    });

    let base_check = check_run_handler(Arc::clone(&env), check_runner);
    let closure_for_check = Arc::clone(&closure_ids);
    let check_handler: Arc<dyn ToolHandler> = Arc::new(move |ctx: &CallCtx<'_>, args: &Value| {
        if let Some(eid) = args
            .get("entry_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !closure_for_check.contains(eid) {
                return Err(format!(
                    "{CHECK_RUN} refused: step `{eid}` is outside the target review closure"
                ));
            }
        }
        base_check.call(ctx, args)
    });

    let batch_id_owned = batch_id.to_string();
    let raw_blob_owned = raw_blob.to_string();
    let submitted = Arc::new(Mutex::new(false));
    let report_handler: Arc<dyn ToolHandler> = Arc::new(move |ctx: &CallCtx<'_>, args: &Value| {
        let mut sub_guard = submitted
            .lock()
            .map_err(|_| "verdict submission lock poisoned".to_string())?;
        if *sub_guard {
            return Ok(json!({
                "ok": true,
                "already_submitted": true,
                "batch_id": batch_id_owned,
            }));
        }
        let fresh_events = {
            let guard = ctx
                .ledger
                .lock()
                .map_err(|_| "ledger lock poisoned".to_string())?;
            guard
                .read_session(ctx.session)
                .map_err(|e| format!("cannot re-read session `{}`: {e}", ctx.session))?
        };
        let fresh_state = SolveState::from_events(&fresh_events);
        let validated = validate_report_verdict(&fresh_state, &targets, &initial_shas, args)?;
        let guard = ctx
            .ledger
            .lock()
            .map_err(|_| "ledger lock poisoned".to_string())?;
        let persisted = persist_solve_verdicts(
            &guard,
            ctx.session,
            &fresh_state,
            &validated,
            independence,
            &verifier_role,
            1,
            &raw_blob_owned,
            &batch_id_owned,
        )?;
        *sub_guard = true;
        Ok(json!({
            "ok": true,
            "recorded": true,
            "batch_id": batch_id_owned,
            "independence": independence,
            "verdicts": persisted,
        }))
    });

    let mut vhost = SolveVerifierHost::new(check_epoch);
    vhost.check_handler = Some(check_handler);
    vhost.ledger_query_handler = Some(ledger_query_handler);
    vhost.report_verdict_handler = Some(report_handler);

    let mut registry = Registry::new();
    let policy = register_solve_verifier_tools(
        &mut registry,
        sympy_epoch,
        sympy_handler,
        env,
        Some(vhost),
    )?;
    let _ = REPORT_VERDICT;
    let _ = CallOutcome::Ok(Value::Null);
    Ok(Router::new(registry, policy, ledger, session, approver).with_tool_profile(PROFILE_SOLVE_V1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approver::DenyAll;
    use research_tools::policy_preset::SOLVE_VERIFIER_CALLER;
    use research_tools::solve_checks::{CheckExecError, CheckExecResult};
    use research_tools::solve_model::{event_kinds, ReviewIndependence};
    use research_tools::solve_verifier_core::VERIFIER_MCP_TOOL_IDS;
    use tools::WorkerEpoch;

    struct DummyEpoch;
    impl WorkerEpoch for DummyEpoch {
        fn live_epoch(&self) -> Option<u64> {
            None
        }
        fn is_contained(&self) -> bool {
            false
        }
    }

    struct UnusedCheck;
    impl CheckProcessRunner for UnusedCheck {
        fn run_check(
            &self,
            _name: &str,
            _handles: &BTreeMap<String, String>,
            _params: &Value,
            _timeout: Duration,
            _required_epoch: Option<u64>,
        ) -> Result<CheckExecResult, CheckExecError> {
            Err(CheckExecError::Worker("unused".into()))
        }
    }

    #[test]
    fn verifier_sandbox_id_differs_from_solver_and_check_within_bounds() {
        for sid in ["s-1", "solve_demo.2", &"a".repeat(43), &"z".repeat(60)] {
            let vrf = verifier_sandbox_id(sid);
            let chk = check_sandbox_id(sid);
            assert_ne!(vrf, sid.to_ascii_lowercase());
            assert_ne!(vrf, chk);
            assert!(!vrf.is_empty() && vrf.len() <= 43, "invalid len for {vrf}");
            assert!(
                vrf.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
                }),
                "invalid chars in {vrf}"
            );
        }
    }

    #[test]
    fn router_exposes_7_tools_clamps_closure_and_persists_validated_verdict() {
        let dir = std::env::temp_dir().join(format!("solve_vrf_wire_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ledger = Ledger::open(&dir).unwrap();
        let sid = "s-vrf-wire";
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_SETUP,
                1,
                &json!({
                    "revision": 1,
                    "statement": "Show x = 1",
                    "task_kind": "calculate",
                    "target": { "description": "x = 1", "form": "closed_form" },
                    "done": [],
                    "math_sha256": "m1",
                    "roles": {
                        "solver": { "provider": "claude-cli", "model": "claude-sonnet-4-6" },
                        "verifier": { "provider": "antigravity", "model": "gemini-3.8-flash-medium" }
                    },
                    "budgets": {
                        "max_model_calls": 60,
                        "max_wall_minutes": 30,
                        "max_model_calls_per_leg": 48,
                        "max_review_loops": 6,
                        "max_gate_bounces": 3
                    },
                    "review": "prose_only",
                    "tool_profile": "solve/1"
                }),
            )
            .unwrap();
        ledger
            .append_with_hash(
                sid,
                event_kinds::PROOF_ENTRY,
                1,
                &json!({
                    "entry_id": "e-1",
                    "entry_type": "derivation",
                    "summary": "Derive target",
                    "details": "Detailed proof",
                    "depends_on": []
                }),
            )
            .unwrap();
        ledger
            .append_with_hash(
                sid,
                event_kinds::PROOF_ENTRY,
                1,
                &json!({
                    "entry_id": "e-2",
                    "entry_type": "derivation",
                    "summary": "Unrelated step",
                    "details": "Should be hidden",
                    "depends_on": []
                }),
            )
            .unwrap();

        let env = Arc::new(ResearchEnv::new(&dir));
        let sympy_handler: Arc<dyn ToolHandler> =
            Arc::new(|_: &CallCtx<'_>, _: &Value| Ok(json!({ "ok": true, "process": "verifier" })));
        let router = build_solve_verifier_router_with_bindings(
            env,
            ledger,
            sid,
            &["e-1".into()],
            "rv-cli-1",
            RoleModel {
                provider: "antigravity".into(),
                model: "gemini-3.8-flash-medium".into(),
            },
            "",
            Arc::new(DummyEpoch),
            sympy_handler,
            Arc::new(DummyEpoch),
            Arc::new(UnusedCheck),
            Arc::new(DenyAll),
        )
        .unwrap();

        let ids: Vec<String> = router.registry().defs().into_iter().map(|d| d.id.clone()).collect();
        assert_eq!(ids.len(), 7);
        for req in VERIFIER_MCP_TOOL_IDS {
            assert!(ids.iter().any(|i| i == req), "missing {req}");
        }

        // Solver mutation tools must fail closed via Denied/Error.
        for forbidden in ["step_record", "solve_finish", "ledger_supersede", "set_session_title"] {
            let outcome = router.call(SOLVE_VERIFIER_CALLER, forbidden, &json!({}));
            assert!(!matches!(outcome, CallOutcome::Ok(_)), "{forbidden} succeeded unexpectedly");
        }

        // ledger_query for out-of-closure step e-2 is refused; unfiltered query is clamped to e-1.
        assert!(matches!(
            router.call(SOLVE_VERIFIER_CALLER, "ledger_query", &json!({ "entry_id": "e-2" })),
            CallOutcome::Error(_)
        ));
        let CallOutcome::Ok(qval) = router.call(SOLVE_VERIFIER_CALLER, "ledger_query", &json!({}))
        else {
            panic!("ledger_query failed");
        };
        assert_eq!(qval["closure_scoped"], true);
        let entry_ids: Vec<&str> = qval["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["entry_id"].as_str())
            .collect();
        assert_eq!(entry_ids, vec!["e-1"]);

        // report_verdict validates and records proof.verification with DifferentProvider independence.
        let CallOutcome::Ok(rv) = router.call(
            SOLVE_VERIFIER_CALLER,
            REPORT_VERDICT,
            &json!({
                "verdicts": [{
                    "entry_id": "e-1",
                    "verdict": "accepted",
                    "summary": "Independent verification passed."
                }]
            }),
        ) else {
            panic!("expected valid report_verdict");
        };
        assert_eq!(rv["recorded"], true);
        assert_eq!(rv["independence"], json!(ReviewIndependence::DifferentProvider));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
