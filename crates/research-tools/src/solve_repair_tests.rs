use super::*;
use crate::solve_done::run_solve_finish;
use crate::solve_steps::run_step_record;
use crate::ResearchEnv;
use ledger::Ledger;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn cli_solve_finish_emits_repair_round_once_on_unchecked_final_answer() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = ResearchEnv::new(tmp.path());
    let sid = "s-m6-repair";

    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Compute $\\int_0^1 x^2\\,dx$",
                "task_kind": "calculate",
                "target": { "description": "1/3", "form": "closed_form" },
                "done": [{ "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } }],
                "conventions": "",
                "symbols": [],
                "dimensions": {},
                "assumptions": [],
                "sources": [],
                "roles": {
                    "solver": { "provider": "claude-cli", "model": "sonnet" },
                    "verifier": { "provider": "", "model": "" }
                },
                "budgets": {
                    "max_model_calls": 24,
                    "max_wall_minutes": 10,
                    "max_model_calls_per_leg": 16,
                    "max_review_loops": 2,
                    "max_gate_bounces": 3
                },
                "review": "final_only",
                "tool_profile": "solve/1",
                "math_sha256": "0".repeat(64)
            }),
        )
        .unwrap();

    // Seed a sympy receipt and an assumption + claim-less final_answer.
    ledger
        .append(sid, event_kinds::TOOL_REQUEST, 1, &json!({ "call_id": "c-1", "tool": "sympy_eval", "caller": "claude-code-cli:s-m6-repair" }))
        .unwrap();
    let inline = serde_json::to_string(&json!({ "value": "1/3", "error": null, "process": "solver" })).unwrap();
    ledger
        .append(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": "c-1", "ok": true, "result": { "inline": inline } }))
        .unwrap();

    run_step_record(
        &env,
        &ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({ "entry_type": "assumption", "summary": "x is real", "details": "x in [0,1]" }),
    )
    .unwrap();
    let fin_step = run_step_record(
        &env,
        &ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({
            "entry_type": "final_answer",
            "summary": "I = 1/3",
            "details": "Computed without claims.",
            "depends_on": ["e-1"],
            "tool_call_refs": ["c-1"]
        }),
    )
    .unwrap();
    assert_eq!(fin_step["entry_id"], "e-2");

    let first = run_solve_finish(
        &env,
        &ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({ "final_entry_id": "e-2", "summary_markdown": "The integral equals 1/3." }),
    )
    .unwrap();
    assert_eq!(first["status"], "finished_open_items");
    let hint = first["repair_round"].as_str().expect("expected inline repair_round hint on first CLI solve_finish");
    assert!(hint.contains("<solve_repair_round>") && hint.contains("final_result_tier"), "{hint}");

    let evs1 = ledger.read_session(sid).unwrap();
    assert_eq!(
        evs1.iter().filter(|e| e.kind == event_kinds::SOLVE_REPAIR_ROUND).count(),
        1,
        "expected exactly one solve.repair_round event"
    );

    // Second call must NOT emit a second solve.repair_round or repair_round hint.
    let second = run_solve_finish(
        &env,
        &ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({ "final_entry_id": "e-2", "summary_markdown": "The integral equals 1/3." }),
    )
    .unwrap();
    assert!(second.get("repair_round").is_none(), "second finish must not trigger a second repair round");
    let evs2 = ledger.read_session(sid).unwrap();
    assert_eq!(
        evs2.iter().filter(|e| e.kind == event_kinds::SOLVE_REPAIR_ROUND).count(),
        1
    );
}
