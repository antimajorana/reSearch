//! Final model-call count of a finished Solve run (v0.3.1 re-test, F5 follow-up).
//!
//! `solve.done.model_calls` is taken when `solve_finish` runs. Calls can follow it in the same
//! session: the solver's closing reply after the tool result (in-core `model.request`, CLI closing
//! generation and the `cli.result` top-up), an automatic repair round that stops on its budget,
//! a post-turn review. The run bar and the top bar count those calls, so a frozen snapshot could
//! never agree with them in every case. When a session or CLI turn ends with the run Done,
//! [`finalize_done_model_calls`] appends `solve.done_calls {done_seq, model_calls, at_finish}`
//! with the live count; the fold applies it to that `solve.done`, so every reader of the run's
//! `done` sees the same total as the bars. The `solve.done` payload keeps the figure at finish.

use crate::run_budget::{count_model_calls_breakdown, RunScope};
use crate::solve_model::{event_kinds, ModelCallsBreakdown, SolveRunStatus};
use crate::solve_state::SolveState;
use ledger::{Event, Ledger};
use serde_json::{json, Value};

/// Model calls of the whole session, split like `solve.done.model_calls` (the run bar's count).
pub fn model_calls_now(events: &[Event]) -> ModelCallsBreakdown {
    let mc = count_model_calls_breakdown(events, RunScope::All);
    ModelCallsBreakdown {
        solver: u32::try_from(mc.main_loop).unwrap_or(u32::MAX),
        verifier: u32::try_from(mc.verifier).unwrap_or(u32::MAX),
        workers: u32::try_from(mc.delegated).unwrap_or(u32::MAX),
    }
}

/// Append `solve.done_calls` when the run is Done and its `solve.done` total differs from the
/// live count; returns the count written. No-op for a paused, running or unfinished run.
pub fn finalize_done_model_calls(
    ledger: &Ledger,
    session: &str,
) -> Result<Option<ModelCallsBreakdown>, String> {
    let events = ledger.read_session(session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let Some(done) = state.done.as_ref() else {
        return Ok(None);
    };
    if !matches!(state.run_status, SolveRunStatus::Done(_)) {
        return Ok(None);
    }
    let live = model_calls_now(&events);
    if live == done.model_calls {
        return Ok(None);
    }
    let payload = json!({ "done_seq": done.seq, "model_calls": live, "at_finish": done.model_calls });
    ledger
        .append_with_hash(session, event_kinds::SOLVE_DONE_CALLS, 1, &payload)
        .map_err(|e| format!("failed to append solve.done_calls: {e}"))?;
    Ok(Some(live))
}

/// Parse a `solve.done_calls` payload: the `solve.done` seq it updates and the final count.
pub(crate) fn parse_done_calls(p: &Value) -> Option<(u64, ModelCallsBreakdown)> {
    let seq = p.get("done_seq").and_then(Value::as_u64)?;
    let calls = serde_json::from_value(p.get("model_calls")?.clone()).ok()?;
    Some((seq, calls))
}

#[cfg(test)]
#[path = "solve_done_calls_tests.rs"]
mod tests;
