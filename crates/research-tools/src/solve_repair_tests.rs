use super::*;
use crate::solve_done::run_solve_finish;
use crate::solve_steps::run_step_record;
use crate::ResearchEnv;
use ledger::Ledger;
use serde_json::json;
use tempfile::TempDir;

/// Seeds a calculate setup (budgets 24/16, review final_only), `model_calls` model requests, a
/// sympy receipt, an assumption `e-1` and a claim-less (Unchecked) `result` `e-2` as the final
/// entry. F25 refuses a claim-less `final_answer` under `calculate`; `solve_finish` accepts a
/// `result` there.
fn seed_m6_session(env: &ResearchEnv, ledger: &Ledger, sid: &str, model_calls: usize) {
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

    for _ in 0..model_calls {
        ledger.append(sid, "model.request", 1, &json!({})).unwrap();
    }
    // Seed a sympy receipt and an assumption + claim-less final entry.
    ledger
        .append(sid, event_kinds::TOOL_REQUEST, 1, &json!({ "call_id": "c-1", "tool": "sympy_eval", "caller": "claude-code-cli:s-m6-repair" }))
        .unwrap();
    let inline = serde_json::to_string(&json!({ "value": "1/3", "error": null, "process": "solver" })).unwrap();
    ledger
        .append(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": "c-1", "ok": true, "result": { "inline": inline } }))
        .unwrap();

    run_step_record(
        env,
        ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({ "entry_type": "assumption", "summary": "x is real", "details": "x in [0,1]" }),
    )
    .unwrap();
    let fin_step = run_step_record(
        env,
        ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({
            "entry_type": "result",
            "summary": "I = 1/3",
            "details": "Computed without claims.",
            "depends_on": ["e-1"],
            "tool_call_refs": ["c-1"]
        }),
    )
    .unwrap();
    assert_eq!(fin_step["entry_id"], "e-2");
}

#[test]
fn cli_solve_finish_emits_repair_round_once_on_unchecked_final_answer() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = ResearchEnv::new(tmp.path());
    let sid = "s-m6-repair";
    seed_m6_session(&env, &ledger, sid, 0);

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
    assert!(hint.contains("model calls remain"), "{hint}");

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

/// F3 (CLI/MCP route): 12 of 16 leg calls used leaves 4, below the 4 + 1 review minimum, so
/// `solve_finish` must not start a repair round it cannot finish.
#[test]
fn cli_solve_finish_skips_repair_round_without_budget_headroom() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = ResearchEnv::new(tmp.path());
    let sid = "s-m6-repair";
    seed_m6_session(&env, &ledger, sid, 12);
    let out = run_solve_finish(
        &env,
        &ledger,
        sid,
        "claude-code-cli:s-m6-repair",
        &json!({ "final_entry_id": "e-2", "summary_markdown": "The integral equals 1/3." }),
    )
    .unwrap();
    assert_eq!(out["status"], "finished_open_items");
    assert!(out.get("repair_round").is_none(), "{out}");
    let evs = ledger.read_session(sid).unwrap();
    assert!(!evs.iter().any(|e| e.kind == event_kinds::SOLVE_REPAIR_ROUND));
}

fn budget_event(seq: u64, kind: &str) -> Event {
    Event {
        session: "s-budget".into(),
        seq,
        ts_ms: seq as i64,
        kind: kind.into(),
        schema_version: 1,
        payload: json!({}),
        prev_hash: "0".repeat(64),
        event_hash: "a".repeat(64),
    }
}

fn budget_state(review: &str) -> SolveState {
    let setup = Some(
        serde_json::from_value(json!({
            "revision": 1, "statement": "s", "task_kind": "calculate",
            "target": { "description": "t", "form": "closed_form" },
            "roles": { "solver": { "provider": "openai", "model": "gpt" }, "verifier": { "provider": "", "model": "" } },
            "budgets": { "max_model_calls": 24, "max_wall_minutes": 10, "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 3 },
            "review": review, "tool_profile": "solve/1", "math_sha256": "0".repeat(64)
        }))
        .unwrap(),
    );
    SolveState { setup, ..SolveState::default() }
}

/// F3: the ChatGPT incident started the repair at 12 of 16 leg calls (10 solver + 2 verifier) and
/// hit the leg cap before `solve_finish`; 4 calls left is below the 4 + 1 review minimum.
#[test]
fn repair_round_needs_budget_headroom_to_start() {
    let state = budget_state("final_only");
    let mut events: Vec<Event> = (1..=10).map(|s| budget_event(s, "model.request")).collect();
    events.push(budget_event(11, "verifier.request"));
    events.push(budget_event(12, "verifier.request"));
    assert_eq!(repair_headroom(&state, &events, 0, 0), 4);
    assert_eq!(repair_min_calls(&state), 5);
    assert_eq!(repair_budget_headroom(&state, &events, 0, 0), None);

    // A fresh leg (leg start after the 12 calls) leaves the run cap (24 - 12 = 12) as the limit.
    assert_eq!(repair_budget_headroom(&state, &events, 12, 0), Some(12));
    // With review off, 4 calls are enough.
    assert_eq!(repair_budget_headroom(&budget_state("off"), &events, 0, 0), Some(4));
    assert!(repair_budget_line(4).contains("4 model calls remain"));
}

/// F3 (c): the dependency that caps the final's tier (`rests_on.weakest`) is named as a repair
/// target; a user-only `assumed by model` dependency is not.
#[test]
fn repairable_open_items_names_weakest_dependency() {
    let finish = json!({
        "status": "finished_open_items",
        "final_entry_id": "e-3",
        "criteria": [{
            "id": "final_result_tier", "met": false,
            "evidence": { "kind": "final_tier_at_least", "required": "verified", "actual": "model_agreed", "final_entry_id": "e-3" }
        }],
        "rests_on": { "weakest": [
            { "entry_id": "e-2", "tier": "Model agreed" },
            { "entry_id": "e-1", "tier": "Assumed by model" }
        ] }
    });
    let (below, unmet) = repairable_open_items(&finish).expect("repairable");
    assert_eq!(unmet, vec!["final_result_tier".to_string()]);
    assert_eq!(below, vec!["e-3".to_string(), "e-2".to_string()]);
}

/// F25: the repair text must say the `final_answer` itself carries the claims.
#[test]
fn repair_prompt_requires_claims_on_final_answer() {
    let p = format_repair_round_prompt(&["final_result_tier".into()], &["e-2".into()], &json!([]));
    assert!(p.contains("The `final_answer` itself must carry `claims`"), "{p}");
    assert!(p.contains("a `result` step cannot replace a final"), "{p}");
    assert!(p.contains("supersede that dependency"), "{p}");
}
