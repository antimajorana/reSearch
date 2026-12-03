//! Live s-836d7cc00c090723 (Prove, sum of k^3): a repair round re-rooted the final so it no
//! longer rests on an earlier model assumption. With every criterion met, that out-of-closure
//! assumption must not keep the run "Done with open items"; an in-closure one still must.

use super::{build_ledger_result_sheet, project_live_done};
use crate::solve_view::helpers::done_open_items;
use ledger::Ledger;
use research_tools::solve_done::run_solve_finish;
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, Claim,
    ClaimForm, ClaimRelation, HandleRef, ReceiptRef, SolveDoneStatus, SolveExpr,
};
use research_tools::solve_state::SolveState;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tempfile::TempDir;

const SID: &str = "s-assumption-closure";

fn setup(ledger: &Ledger) -> String {
    let math = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    ledger.append_with_hash(SID, "session.start", 1, &json!({ "mode": "solve" })).unwrap();
    ledger
        .append_with_hash(SID, event_kinds::SOLVE_SETUP, 1, &json!({
            "revision": 1, "statement": "sum of k^3", "task_kind": "calculate",
            "target": { "description": "val", "form": "closed_form" },
            "done": [
                { "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } },
                { "id": "no_open_flags", "kind": "no_open_flags", "params": {} }
            ],
            "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
            "roles": {
                "solver": { "provider": "openai", "model": "gpt-5" },
                "verifier": { "provider": "anthropic", "model": "claude-sonnet" }
            },
            "review": "off", "tool_profile": "solve/1", "math_sha256": math
        }))
        .unwrap();
    math
}

fn assumption(ledger: &Ledger, eid: &str) {
    let sha = compute_entry_sha256(None, "Model ansatz", "");
    ledger
        .append_with_hash(SID, event_kinds::PROOF_ENTRY, 1, &json!({
            "entry_id": eid, "entry_type": "assumption", "summary": "Model ansatz", "details": "",
            "depends_on": [], "entry_sha256": sha, "origin": "solver"
        }))
        .unwrap();
}

/// Record a step with one equation claim and a passing host check, so its own tier is Verified.
fn verified_step(ledger: &Ledger, math: &str, eid: &str, etype: &str, deps: &[&str]) {
    let rseq = ledger
        .append_with_hash(SID, event_kinds::TOOL_RESULT, 1, &json!({
            "call_id": format!("c-{eid}"), "ok": true, "result": { "value": "0", "error": null, "process": "solver" }
        }))
        .unwrap()
        .seq;
    let mut shas: BTreeMap<HandleRef, String> = BTreeMap::new();
    let mut handle = |side: &str| {
        let expr = SolveExpr {
            name: format!("{side}_{}", eid.replace('-', "_")), version: 1,
            srepr_blob: format!("blob-{side}-{eid}"), srepr_sha256: format!("sha-{side}-{eid}"),
            latex: side.into(), str_preview: side.into(), free_symbols: vec![],
            produced_by: ReceiptRef { call_id: format!("c-{eid}"), result_seq: rseq },
            owner_entry: None, portable: true,
            unevaluated_srepr: None, unevaluated_srepr_sha256: None, source_expr: None,
        };
        let h = expr.handle().unwrap();
        shas.insert(h.clone(), expr.srepr_sha256.clone());
        ledger.append_with_hash(SID, event_kinds::SOLVE_EXPR, 1, &serde_json::to_value(expr).unwrap()).unwrap();
        h
    };
    let (lhs, rhs) = (handle("lhs"), handle("rhs"));
    let claims = vec![Claim {
        form: ClaimForm::Equation, lhs, relation: ClaimRelation::Eq, rhs,
        order: None, domain: None, how: None,
    }];
    let csha = compute_claim_sha256(&claims, |h| shas.get(h).map(String::as_str)).unwrap();
    let esha = compute_entry_sha256(Some(&csha), &format!("Step {eid}"), "");
    ledger
        .append_with_hash(SID, event_kinds::PROOF_ENTRY, 1, &json!({
            "entry_id": eid, "entry_type": etype, "summary": format!("Step {eid}"), "details": "",
            "depends_on": deps, "claims": claims, "claim_sha256": csha, "entry_sha256": esha,
            "origin": "solver", "math_sha256": math
        }))
        .unwrap();
    let cseq = ledger
        .append_with_hash(SID, event_kinds::TOOL_RESULT, 1, &json!({
            "call_id": format!("chk-{eid}"), "tool": "check_run", "ok": true, "process": "check"
        }))
        .unwrap()
        .seq;
    ledger
        .append_with_hash(SID, event_kinds::SOLVE_CHECK, 1, &json!({
            "check_id": format!("chk-{eid}"), "claim_sha256": csha, "claim_index": 0, "entry_id": eid,
            "math_sha256": math, "name": "identity_symbolic", "registry_sha256": "reg", "params": {},
            "outcome": "pass", "asked_by": "host",
            "receipt": { "call_id": format!("chk-{eid}"), "result_seq": cseq },
            "evidence": {}, "evidence_sha256": "0".repeat(64)
        }))
        .unwrap();
}

fn supersede(ledger: &Ledger, old: &str, new: &str) {
    ledger
        .append_with_hash(SID, event_kinds::PROOF_SUPERSEDE, 1, &json!({ "entry_id": old, "replaced_by": new }))
        .unwrap();
}

fn finish(tmp: &TempDir, ledger: &Ledger, final_id: &str) -> Value {
    let env = ResearchEnv::new(tmp.path().to_path_buf());
    run_solve_finish(&env, ledger, SID, "claude-code-cli:s-x", &json!({
        "final_entry_id": final_id, "summary_markdown": "Closed form recorded."
    }))
    .unwrap()
}

fn assumption_items(items: &Value) -> Vec<Value> {
    items.as_array().unwrap().iter().filter(|i| i["kind"] == "unacknowledged_assumption").cloned().collect()
}

#[test]
fn assumption_dropped_from_repaired_final_closure_gives_finished_without_open_item() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(&tmp.path().join("ledger")).unwrap();
    let math = setup(&ledger);
    // First final rests on the model assumption e-2: legitimately unmet.
    assumption(&ledger, "e-2");
    verified_step(&ledger, &math, "e-6", "final_answer", &["e-2"]);
    assert_eq!(finish(&tmp, &ledger, "e-6")["status"], "finished_open_items");
    // Repair: a checked lemma replaces e-2 and a new final rests on it only.
    verified_step(&ledger, &math, "e-9", "derivation", &[]);
    supersede(&ledger, "e-2", "e-9");
    verified_step(&ledger, &math, "e-11", "final_answer", &["e-9"]);
    supersede(&ledger, "e-6", "e-11");

    let out = finish(&tmp, &ledger, "e-11");
    assert!(out["criteria"].as_array().unwrap().iter().all(|c| c["met"] == true), "{out}");
    assert_eq!(out["effective_tier"], "verified", "{out}");
    let dropped = out["dropped_dependencies"].as_array().unwrap();
    assert!(dropped.iter().any(|d| d["entry_id"] == "e-2" && d["replaced_in_new_closure"] == true), "{out}");
    assert_eq!(out["status"], "finished", "{out}");

    let state = SolveState::from_events(&ledger.read_session(SID).unwrap());
    let live = project_live_done(&state).expect("live projection");
    assert_eq!(live.effective_status, SolveDoneStatus::Finished);
    assert_eq!(build_ledger_result_sheet(&state)["status_line"], "Done");
    let items = done_open_items(&state, Some(&live));
    assert!(assumption_items(&items).is_empty(), "out-of-closure assumption listed as open item: {items}");
}

