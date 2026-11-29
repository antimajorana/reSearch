//! Parity & breakdown integration tests for #30:
//! - Rust `SolveBudgets::for_task_kind` and `ReviewPolicy::for_task_kind` match JS `solve_state_roles.js`
//! - `prefill_solve_setup` and `SolveSetupInput` apply per-task-kind defaults (`Calculate`: 24/10/16/2/2 + `final_only`)
//! - `solve_view` surfaces `run_state.model_calls_breakdown` (`solver` / `verifier` / `delegated`)

use desktop_server::solve_view::build_solve_view_with_ledger;
use ledger::Ledger;
use research_tools::solve_model::{event_kinds, ReviewPolicy, SolveBudgets, TaskKind};
use research_tools::solve_setup::{prefill_solve_setup, validate_and_build_setup, PrefillRequest, SolveSetupInput};
use serde_json::{json, Value};
use std::process::Command;
use tempfile::TempDir;

#[test]
fn task_kind_budgets_and_review_match_between_rust_and_js() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let script = r#"
      import { defaultBudgetsForKind, defaultReviewForKind } from './crates/desktop-server/assets/solve_state_roles.js';
      console.log(JSON.stringify({
        calculate: { budgets: defaultBudgetsForKind('calculate'), review: defaultReviewForKind('calculate') },
        prove: { budgets: defaultBudgetsForKind('prove'), review: defaultReviewForKind('prove') },
        check_derivation: { budgets: defaultBudgetsForKind('check_derivation'), review: defaultReviewForKind('check_derivation') },
      }));
    "#;
    let repo_root = std::path::Path::new(manifest_dir).parent().unwrap().parent().unwrap();
    let out = Command::new("node")
        .current_dir(repo_root)
        .args(["--input-type=module", "-e", script])
        .output()
        .expect("node must be available to verify JS/Rust parity");
    assert!(out.status.success(), "node parity eval failed: {}", String::from_utf8_lossy(&out.stderr));
    let js: Value = serde_json::from_slice(&out.stdout).unwrap();

    for (key, kind) in [
        ("calculate", TaskKind::Calculate),
        ("prove", TaskKind::Prove),
        ("check_derivation", TaskKind::CheckDerivation),
    ] {
        let rust_b = serde_json::to_value(SolveBudgets::for_task_kind(kind)).unwrap();
        let rust_r = serde_json::to_value(ReviewPolicy::for_task_kind(kind)).unwrap();
        assert_eq!(js[key]["budgets"], rust_b, "budget mismatch for {key}");
        assert_eq!(js[key]["review"], rust_r, "review mismatch for {key}");
    }

    // Verify prefill and omitted-field JSON deserialization apply Calculate 24/10/16/2/2 + final_only.
    let pre_calc = prefill_solve_setup(&PrefillRequest {
        statement: "Compute $\\sum_{n=1}^{\\infty} 1/n^2$.".into(),
        ..Default::default()
    });
    assert_eq!(pre_calc.task_kind, TaskKind::Calculate);
    assert_eq!(pre_calc.budgets, SolveBudgets::for_task_kind(TaskKind::Calculate));
    assert_eq!(pre_calc.budgets.max_model_calls, 24);
    assert_eq!(pre_calc.budgets.max_model_calls_per_leg, 16);
    assert_eq!(pre_calc.budgets.max_review_loops, 2);
    assert_eq!(pre_calc.budgets.max_gate_bounces, 2);
    assert_eq!(pre_calc.budgets.max_wall_minutes, 10);
    assert_eq!(pre_calc.review, ReviewPolicy::FinalOnly);

    let pre_prove = prefill_solve_setup(&PrefillRequest {
        statement: "Prove that every bounded monotone sequence converges.".into(),
        ..Default::default()
    });
    assert_eq!(pre_prove.task_kind, TaskKind::Prove);
    assert_eq!(pre_prove.budgets.max_model_calls, 60);
    assert_eq!(pre_prove.budgets.max_model_calls_per_leg, 48);
    assert_eq!(pre_prove.review, ReviewPolicy::ProseOnly);

    let input: SolveSetupInput = serde_json::from_value(json!({
        "statement": "Compute sum 1/n^2",
        "task_kind": "calculate",
        "target": { "description": "Closed form", "form": "closed_form" }
    }))
    .unwrap();
    let built = validate_and_build_setup(&input, 0).unwrap();
    assert_eq!(built.budgets.max_model_calls, 24);
    assert_eq!(built.review, ReviewPolicy::FinalOnly);
}

#[test]
fn solve_view_run_state_exposes_model_calls_breakdown() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let ledger = Ledger::open(&data_dir).unwrap();
    let sid = "s-breakdown";
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "mode": "solve" })).unwrap();
    ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": 1 })).unwrap();
    ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": 2 })).unwrap();
    ledger.append_with_hash(sid, "verifier.request", 1, &json!({ "kind": "solve_review" })).unwrap();
    ledger
        .append_with_hash(sid, "delegate.turn", 1, &json!({ "call_id": "d-1", "caller": "worker:calc-1" }))
        .unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();

    let events = ledger.read_session(sid).unwrap();
    let view = build_solve_view_with_ledger(&events, Some(&ledger), false, json!({}), json!({}), true);
    let rs = &view["run_state"];
    assert_eq!(rs["model_calls_used"], 4);
    assert_eq!(rs["model_calls_max"], 24);
    assert_eq!(rs["model_calls_breakdown"]["solver"], 2);
    assert_eq!(rs["model_calls_breakdown"]["verifier"], 1);
    assert_eq!(rs["model_calls_breakdown"]["delegated"], 1);
}
