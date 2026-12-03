//! Stop a subscription-CLI Solve turn at its model-call cap (v0.3.1 audit F5-C2), and record the
//! final model-call count of its `solve.done` when the turn ends.
//!
//! The Solve gate in `core.exe` can only refuse a tool call; it cannot stop the vendor CLI from
//! starting another generation, so a refused or terminal call at the cap was still followed by
//! one or more generations and the leg ended above its cap (e.g. 18 of 16). [`CapWatchSink`]
//! watches the recorded events of the turn: once every tool call of the latest generation has
//! its result (so `core.exe` is idle) and the per-leg cap or the run budget is reached, it stops
//! the turn with [`StopHandle::stop_at_cap`] before another generation can be recorded. The turn
//! then ends as a cap stop, not a user stop, and the normal post-turn path (review, repair round,
//! `solve.paused`) runs.

use cli_route::{EventSink, StopHandle};
use ledger::{AppendedEvent, Event, Ledger};
use research_tools::solve_gates::detect_g4_budget;
use research_tools::solve_model::PauseReason;
use research_tools::solve_state::SolveState;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

/// Abort reason recorded when the host stops a CLI turn at a cap.
pub const CAP_STOP_PREFIX: &str = "stopped at the model-call cap";

/// The cap message when the leg cap or the run's model-call budget is reached on the current
/// CLI leg (the leg opened by the latest `session.start` / `session.resume`).
pub fn cli_cap_reached(events: &[Event]) -> Option<String> {
    let state = SolveState::from_events(events);
    state.setup.as_ref()?;
    let run_start = events
        .iter()
        .find(|e| matches!(e.kind.as_str(), "solve.setup" | "solve.started"))
        .map_or(0, |e| e.seq);
    let leg_start = events
        .iter()
        .rev()
        .find(|e| matches!(e.kind.as_str(), "session.start" | "session.resume" | "solve.checkpoint"))
        .map_or(run_start, |e| e.seq);
    // Count-based caps only: the wall-clock budget keeps its own pause path.
    let trigger = detect_g4_budget(&state, events, leg_start, run_start, Duration::ZERO)?;
    matches!(trigger.reason, PauseReason::LegCap | PauseReason::Budget)
        .then(|| format!("{CAP_STOP_PREFIX}: {}", trigger.message))
}

/// Forwards every event to `inner` and stops the turn at the cap (see the module docs).
pub(crate) struct CapWatchSink<'a> {
    inner: &'a mut dyn EventSink,
    watch: Option<CapWatch<'a>>,
}

struct CapWatch<'a> {
    ledger: Ledger,
    session: String,
    stop: &'a StopHandle,
    pending: BTreeSet<String>,
}

impl<'a> CapWatchSink<'a> {
    /// Watch `session` when `enabled` (Solve sessions); otherwise only forward.
    pub(crate) fn new(
        inner: &'a mut dyn EventSink,
        enabled: bool,
        data_dir: &Path,
        session: &str,
        stop: &'a StopHandle,
    ) -> Self {
        let watch = enabled
            .then(|| Ledger::open_readonly(data_dir).ok().flatten())
            .flatten()
            .map(|ledger| CapWatch { ledger, session: session.to_string(), stop, pending: BTreeSet::new() });
        Self { inner, watch }
    }
}

impl EventSink for CapWatchSink<'_> {
    fn on_event(&mut self, receipt: &AppendedEvent, kind: &str, data: &Value) -> Result<(), String> {
        self.inner.on_event(receipt, kind, data)?;
        let Some(w) = self.watch.as_mut() else {
            return Ok(());
        };
        let id = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        match kind {
            "model.tool_use" => {
                w.pending.insert(id("id"));
            }
            "model.tool_result" => {
                w.pending.remove(&id("tool_use_id"));
                // Only between generations: never kill `core.exe` while a sibling call runs.
                if w.pending.is_empty() && !w.stop.is_stopped() {
                    let events = w.ledger.read_session(&w.session).map_err(|e| e.to_string())?;
                    if let Some(reason) = cli_cap_reached(&events) {
                        w.stop.stop_at_cap(&reason);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// After a CLI Solve turn and its post-turn work (review, repair continuation, pause): record
/// the final model-call count of a `solve.done` the closing generation and the `cli.result`
/// top-up came after, so `solve.done`, the run bar and the top bar agree. Best effort: a failure
/// is logged and never fails the turn.
pub(crate) fn finalize_cli_done_calls(state: &crate::state::DesktopState, session_id: &str) {
    let written = state.open_ledger_readwrite().and_then(|ledger| {
        research_tools::solve_done_calls::finalize_done_model_calls(&ledger, session_id)
    });
    match written {
        Ok(Some(_)) => state.sse.emit(session_id, "solve_updated", serde_json::json!({ "session": session_id })),
        Ok(None) => {}
        Err(e) => eprintln!("solve.done_calls for {session_id} not recorded: {e}"),
    }
}

#[cfg(test)]
#[path = "cli_turn_cap_tests.rs"]
mod tests;
