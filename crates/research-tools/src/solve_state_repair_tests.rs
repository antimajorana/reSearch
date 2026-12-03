//! F3 (v0.3.1 audit): a pause inside the automatic repair round must not replace the earlier
//! "Done with open items" (`solve.md` D6), while a user Continue still ends the round.

use super::*;
use crate::solve_model::{PauseReason, SolveDoneStatus};
use serde_json::json;

fn ev(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        session: "sess-repair".into(),
        seq,
        ts_ms: (seq as i64) * 1000,
        kind: kind.into(),
        schema_version: 1,
        payload,
        prev_hash: "0".repeat(64),
        event_hash: "a".repeat(64),
    }
}

fn done_open_items(seq: u64) -> Event {
    ev(
        seq,
        event_kinds::SOLVE_DONE,
        json!({
            "final_entry_id": "e-3",
            "own_tier": "model_agreed",
            "effective_tier": "model_agreed",
            "criteria": [],
            "rests_on": {"given": [], "cited": [], "assumed_by_model": [], "weakest": []},
            "status": "finished_open_items",
            "model_calls": {"solver": 10, "verifier": 2, "workers": 0},
        }),
    )
}

fn leg_cap_pause(seq: u64) -> Event {
    ev(
        seq,
        event_kinds::SOLVE_PAUSED,
        json!({"reason": "leg_cap", "leg": 1, "turn": 14, "model_calls_used": 16, "open_items": []}),
    )
}

fn base_events() -> Vec<Event> {
    vec![
        ev(1, event_kinds::SOLVE_STARTED, json!({"origin": "new"})),
        ev(2, "session.start", json!({"tool_profile": "solve/1"})),
        done_open_items(3),
        ev(4, event_kinds::SOLVE_REPAIR_ROUND, json!({"final_entry_id": "e-3", "unmet_criteria": ["final_result_tier"], "below_target": ["e-3"]})),
    ]
}

#[test]
fn pause_inside_repair_round_keeps_done_with_open_items() {
    let mut events = base_events();
    events.push(leg_cap_pause(5));
    let state = SolveState::from_events(&events);
    assert_eq!(state.run_status, SolveRunStatus::Done(SolveDoneStatus::FinishedOpenItems));
    assert!(state.repair_after_done);

    // CLI repair continuation (`session.resume` tagged `repair_round`) stays inside the round.
    let mut cli = base_events();
    cli.push(ev(5, event_kinds::SESSION_RESUME, json!({"repair_round": true})));
    cli.push(leg_cap_pause(6));
    let cli_state = SolveState::from_events(&cli);
    assert_eq!(cli_state.run_status, SolveRunStatus::Done(SolveDoneStatus::FinishedOpenItems));
}

#[test]
fn user_continue_or_new_done_ends_the_repair_round() {
    let mut events = base_events();
    events.push(leg_cap_pause(5));
    events.push(ev(6, event_kinds::SESSION_RESUME, json!({"tool_profile": "solve/1"})));
    let resumed = SolveState::from_events(&events);
    assert_eq!(resumed.run_status, SolveRunStatus::Running);
    assert!(!resumed.repair_after_done);
    events.push(leg_cap_pause(7));
    assert_eq!(
        SolveState::from_events(&events).run_status,
        SolveRunStatus::Paused(PauseReason::LegCap)
    );

    // Without a repair round a pause after `solve.done` still pauses (unchanged behaviour).
    let plain = vec![
        ev(1, event_kinds::SOLVE_STARTED, json!({"origin": "new"})),
        done_open_items(2),
        ev(3, event_kinds::SESSION_RESUME, json!({})),
        leg_cap_pause(4),
    ];
    assert_eq!(
        SolveState::from_events(&plain).run_status,
        SolveRunStatus::Paused(PauseReason::LegCap)
    );
}

/// Review finding (F3/D6): an in-core auto checkpoint inside the repair round writes a
/// `session.resume` tagged `repair_round`; the round then ends on its budget with
/// `session.end {stop_reason: repair_budget_exhausted}` and the run must read Done again.
#[test]
fn auto_checkpoint_inside_repair_round_then_budget_end_stays_done() {
    let mut events = base_events();
    events.push(ev(5, event_kinds::SOLVE_CHECKPOINT, json!({"leg": 1, "reason": "context"})));
    events.push(ev(6, event_kinds::SESSION_RESUME, json!({"repair_round": true, "leg": 2})));
    let mid = SolveState::from_events(&events);
    assert!(mid.repair_after_done, "an in-round resume keeps the repair round open");
    events.push(ev(7, "session.end", json!({"outcome": "completed", "stop_reason": "repair_budget_exhausted"})));
    let state = SolveState::from_events(&events);
    assert_eq!(state.run_status, SolveRunStatus::Done(SolveDoneStatus::FinishedOpenItems));

    // Any other session end leaves the fold unchanged.
    let mut other = base_events();
    other.push(ev(5, event_kinds::SESSION_RESUME, json!({"tool_profile": "solve/1"})));
    other.push(ev(6, "session.end", json!({"outcome": "completed", "stop_reason": "end_turn"})));
    assert_eq!(SolveState::from_events(&other).run_status, SolveRunStatus::Running);
}
