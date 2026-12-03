//! F5 (v0.3.1 audit): an Antigravity leg reached 18 of 16 model calls because G4 excluded the gated
//! CLI call and reserved nothing for the closing reply that follows every tool result.

use super::tests::seed_setup;
use super::*;
use serde_json::json;
use tempfile::TempDir;

const SID: &str = "s-g4-cli-reserve";

fn budgets(per_leg: u32) -> SolveBudgets {
    SolveBudgets {
        max_model_calls: 24,
        max_wall_minutes: 60,
        max_model_calls_per_leg: per_leg,
        max_review_loops: 2,
        max_gate_bounces: 9,
    }
}

/// Stream one core tool call (`model.tool_use` + router `tool.request`), ask G4, record the result.
fn gated_tool_call(ledger: &Ledger, gate: &SolveGate, step: u64, generation: u64) -> GateDecision {
    let id = format!("step-{step}");
    let call_id = format!("req-{step}");
    ledger
        .append_with_hash(SID, "model.tool_use", 1, &json!({
            "id": id, "name": "mcp_core_sympy_eval", "generation_id": format!("agy-gen-{generation}")
        }))
        .unwrap();
    ledger
        .append_with_hash(SID, "tool.request", 1, &json!({ "call_id": call_id, "tool": "sympy_eval" }))
        .unwrap();
    let args = json!({ "code": "1 + 1" });
    let decision = gate.before(&tools::GateRequest {
        session: SID,
        caller: "antigravity:s-g4-cli-reserve",
        tool_id: "sympy_eval",
        call_id: &call_id,
        args: &args,
        canonical_args: "{}",
        effect: policy::EffectClass::ExecuteCode,
        approval_scope: tools::ApprovalScope::Once,
    });
    let blocked = matches!(decision, GateDecision::Block(_));
    ledger
        .append_with_hash(SID, "model.tool_result", 1, &json!({ "tool_use_id": id, "is_error": blocked }))
        .unwrap();
    decision
}

#[test]
fn cli_leg_ends_at_most_at_cap_after_refusal_and_closing_reply() {
    let dir = TempDir::new().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let seq0 = seed_setup(&ledger, SID, budgets(4));
    let leg = ledger
        .append_with_hash(SID, "session.start", 1, &json!({ "route": "antigravity" }))
        .unwrap()
        .seq;
    let gate = SolveGate::new(Arc::clone(&env), seq0, leg);

    // One tool per generation, as agy runs them; the model keeps calling tools until refused.
    let mut blocked_at = None;
    for step in 1..=10u64 {
        if let GateDecision::Block(r) = gated_tool_call(&ledger, &gate, step, step) {
            assert_eq!(r.gate, "G4", "{}", r.message);
            assert!(r.message.contains("reserved for the CLI's closing reply"), "{}", r.message);
            blocked_at = Some(step);
            break;
        }
    }
    // The CLI then writes its closing reply and reports the turn.
    ledger.append_with_hash(SID, "model.text", 1, &json!({ "text": "Paused at the cap." })).unwrap();
    ledger.append_with_hash(SID, "cli.result", 1, &json!({ "num_turns": 1 })).unwrap();

    let events = ledger.read_session(SID).unwrap();
    let used = count_model_calls(&events, RunScope::AfterSeq(leg));
    assert_eq!(blocked_at, Some(3), "generation 3 + closing reply = cap 4");
    assert!(used <= 4, "leg used {used} of 4 model calls");
    assert_eq!(used, 4);
}

#[test]
fn batched_cli_tools_sharing_a_generation_are_counted_once_by_g4() {
    let dir = TempDir::new().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let seq0 = seed_setup(&ledger, SID, budgets(3));
    let leg = ledger
        .append_with_hash(SID, "session.start", 1, &json!({ "route": "antigravity" }))
        .unwrap()
        .seq;
    let gate = SolveGate::new(Arc::clone(&env), seq0, leg);
    // Generation 1 + reserved reply = 2 < 3 for both siblings of one generation.
    assert_eq!(gated_tool_call(&ledger, &gate, 1, 1), GateDecision::Allow);
    assert_eq!(gated_tool_call(&ledger, &gate, 2, 1), GateDecision::Allow);
    // Generation 2 + reserved reply = 3 >= 3.
    assert!(matches!(gated_tool_call(&ledger, &gate, 3, 2), GateDecision::Block(r) if r.gate == "G4"));
}

#[test]
fn finished_cli_turn_reserves_nothing() {
    let mk = |seq: u64, kind: &str, payload: Value| Event {
        session: SID.to_string(),
        seq,
        ts_ms: 0,
        kind: kind.to_string(),
        schema_version: 1,
        payload,
        prev_hash: String::new(),
        event_hash: String::new(),
    };
    let mut events = vec![
        mk(1, "session.start", json!({ "route": "claude-code-cli" })),
        mk(2, "model.tool_use", json!({ "id": "t1", "name": "mcp__core__sympy_eval" })),
    ];
    assert!(cli_reserve::cli_turn_in_flight(&events));
    events.push(mk(3, "cli.result", json!({ "num_turns": 2 })));
    assert!(!cli_reserve::cli_turn_in_flight(&events));
    events.push(mk(4, "session.start", json!({ "provider": "anthropic-messages" })));
    assert!(!cli_reserve::cli_turn_in_flight(&events));
}
