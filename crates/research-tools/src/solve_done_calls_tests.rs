use super::*;
use serde_json::json;
use tempfile::TempDir;

fn done_payload(solver: u32) -> Value {
    json!({
        "final_entry_id": "e-1", "own_tier": "verified", "effective_tier": "verified", "criteria": [],
        "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
        "status": "finished", "model_calls": { "solver": solver, "verifier": 1, "workers": 0 },
        "summary_markdown": "x = 2", "open_items": []
    })
}

fn seed(ledger: &Ledger, sid: &str) {
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "api" })).unwrap();
    for _ in 0..2 {
        ledger.append_with_hash(sid, "model.request", 1, &json!({})).unwrap();
    }
    ledger.append_with_hash(sid, "verifier.request", 1, &json!({ "batch_id": "b-1" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_DONE, 1, &done_payload(2)).unwrap();
}

#[test]
fn closing_reply_after_finish_is_recorded_as_the_final_count_once() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed(&ledger, "s-dc");
    // Nothing after `solve_finish`: the snapshot is already final.
    assert_eq!(finalize_done_model_calls(&ledger, "s-dc").unwrap(), None);

    ledger.append_with_hash("s-dc", "model.request", 1, &json!({})).unwrap();
    ledger.append_with_hash("s-dc", "session.end", 1, &json!({ "stop_reason": "end_turn" })).unwrap();
    let written = finalize_done_model_calls(&ledger, "s-dc").unwrap().expect("final count");
    assert_eq!(written, ModelCallsBreakdown { solver: 3, verifier: 1, workers: 0 });
    let events = ledger.read_session("s-dc").unwrap();
    let state = SolveState::from_events(&events);
    assert_eq!(state.done.as_ref().unwrap().model_calls, written);
    assert_eq!(state.done_history.last().unwrap().model_calls, written);
    assert_eq!(model_calls_now(&events), written, "the fold now agrees with the live count");
    // Idempotent: a second call writes nothing.
    assert_eq!(finalize_done_model_calls(&ledger, "s-dc").unwrap(), None);
}

#[test]
fn paused_or_unfinished_runs_are_never_finalized() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    ledger.append_with_hash("s-none", event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    ledger.append_with_hash("s-none", "model.request", 1, &json!({})).unwrap();
    assert_eq!(finalize_done_model_calls(&ledger, "s-none").unwrap(), None);

    seed(&ledger, "s-paused");
    ledger.append_with_hash("s-paused", "session.resume", 1, &json!({ "route": "api" })).unwrap();
    ledger.append_with_hash("s-paused", "model.request", 1, &json!({})).unwrap();
    ledger
        .append_with_hash("s-paused", event_kinds::SOLVE_PAUSED, 1, &json!({ "reason": "leg_cap", "leg": 2, "turn": 1, "model_calls_used": 4, "open_items": [] }))
        .unwrap();
    assert_eq!(finalize_done_model_calls(&ledger, "s-paused").unwrap(), None);
}

#[test]
fn a_done_calls_event_for_another_done_changes_nothing() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed(&ledger, "s-other");
    let calls = json!({ "solver": 9, "verifier": 9, "workers": 9 });
    ledger.append_with_hash("s-other", event_kinds::SOLVE_DONE_CALLS, 1, &json!({ "done_seq": 1, "model_calls": calls })).unwrap();
    let state = SolveState::from_events(&ledger.read_session("s-other").unwrap());
    assert_eq!(state.done.unwrap().model_calls.solver, 2);
}
