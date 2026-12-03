//! F5-A: the notebook's "Model calls" line counts the live ledger, not the `solve.done` snapshot
//! taken at `solve_finish` (on CLI routes the closing generation and `cli.result` come later).

use export::{export_session_bytes, ExportFormat};
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use serde_json::{json, Value};

#[test]
fn notebook_model_calls_line_counts_calls_after_solve_done() {
    let tmp = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-live-calls";
    ledger
        .append_with_hash(sid, "session.start", 1, &json!({ "tool_profile": "solve/1", "route": "claude-code-cli" }))
        .unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &json!({
            "revision": 1, "statement": "Compute 1+1", "task_kind": "calculate",
            "target": { "description": "2", "form": "closed_form" },
            "roles": { "solver": { "provider": "claude-cli", "model": "sonnet" }, "verifier": { "provider": "", "model": "" } },
            "budgets": { "max_model_calls": 24, "max_wall_minutes": 10, "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 3 },
            "review": "off", "tool_profile": "solve/1", "math_sha256": "0".repeat(64)
        }))
        .unwrap();
    ledger
        .append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
            "entry_id": "e-1", "entry_type": "final_answer", "summary": "1+1 = 2", "details": "",
            "origin": "solver"
        }))
        .unwrap();
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_DONE, 1, &json!({
            "final_entry_id": "e-1", "own_tier": "unchecked", "effective_tier": "unchecked",
            "criteria": [], "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
            "status": "finished_open_items", "model_calls": { "solver": 11, "verifier": 0, "workers": 0 }
        }))
        .unwrap();
    ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 13 })).unwrap();

    let (_, bytes) = export_session_bytes(tmp.path(), sid, ExportFormat::Notebook).unwrap();
    let nb: Value = serde_json::from_slice(&bytes).unwrap();
    let text: String = nb["cells"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["cell_type"] == "markdown")
        .flat_map(|c| c["source"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()))
        .collect();
    assert!(text.contains("solver=13"), "{text}");
    assert!(!text.contains("solver=11"), "{text}");
}
