use super::*;
use serde_json::json;

fn ev(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        seq,
        session: "s-usage".to_string(),
        ts_ms: (seq as i64) * 1000,
        kind: kind.to_string(),
        schema_version: 1,
        payload,
        prev_hash: String::new(),
        event_hash: format!("h-{seq}"),
    }
}

fn project(events: &[Event]) -> SessionUsageProjection {
    let mut proj = SessionUsageProjection::empty();
    for e in events {
        proj.apply(e);
    }
    proj
}

#[test]
fn antigravity_cache_read_tokens_and_io_keys_are_reported() {
    let events = vec![
        ev(1, "session.start", json!({ "route": "antigravity", "provider": "antigravity" })),
        ev(2, "model.tool_use", json!({ "id": "t1", "name": "sympy_eval", "generation_id": "agy-gen-0" })),
        ev(3, "model.tool_use", json!({ "id": "t2", "name": "step_record", "generation_id": "agy-gen-1" })),
        ev(
            4,
            "cli.result",
            json!({
                "num_turns": 1,
                "usage": {
                    "cache_read_tokens": 500,
                    "input_tokens": 100,
                    "output_tokens": 10,
                    "thinking_tokens": 3,
                    "total_tokens": 110
                }
            }),
        ),
    ];
    let calls = project(&events).resolve_calls(None);
    assert_eq!(calls.len(), 1);
    let c = &calls[0];
    assert_eq!(c.provider, "antigravity");
    assert!(c.has_tokens);
    assert_eq!(c.input_tokens, 100);
    assert_eq!(c.output_tokens, 10);
    assert_eq!(c.cached_tokens, 500);
}

#[test]
fn claude_cache_read_and_creation_tokens_are_summed() {
    let usage = json!({
        "input_tokens": 24,
        "output_tokens": 2708,
        "cache_read_input_tokens": 137429,
        "cache_creation_input_tokens": 16328
    });
    assert_eq!(extract_cached_tokens(&usage), Some(153757));
}

#[test]
fn verifier_cli_start_opens_a_cli_turn_for_the_audit_session() {
    // The `verifier:<sid>-vrf` audit session has no session.start and no meta.
    let events = vec![
        ev(1, "verifier.cli_start", json!({ "route": "claude-code-cli", "model_requested": "sonnet", "caller": "verifier:solve" })),
        ev(2, "model.tool_use", json!({ "id": "t1", "name": "mcp__core__report_verdict", "generation_id": "msg_1" })),
        ev(3, "cli.result", json!({ "num_turns": 5, "usage": { "input_tokens": 98, "output_tokens": 2136 } })),
    ];
    let calls = project(&events).resolve_calls(None);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].provider, "claude-cli");
    assert_eq!(calls[0].model, "sonnet");
    assert_eq!(calls[0].calls, 5);
    assert_eq!(calls[0].input_tokens, 98);
}
