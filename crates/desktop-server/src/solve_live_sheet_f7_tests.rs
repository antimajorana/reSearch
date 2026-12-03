//! F7 (v0.3.1 audit): after a repair round records a newer final (e-4) but stops before
//! `solve_finish`, the live sheet evaluates that newest final; the older done final (e-3) is the
//! one listed as re-rooted past, never the newer e-4.

use super::{build_ledger_result_sheet, project_live_done};
use crate::solve_view::helpers::{done_open_items, overlay_live_done};
use ledger::Event;
use research_tools::solve_model::{event_kinds, SolveDoneStatus};
use research_tools::solve_state::SolveState;
use serde_json::{json, Value};

fn ev(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        session: "s-f7".into(),
        seq,
        ts_ms: seq as i64,
        kind: kind.into(),
        schema_version: 1,
        payload,
        prev_hash: "0".repeat(64),
        event_hash: "a".repeat(64),
    }
}

fn entry(seq: u64, id: &str, entry_type: &str, deps: &[&str]) -> Event {
    ev(seq, event_kinds::PROOF_ENTRY, json!({
        "entry_id": id, "entry_type": entry_type, "summary": format!("Step {id}"),
        "details": "", "depends_on": deps, "origin": "solver"
    }))
}

fn repaired_state() -> SolveState {
    SolveState::from_events(&[
        ev(1, event_kinds::SOLVE_STARTED, json!({ "origin": "new" })),
        ev(2, event_kinds::SOLVE_SETUP, json!({
            "revision": 1, "statement": "s", "task_kind": "calculate",
            "target": { "description": "t", "form": "closed_form" },
            "done": [{ "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } }],
            "roles": { "solver": { "provider": "openai", "model": "gpt" }, "verifier": { "provider": "", "model": "" } },
            "review": "final_only", "tool_profile": "solve/1", "math_sha256": "0".repeat(64)
        })),
        entry(40, "e-2", "derivation", &[]),
        entry(108, "e-3", "final_answer", &["e-2"]),
        ev(142, event_kinds::SOLVE_DONE, json!({
            "final_entry_id": "e-3", "own_tier": "unchecked", "effective_tier": "unchecked",
            "criteria": [], "status": "finished_open_items"
        })),
        ev(144, event_kinds::SOLVE_REPAIR_ROUND, json!({ "final_entry_id": "e-3" })),
        entry(176, "e-4", "final_answer", &["e-2"]),
    ])
}

#[test]
fn live_sheet_evaluates_newest_final_and_lists_only_the_earlier_one() {
    let state = repaired_state();
    assert_eq!(state.latest_active_final_after("e-3"), Some("e-4"));
    assert_eq!(state.latest_active_final_after("e-4"), None);

    let live = project_live_done(&state).expect("live projection");
    assert_eq!(live.final_entry_id, "e-4");
    // The older final is still active outside e-4's closure, so the run stays open.
    assert_eq!(live.effective_status, SolveDoneStatus::FinishedOpenItems);
    let crit = &live.criteria[0];
    assert_eq!(crit["evidence"]["final_entry_id"], "e-4");
    assert_eq!(crit["evidence"]["re_rooted_past_active_final"], json!(["e-3"]));

    let sheet = build_ledger_result_sheet(&state);
    assert_eq!(sheet["final_entry_id"], "e-4");
    assert_eq!(sheet["status"], "finished_open_items");
}

#[test]
fn narrative_and_open_items_written_for_the_older_final_are_marked_stale() {
    let state = repaired_state();
    let live = project_live_done(&state).expect("live projection");
    // Tier (unchecked) and status (finished_open_items) match the stored solve.done, but the
    // summary and open items were written for e-3 while the sheet now headlines e-4.
    let done = overlay_live_done(state.done.as_ref(), Some(&live));
    assert_eq!(done["narrative_stale"], true, "{done}");
    assert_eq!(done["narrative_final_entry_id"], "e-3");
    assert_eq!(done["final_entry_id"], "e-3");

    // The run bar's open items describe the final the sheet evaluates (e-4), not e-3.
    let items = done_open_items(&state, Some(&live));
    let unmet = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "unmet_criterion")
        .unwrap_or_else(|| panic!("live unmet criterion missing: {items}"));
    assert_eq!(unmet["evidence"]["final_entry_id"], "e-4");
}
