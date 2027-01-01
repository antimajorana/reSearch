//! Desktop Solve runtime worker assembly (`solve/1`, `WorkerRole::Check` + solver `exprs_in`).

use crate::approver::UiApprover;
use crate::state::DesktopState;
use agent::SolveWorkerRuntime;
use ledger::Ledger;
use research_tools::solve_checkpoint::SolveCheckpoint;
use research_tools::solve_checks::{
    CheckExecError, CheckExecResult, CheckProcessRunner, DEFAULT_CHECK_TIMEOUT,
};
use research_tools::solve_exprs::{stage_exprs_in, CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{solve_check_host_v1, solve_gate_chain, SolveGate};
use research_tools::solve_model::{HandleRef, SolveExpr, SymbolSpec};
use research_tools::tool_profile::{
    lookup as lookup_profile, register_profile, ProfileHostTools, PROFILE_SOLVE_V1,
};
use research_tools::ResearchEnv;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tools::{CallCtx, Registry, Router, ToolHandler, WorkerEpoch};
#[cfg(windows)]
use worker::appcontainer::AppContainerSandbox;
#[cfg(any(windows, unix))]
use worker::{sandbox::Sandbox, WorkerConfig, WorkerRole};
#[cfg(not(any(windows, unix)))]
use worker::WorkerRole;
use worker::{EpochHandle, Worker};

pub(crate) const UNCONFIGURED_CHECK_WORKER_MSG: &str =
    "no contained Python check worker configured (`--python` + sandboxed Python worker: Windows AppContainer / Linux bubblewrap / macOS sandbox-exec)";

/// Whether this host supports OS-enforced Python worker containment.
pub(crate) fn host_sandbox_available() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(unix)]
    {
        worker::unix_sandbox::ContainedUnixSandbox::is_available()
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}

/// Short backend identifier describing the host's Python worker sandbox.
pub(crate) fn host_sandbox_label() -> &'static str {
    #[cfg(windows)]
    {
        "appcontainer"
    }
    #[cfg(target_os = "linux")]
    {
        if host_sandbox_available() { "linux-bwrap" } else { "unix-process-group" }
    }
    #[cfg(target_os = "macos")]
    {
        if host_sandbox_available() { "macos-seatbelt" } else { "unix-process-group" }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        "unavailable"
    }
}

struct EpochAdapter {
    epoch: Option<EpochHandle>,
    contained: bool,
}

impl WorkerEpoch for EpochAdapter {
    fn live_epoch(&self) -> Option<u64> {
        self.epoch.as_ref().and_then(EpochHandle::live)
    }

    fn is_contained(&self) -> bool {
        self.contained
    }
}

pub(crate) struct DesktopCheckBridge {
    worker: Mutex<Option<Worker>>,
}

impl CheckProcessRunner for DesktopCheckBridge {
    fn run_check(
        &self,
        name: &str,
        handles: &BTreeMap<String, String>,
        params: &Value,
        timeout: Duration,
        required_epoch: Option<u64>,
    ) -> Result<CheckExecResult, CheckExecError> {
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| CheckExecError::Worker("check worker lock poisoned".into()))?;
        let Some(w) = guard.as_mut() else {
            return Err(CheckExecError::Worker(UNCONFIGURED_CHECK_WORKER_MSG.into()));
        };
        let (raw, epoch) = w
            .run_check(name, handles, params.clone(), timeout, required_epoch)
            .map_err(|e| match e {
                worker::WorkerError::Timeout(d) => CheckExecError::Timeout(d),
                other => CheckExecError::Worker(other.to_string()),
            })?;
        Ok(CheckExecResult {
            raw,
            epoch,
            request_id: w.last_request_id(),
            environment: w.hello().cloned(),
        })
    }
}

