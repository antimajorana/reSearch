//! Cached sandboxed SymPy worker for Solve notebook `algebra` checks.
//!
//! Avoids re-creating a Windows AppContainer profile, directory ACLs, and empty `pycache`
//! on every `Check algebra` request while still shutting down and cleaning up cleanly on
//! server shutdown or worker error/timeout.

use crate::state::DesktopState;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use worker::{Worker, WorkerError, WorkerRole};

static ALGEBRA_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) struct CachedAlgebraWorker {
    worker: Option<Worker>,
    ephemeral_dir: PathBuf,
}

impl Drop for CachedAlgebraWorker {
    fn drop(&mut self) {
        // Drop the worker first so the OS process tree and handles close before directory removal.
        self.worker.take();
        let _ = std::fs::remove_dir_all(&self.ephemeral_dir);
    }
}

pub(crate) fn has_algebra_worker_config(state: &DesktopState) -> bool {
    state.cfg.python.is_some()
        && state.cfg.worker_script.is_some()
        && crate::solve_runtime::host_sandbox_available()
}

pub(crate) fn eval_algebra_script(
    state: &DesktopState,
    script: &str,
    timeout: Duration,
) -> Result<Value, WorkerError> {
    let mut guard = state
        .algebra_worker
        .lock()
        .map_err(|_| WorkerError::Spawn("algebra worker lock poisoned".into()))?;
    if guard.is_none() {
        let seq = ALGEBRA_SEQ.fetch_add(1, Ordering::Relaxed);
        let iso_key = crate::solve_workers::isolated_appcontainer_key("desktop-algebra", "algebra", seq);
        let base = state.cfg.data_dir.join("sessions").join(&iso_key);
        let worker = crate::solve_runtime::build_sandboxed_worker_at(
            state,
            &iso_key,
            base.join("scratch"),
            base.join("pycache"),
            WorkerRole::Solver,
        )
        .map_err(WorkerError::Spawn)?
        .ok_or_else(|| WorkerError::Spawn("algebra worker unavailable".into()))?;
        *guard = Some(CachedAlgebraWorker {
            worker: Some(worker),
            ephemeral_dir: base,
        });
    }
    let res = match guard.as_mut().and_then(|c| c.worker.as_mut()) {
        Some(worker) => worker
            .evaluate_with_exprs(script, None, timeout, None)
            .map(|(val, _)| val),
        None => Err(WorkerError::Spawn("algebra worker unavailable".into())),
    };
    if res.is_err() {
        // Drop any wedged, exited, or timed-out worker so the next check spawns a clean one.
        guard.take();
    }
    res
}

pub(crate) fn shutdown_algebra_worker(state: &DesktopState) {
    if let Ok(mut guard) = state.algebra_worker.lock() {
        guard.take();
    }
}
