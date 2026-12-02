use super::*;
use crate::run_budget_fold::ModelCallCounter;
use serde_json::json;

fn ev(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        seq,
        session: "s-m3".to_string(),
        ts_ms: (seq as i64) * 1000,
        kind: kind.to_string(),
        schema_version: 1,
        payload,
        prev_hash: String::new(),
        event_hash: format!("h-{seq}"),
    }
}

fn assert_parity(events: &[Event]) -> ModelCallBreakdown {
    let mut counter = ModelCallCounter::default();
    for (idx, event) in events.iter().enumerate() {
        counter.apply_event(event);
        let expected = count_model_calls_breakdown(&events[..=idx], RunScope::All);
        assert_eq!(counter.breakdown(), expected, "parity mismatch at prefix {}", idx + 1);
    }
    counter.breakdown()
}

#[test]
fn cli_route_excludes_set_session_title_housekeeping_across_all_naming_forms() {
    let events = vec![
        ev(1, "session.start", json!({ "route": "antigravity" })),
        ev(2, "model.tool_use", json!({ "id": "t1", "name": "set_session_title" })),
        ev(3, "model.tool_use", json!({ "id": "t2", "name": "mcp_core_set_session_title" })),
        ev(4, "model.tool_use", json!({ "id": "t3", "name": "mcp__core__set_session_title" })),
        ev(5, "model.tool_use", json!({ "id": "t4", "name": "call_mcp_tool", "input": { "ServerName": "core", "ToolName": "set_session_title" } })),
        ev(6, "model.tool_use", json!({ "id": "t5", "name": "sympy_eval" })),
        ev(7, "cli.result", json!({ "num_turns": 1 })),
    ];

    // Before cli.result, only sympy_eval counted (1); cli.result adds 1 for final text -> 2.
    assert_eq!(count_model_calls(&events[..6], RunScope::All), 1);
    let bd = assert_parity(&events);
    assert_eq!(bd.main_loop, 2);
    assert_eq!(bd.total(), 2);
}

#[test]
fn cli_route_deduplicates_batched_tool_uses_sharing_generation_id() {
    let events = vec![
        ev(1, "session.start", json!({ "route": "claude-code-cli" })),
        ev(2, "model.tool_use", json!({ "id": "t1", "name": "mcp__core__sympy_eval", "generation_id": "msg_01" })),
        ev(3, "model.tool_use", json!({ "id": "t2", "name": "mcp__core__step_record", "generation_id": "msg_01" })),
        ev(4, "model.tool_use", json!({ "id": "t3", "name": "mcp__core__expr_show", "generation_id": "msg_01" })),
        ev(5, "model.tool_use", json!({ "id": "t4", "name": "mcp__core__solve_finish", "generation_id": "msg_02" })),
        ev(6, "cli.result", json!({ "num_turns": 3 })),
    ];

    // 3 batched calls in msg_01 count as 1; msg_02 counts as 1 (total 2 in-flight).
    assert_eq!(count_model_calls(&events[..4], RunScope::All), 1);
    assert_eq!(count_model_calls(&events[..5], RunScope::All), 2);
    // cli.result num_turns=3 reconciles cleanly to 3 (not 5!).
    let bd = assert_parity(&events);
    assert_eq!(bd.main_loop, 3);
    assert_eq!(bd.total(), 3);
}
