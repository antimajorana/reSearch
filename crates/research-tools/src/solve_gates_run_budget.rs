//! Pre-flight check of the Solve run budget before a new leg starts (Continue / resume).
//!
//! The per-turn gates only stop a leg once it is running. A CLI leg cannot be stopped before
//! the vendor CLI makes its first generation, so a Continue at an exhausted run budget went one
//! call over the cap (e.g. 4 of 3). Callers refuse to open a leg when this returns `Some`.
//! A leg-cap pause is not affected: only the run-wide `max_model_calls` is checked here.

use crate::run_budget::{count_model_calls, RunScope};
use crate::solve_model::event_kinds;
use crate::solve_state::SolveState;
use ledger::Event;

/// The run's model calls `(used, max)` when the run budget (`budgets.max_model_calls` of the
/// latest setup) is already used up; `None` while calls remain or before setup.
///
/// The run is counted from its first `solve.setup` / `solve.started`, as the CLI cap watcher
/// does; in-core runs count from `session.start`, which always comes later, so both agree.
pub fn exhausted_run_budget(events: &[Event]) -> Option<(u64, u32)> {
    let max = SolveState::from_events(events).setup?.budgets.max_model_calls;
    let run_start = events
        .iter()
        .find(|e| matches!(e.kind.as_str(), event_kinds::SOLVE_SETUP | event_kinds::SOLVE_STARTED))
        .map_or(0, |e| e.seq);
    let used = count_model_calls(events, RunScope::AfterSeq(run_start));
    (used >= u64::from(max)).then_some((used, max))
}

/// User-facing refusal for a Continue at an exhausted run budget.
pub fn run_budget_exhausted_message(used: u64, max: u32) -> String {
    format!(
        "Run budget reached ({used} of {max} model calls). Raise the full budget cap in Edit setup \
         (Options) to continue."
    )
}
