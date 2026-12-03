//! Integration test for M2: CLI Solve turns emit `solve.paused` on G4/G5/G6 caps so the
//! run bar names `leg_cap` instead of falling back to `"turn finished"`.

mod common;

use common::test_cfg;
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::cli_turn_solve::emit_cli_leg_pause;
use desktop_server::solve::session_solve_view;
use desktop_server::sse::SseHub;
use desktop_server::state::DesktopState;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::TempDir;

fn seed_cli_setup(ledger: &Ledger, sid: &str, leg_cap: u32) {
    ledger.append_with_hash(sid, "solve.started", 1, &json!({})).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Compute $\\int_0^1 x^2\\,dx$",
                "task_kind": "calculate",
                "target": { "description": "closed form", "form": "closed_form" },
                "done": [],
                "conventions": "",
                "symbols": [],
                "dimensions": {},
                "assumptions": [],
                "sources": [],
                "roles": {
                    "solver": { "provider": "antigravity", "model": "gemini-4-neon-medium" },
                    "verifier": { "provider": "", "model": "" }
                },
                "budgets": {
                    "max_model_calls": 24,
                    "max_wall_minutes": 10,
                    "max_model_calls_per_leg": leg_cap,
                    "max_review_loops": 2,
                    "max_gate_bounces": 3
                },
                "review": "final_only",
                "tool_profile": "solve/1",
                "math_sha256": "0".repeat(64)
            }),
        )
        .unwrap();
}

fn make_state(data: &std::path::Path) -> (DesktopState, Arc<ResearchEnv>) {
    let cfg = test_cfg(data, None, None, None);
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), Arc::new(SseHub::new()), chatgpt);
    let research = Arc::new(ResearchEnv::new(data));
    (state, research)
}

#[test]
fn cli_leg_cap_writes_solve_paused_and_surfaces_leg_cap_in_solve_view() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (state, research) = make_state(&data);
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-cli-leg-cap-pause";

    seed_cli_setup(&ledger, sid, 2);
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "antigravity" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-1", "name": "mcp_core_sympy_eval" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-2", "name": "mcp_core_step_record" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::GUARDRAIL_BLOCKED, 1, &json!({ "gate": "G4", "tool": "sympy_eval", "message": "leg cap" })).unwrap();
    ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 1, "is_error": false })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();

    emit_cli_leg_pause(&state, &research, sid).unwrap();

    let events = ledger.read_session(sid).unwrap();
    assert!(events.iter().any(|e| e.kind == event_kinds::SOLVE_PAUSED), "expected solve.paused event");
    let view: Value = session_solve_view(&state, sid, &events, false);
    assert_eq!(view["run_state"]["state"], "paused", "{view}");
    assert_eq!(view["run_state"]["reason"], "leg_cap", "{view}");
    assert_eq!(view["run_state"]["leg_calls_max"], 2, "{view}");
    assert_eq!(view["run_state"]["open_items"][0]["kind"], "leg_cap", "{view}");
}

/// F5-C2 (b): a resumed CLI leg records its real leg number, not a hard-coded 1.
#[test]
fn cli_leg_cap_pause_after_resume_records_leg_two() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (state, research) = make_state(&data);
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-cli-leg-two";

    seed_cli_setup(&ledger, sid, 2);
    for (i, opener) in ["session.start", "session.resume"].into_iter().enumerate() {
        ledger.append_with_hash(sid, opener, 1, &json!({ "route": "antigravity" })).unwrap();
        for k in 0..2 {
            let id = format!("step-{i}-{k}");
            ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": id, "name": "mcp_core_sympy_eval" })).unwrap();
        }
        ledger.append_with_hash(sid, event_kinds::GUARDRAIL_BLOCKED, 1, &json!({ "gate": "G4", "tool": "sympy_eval", "message": "leg cap" })).unwrap();
        ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 1, "is_error": false })).unwrap();
        ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();
        emit_cli_leg_pause(&state, &research, sid).unwrap();
    }

    let events = ledger.read_session(sid).unwrap();
    let legs: Vec<u64> = events
        .iter()
        .filter(|e| e.kind == event_kinds::SOLVE_PAUSED)
        .filter_map(|e| e.payload["leg"].as_u64())
        .collect();
    assert_eq!(legs, vec![1, 2], "{legs:?}");
}

#[test]
fn cli_completed_solve_done_writes_no_spurious_solve_paused() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (state, research) = make_state(&data);
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-cli-done-no-pause";

    seed_cli_setup(&ledger, sid, 2);
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "antigravity" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-1", "name": "mcp_core_sympy_eval" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-2", "name": "mcp_core_solve_finish" })).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_DONE,
            1,
            &json!({
                "final_entry_id": "e-1",
                "own_tier": "verified",
                "effective_tier": "verified",
                "criteria": [],
                "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
                "status": "finished",
                "model_calls": { "solver": 2, "verifier": 0, "workers": 0 },
                "summary_markdown": "1/3",
                "open_items": []
            }),
        )
        .unwrap();
    ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 1, "is_error": false })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();

    emit_cli_leg_pause(&state, &research, sid).unwrap();

    let events = ledger.read_session(sid).unwrap();
    assert!(!events.iter().any(|e| e.kind == event_kinds::SOLVE_PAUSED), "must not emit solve.paused after solve.done");
    let view: Value = session_solve_view(&state, sid, &events, false);
    assert_eq!(view["run_state"]["state"], "done", "{view}");
}