#[test]
fn active_assumption_unused_by_final_gives_finished_without_open_item() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(&tmp.path().join("ledger")).unwrap();
    let math = setup(&ledger);
    assumption(&ledger, "e-2");
    verified_step(&ledger, &math, "e-6", "final_answer", &[]);
    assert_eq!(finish(&tmp, &ledger, "e-6")["status"], "finished");

    let state = SolveState::from_events(&ledger.read_session(SID).unwrap());
    let live = project_live_done(&state).expect("live projection");
    assert_eq!(live.effective_status, SolveDoneStatus::Finished);
    assert!(assumption_items(&done_open_items(&state, Some(&live))).is_empty());
}

#[test]
fn unacknowledged_assumption_inside_final_closure_stays_open_item() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(&tmp.path().join("ledger")).unwrap();
    let math = setup(&ledger);
    assumption(&ledger, "e-2");
    verified_step(&ledger, &math, "e-6", "final_answer", &["e-2"]);
    assert_eq!(finish(&tmp, &ledger, "e-6")["status"], "finished_open_items");

    let state = SolveState::from_events(&ledger.read_session(SID).unwrap());
    let live = project_live_done(&state).expect("live projection");
    assert_eq!(live.effective_status, SolveDoneStatus::FinishedOpenItems);
    assert_eq!(build_ledger_result_sheet(&state)["status_line"], "Done with open items");
    let items = done_open_items(&state, Some(&live));
    let assumed = assumption_items(&items);
    assert_eq!(assumed.len(), 1, "{items}");
    assert_eq!(assumed[0]["entry_id"], "e-2");
    assert!(assumed[0].get("outside_final_closure").is_none(), "{items}");
}