impl CheckCanonicalizer for DesktopCheckBridge {
    fn canonicalize(&self, raw_srepr: &str) -> Result<CanonicalizedExpr, String> {
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| "check worker lock poisoned".to_string())?;
        let Some(w) = guard.as_mut() else {
            return Err(UNCONFIGURED_CHECK_WORKER_MSG.into());
        };
        let (ce, _) = w
            .canonicalize_expr(raw_srepr, DEFAULT_CHECK_TIMEOUT, None)
            .map_err(|e| e.to_string())?;
        Ok(CanonicalizedExpr {
            portable: ce.portable,
            srepr: ce.srepr,
            srepr_sha256: ce.srepr_sha256,
            latex: ce.latex,
            str_preview: ce.str_preview,
            free_symbols: ce
                .free_symbols
                .into_iter()
                .map(|s| SymbolSpec {
                    name: s.name,
                    assumptions: s.assumptions,
                })
                .collect(),
            error: ce.error,
            rejected_constructor: ce.rejected_constructor,
        })
    }
}

pub(crate) struct DesktopSolverRuntime {
    worker: Arc<Mutex<Option<Worker>>>,
    epoch: Option<EpochHandle>,
    timeout: Duration,
}

impl SolveWorkerRuntime for DesktopSolverRuntime {
    fn worker_epoch(&self) -> Option<u64> {
        self.epoch.as_ref().and_then(EpochHandle::live)
    }

