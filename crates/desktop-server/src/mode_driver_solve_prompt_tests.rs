//! F25 (v0.3.1 audit): the CLI Solve workflow text for Check a derivation must require the
//! `final_answer` itself to carry checkable `claims`.

use super::build_solve_cli_prompt;
use ledger::Event;
use research_tools::solve_model::event_kinds;
use serde_json::json;

fn setup_event(task_kind: &str) -> Event {
    Event {
        session: "s-f25".into(),
        seq: 1,
        ts_ms: 1,
        kind: event_kinds::SOLVE_SETUP.into(),
        schema_version: 1,
        payload: json!({
            "revision": 1, "statement": "Check the derivation", "task_kind": task_kind,
            "target": { "description": "per-step verdict", "form": "per_step_verdict" },
            "done": [{ "id": "closure_verified", "kind": "closure_tier_at_least", "params": { "tier": "verified" } }],
            "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
            "roles": { "solver": { "provider": "claude-cli", "model": "sonnet" }, "verifier": { "provider": "", "model": "" } },
            "review": "prose_only", "tool_profile": "solve/1", "math_sha256": "0".repeat(64)
        }),
        prev_hash: "0".repeat(64),
        event_hash: "a".repeat(64),
    }
}

#[test]
fn check_derivation_workflow_requires_claims_on_final_answer() {
    let prompt = build_solve_cli_prompt(&[setup_event("check_derivation")], None, "", None, None, false);
    let workflow = prompt
        .lines()
        .find(|l| l.starts_with("Workflow:"))
        .unwrap_or_else(|| panic!("no Workflow line in prompt: {prompt}"));
    assert!(workflow.contains("`final_answer` whose own `claims`"), "{workflow}");
    assert!(workflow.contains("stays Unchecked"), "{workflow}");
    assert!(workflow.contains("corrected rhs"), "{workflow}");
}