    fn restage_handles(
        &self,
        ledger: &Ledger,
        session: &str,
        _handles: &BTreeMap<HandleRef, SolveExpr>,
    ) -> Result<(), String> {
        let staged = stage_exprs_in(ledger, session)?;
        if staged.is_empty() {
            return Ok(());
        }
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| "worker lock poisoned".to_string())?;
        let Some(w) = guard.as_mut() else {
            return Ok(());
        };
        w.evaluate_with_exprs("pass", Some(&staged), self.timeout, None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub(crate) fn build_sandboxed_worker_at(
    state: &DesktopState,
    sandbox_key: &str,
    scratch: std::path::PathBuf,
    pycache: std::path::PathBuf,
    role: WorkerRole,
) -> Result<Option<Worker>, String> {
    #[cfg(any(windows, unix))]
    {
        let (Some(python), Some(script)) = (&state.cfg.python, &state.cfg.worker_script) else {
            return Ok(None);
        };
        #[cfg(windows)]
        let sandbox: Box<dyn Sandbox> = Box::new(
            AppContainerSandbox::new(
                state.cfg.data_dir.clone(),
                sandbox_key,
                python.clone(),
                script.clone(),
                scratch.clone(),
                pycache.clone(),
            )
            .map_err(|e| format!("AppContainer sandbox setup failed: {e}"))?,
        );
        #[cfg(unix)]
        let sandbox: Box<dyn Sandbox> = {
            let _ = sandbox_key;
            worker::unix_sandbox::build_default_unix_sandbox(scratch.clone(), pycache.clone())
        };
        Ok(Some(Worker::new_with_role(
            WorkerConfig {
                python: python.clone(),
                script: script.clone(),
                scratch,
                pycache,
                startup_timeout: Duration::from_secs(90),
                job_memory_limit_bytes: None,
            },
            sandbox,
            role,
        )))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (state, sandbox_key, scratch, pycache, role);
        Ok(None)
    }
}

pub(crate) fn build_configured_worker(
    state: &DesktopState,
    session: &str,
    scratch_name: &str,
    pycache_name: &str,
    role: WorkerRole,
) -> Result<Option<Worker>, String> {
    let sdir = state.cfg.data_dir.join("sessions").join(session);
    build_sandboxed_worker_at(
        state,
        session,
        sdir.join(scratch_name),
        sdir.join(pycache_name),
        role,
    )
}

fn build_solver_worker(state: &DesktopState, session: &str) -> Result<Option<Worker>, String> {
    build_configured_worker(state, session, "scratch", "pycache", WorkerRole::Solver)
}

fn build_check_worker(state: &DesktopState, session: &str) -> Result<Option<Worker>, String> {
    build_configured_worker(state, session, "check_scratch", "check_pycache", WorkerRole::Check)
}

pub(crate) struct SolveRouterBundle {
    pub router: Router,
    pub containment: String,
    pub contained: bool,
    pub gate: Arc<SolveGate>,
    pub check_bridge: Option<Arc<DesktopCheckBridge>>,
    pub worker_runtime: Option<Arc<DesktopSolverRuntime>>,
    pub checkpoint: SolveCheckpoint,
}

/// Format a concise continuation hint from a durable [`SolveCheckpoint`] summarizing completed
/// steps (not to be repeated), blocked branches (with reasons), and the active resume frontier.
pub fn format_continue_frontier_hint(cp: &SolveCheckpoint) -> Option<String> {
    if cp.proved_step_ids.is_empty()
        && cp.blocked_steps.is_empty()
        && cp.open_leaf_step_ids.is_empty()
        && cp.frontier_step_ids.is_empty()
    {
        return None;
    }
    let mut lines = Vec::new();
    if !cp.proved_step_ids.is_empty() {
        lines.push(format!(
            "Completed steps (do not repeat): {}",
            cp.proved_step_ids.join(", ")
        ));
    }
    if !cp.blocked_steps.is_empty() {
        let items: Vec<String> = cp
            .blocked_steps
            .iter()
            .map(|b| format!("{} ({})", b.entry_id, b.reason))
            .collect();
        lines.push(format!("Blocked steps: {}", items.join("; ")));
    }
    if !cp.open_leaf_step_ids.is_empty() {
        lines.push(format!(
            "Open leaf steps (resume frontier): {}",
            cp.open_leaf_step_ids.join(", ")
        ));
    } else if !cp.frontier_step_ids.is_empty() {
        lines.push(format!(
            "Frontier steps (resume from): {}",
            cp.frontier_step_ids.join(", ")
        ));
    }
    Some(lines.join("\n"))
}

pub(crate) fn build_solve_router(
    state: Arc<DesktopState>,
    env: Arc<ResearchEnv>,
    session: &str,
) -> Result<SolveRouterBundle, String> {
    let profile = lookup_profile(PROFILE_SOLVE_V1).map_err(|e| e.to_string())?;
    let worker = build_solver_worker(&state, session)?;
    let solver_epoch_handle = worker.as_ref().map(Worker::epoch_handle);
    let contained = worker.as_ref().is_some_and(|w| w.containment().is_contained());
    let containment = match &worker {
        Some(w) => w.containment().summary(),
        None => "desktop host (no sandboxed Python worker configured)".to_string(),
    };
    let worker_arc = Arc::new(Mutex::new(worker));
    let timeout = Duration::from_secs(state.cfg.eval_timeout_s.max(30));

    let sympy_epoch: Arc<dyn WorkerEpoch> = Arc::new(EpochAdapter {
        epoch: solver_epoch_handle.clone(),
        contained,
    });
    let w_for_handler = Arc::clone(&worker_arc);
    let session_for_handler = session.to_string();
    let sympy_handler: Arc<dyn ToolHandler> = Arc::new(move |ctx: &CallCtx<'_>, args: &Value| {
        let code = args["code"].as_str().ok_or("`code` must be a string")?;
        let staged = {
            let guard = ctx.ledger.lock().map_err(|_| "ledger lock poisoned".to_string())?;
            stage_exprs_in(&guard, &session_for_handler)?
        };
        let mut guard = w_for_handler.lock().map_err(|_| "worker lock poisoned".to_string())?;
        let w = guard
            .as_mut()
            .ok_or("no Python compute worker configured (`--python` required)")?;
        let (result, ran_epoch) = w
            .evaluate_with_exprs(code, (!staged.is_empty()).then_some(&staged), timeout, ctx.required_epoch)
            .map_err(|e| e.to_string())?;
        ctx.record_worker_execution(ran_epoch, w.last_request_id());
        if let Some(hello) = w.hello() {
            ctx.record_worker_environment(hello);
        }
        Ok(result)
    });

    let check_worker = build_check_worker(&state, session)?;
    let check_epoch: Arc<dyn WorkerEpoch> = Arc::new(EpochAdapter {
        epoch: check_worker.as_ref().map(Worker::epoch_handle),
        contained: check_worker.as_ref().is_some_and(|w| w.containment().is_contained()),
    });
    let has_check_worker = check_worker.is_some();
    let check_bridge = Arc::new(DesktopCheckBridge {
        worker: Mutex::new(check_worker),
    });
    let runner_dyn: Arc<dyn CheckProcessRunner> = check_bridge.clone();

    let host = ProfileHostTools::new(sympy_epoch, sympy_handler)
        .with_solve_check(solve_check_host_v1(check_epoch, Arc::clone(&env), Arc::clone(&runner_dyn)));
    let mut registry = Registry::new();
    let policy = register_profile(&profile, &mut registry, Arc::clone(&env), host)?;

    let ledger = state.open_ledger()?;
    let existing = ledger.read_session(session).map_err(|e| e.to_string())?;
    let checkpoint = SolveCheckpoint::from_events(&existing);
    let run_start_seq = existing
        .iter()
        .find(|e| e.kind == "session.start")
        .map_or(existing.last().map_or(0, |e| e.seq), |e| e.seq.saturating_sub(1));
    let leg_start_seq = existing
        .iter()
        .rfind(|e| matches!(e.kind.as_str(), "session.start" | "session.resume"))
        .map_or(run_start_seq, |e| e.seq);
    let (gate, chain) = solve_gate_chain(env, runner_dyn, run_start_seq, leg_start_seq);
    let approver = Arc::new(
        UiApprover::new(state, containment.clone(), contained).with_session_network_grant(true),
    );
    let router = Router::new(registry, policy, ledger, session, approver)
        .with_tool_profile(profile.name)
        .with_gate(chain);

    Ok(SolveRouterBundle {
        router,
        containment,
        contained,
        gate,
        check_bridge: has_check_worker.then_some(check_bridge),
        worker_runtime: solver_epoch_handle.map(|ep| {
            Arc::new(DesktopSolverRuntime {
                worker: worker_arc,
                epoch: Some(ep),
                timeout,
            })
        }),
        checkpoint,
    })
}

#[cfg(test)]
mod tests {
    use super::format_continue_frontier_hint;
    use research_tools::solve_checkpoint::{BlockedStepSummary, SolveCheckpoint};

    #[test]
    fn format_continue_frontier_hint_summarizes_checkpoint_and_handles_empty() {
        assert_eq!(format_continue_frontier_hint(&SolveCheckpoint::default()), None);

        let cp = SolveCheckpoint {
            upto_seq: 5,
            proved_step_ids: vec!["e-1".into(), "e-2".into()],
            blocked_steps: vec![BlockedStepSummary {
                entry_id: "e-3".into(),
                reason: "Missing spectral gap bound".into(),
            }],
            open_leaf_step_ids: vec!["e-4".into()],
            frontier_step_ids: vec!["e-4".into()],
            ..SolveCheckpoint::default()
        };
        let hint = format_continue_frontier_hint(&cp).expect("non-empty checkpoint yields hint");
        assert!(hint.contains("do not repeat") && hint.contains("e-1, e-2"), "{hint}");
        assert!(hint.contains("e-3 (Missing spectral gap bound)"), "{hint}");
        assert!(hint.contains("Open leaf steps") && hint.contains("e-4"), "{hint}");

        let cp_frontier_only = SolveCheckpoint {
            upto_seq: 3,
            proved_step_ids: vec!["e-1".into()],
            frontier_step_ids: vec!["e-1".into()],
            ..SolveCheckpoint::default()
        };
        let fallback = format_continue_frontier_hint(&cp_frontier_only).expect("frontier fallback");
        assert!(fallback.contains("Frontier steps") && fallback.contains("e-1"), "{fallback}");
    }
}
