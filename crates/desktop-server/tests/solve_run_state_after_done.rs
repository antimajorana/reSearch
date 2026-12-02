//! HTTP integration tests for N11 & N13 (`GET /api/sessions/{id}/solve/view`):
//! - When a late host check lifts `solve.done` to `Finished` and a non-approval `solve.paused`
//!   (e.g. `leg_cap`) follows, `run_state.state` aligns with `result_sheet.status_line == "Done"`
//!   and `done.narrative_stale` is flagged `true`.
//! - Without the late check or when paused on `approval_needed`, `run_state.state` stays `"paused"`.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, Claim, ClaimForm,
    ClaimRelation, HandleRef, ReceiptRef, SolveExpr, StepEntryType, StepOrigin,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tempfile::TempDir;

fn create_solve_session(port: u16, tok: &str, sid: &str) {
    let hdrs = [("X-ReSearch-Token", tok)];
    let body = serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &hdrs, &body);
    assert_eq!(st, 200, "create solve session failed: {}", String::from_utf8_lossy(&raw));
}

fn get_json(port: u16, tok: &str, path: &str) -> Value {
    let hdrs = [("X-ReSearch-Token", tok)];
    let (st, _, raw) = raw_http(port, "GET", path, &hdrs, b"");
    assert_eq!(st, 200, "GET {path} failed ({st}): {}", String::from_utf8_lossy(&raw));
    serde_json::from_slice(&raw).expect("valid json")
}

fn seed_session(ledger: &Ledger, sid: &str, apply_late_check: bool, pause_reason: &str) {
    let math_v1 = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Compute Basel sum",
                "task_kind": "calculate",
                "target": { "description": "closed form", "form": "closed_form" },
                "done": [
                    { "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } },
                    { "id": "closure_verified", "kind": "closure_tier_at_least", "params": { "tier": "verified" } }
                ],
                "conventions": "",
                "symbols": [],
                "dimensions": {},
                "assumptions": [],
                "sources": [],
                "roles": {
                    "solver": { "provider": "openai", "model": "gpt-5" },
                    "verifier": { "provider": "anthropic", "model": "claude-sonnet" }
                },
                "budgets": {
                    "max_model_calls": 24, "max_wall_minutes": 10,
                    "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 2
                },
                "review": "final_only",
                "tool_profile": "solve/1",
                "math_sha256": math_v1
            }),
        )
        .unwrap();

    let mut handle_shas: BTreeMap<HandleRef, String> = BTreeMap::new();
    let sym_seq = ledger
        .append_with_hash(
            sid,
            event_kinds::TOOL_RESULT,
            1,
            &json!({ "call_id": "c-e1", "tool": "sympy_eval", "ok": true, "result": { "value": "0", "error": null, "process": "solver" } }),
        )
        .unwrap()
        .seq;
    let mut add_expr = |name: &str, sha: &str| -> HandleRef {
        let expr = SolveExpr {
            name: name.into(),
            version: 1,
            srepr_blob: format!("blob-{name}"),
            srepr_sha256: sha.into(),
            latex: name.into(),
            str_preview: name.into(),
            free_symbols: vec![],
            produced_by: ReceiptRef { call_id: "c-e1".into(), result_seq: sym_seq },
            owner_entry: None,
            portable: true,
            unevaluated_srepr: None,
            unevaluated_srepr_sha256: None,
            source_expr: None,
        };
        let handle = expr.handle().unwrap();
        handle_shas.insert(handle.clone(), sha.into());
        ledger
            .append_with_hash(sid, event_kinds::SOLVE_EXPR, 1, &serde_json::to_value(expr).unwrap())
            .unwrap();
        handle
    };
    let lhs = add_expr("basel_sum", "sha_basel_sum");
    let rhs = add_expr("pi2_over_6", "sha_pi2_over_6");
    let claims = vec![Claim {
        form: ClaimForm::Equation,
        lhs,
        relation: ClaimRelation::Eq,
        rhs,
        order: None,
        domain: None,
        how: None,
    }];
    let claim_sha = compute_claim_sha256(&claims, |h| handle_shas.get(h).map(String::as_str)).unwrap();
    let entry_sha = compute_entry_sha256(Some(&claim_sha), "Final Basel answer", "");
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-final",
                "entry_type": StepEntryType::FinalAnswer.as_str(),
                "summary": "Final Basel answer",
                "depends_on": [],
                "claims": claims,
                "claim_sha256": claim_sha,
                "entry_sha256": entry_sha,
                "origin": StepOrigin::Solver,
                "math_sha256": math_v1,
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_DONE,
            1,
            &json!({
                "final_entry_id": "e-final",
                "own_tier": "unchecked",
                "effective_tier": "unchecked",
                "criteria": [
                    { "id": "final_result_tier", "met": false, "evidence": { "actual": "unchecked" } },
                    { "id": "closure_verified", "met": false, "evidence": {} }
                ],
                "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
                "status": "finished_open_items",
                "model_calls": { "solver": 1, "verifier": 0, "workers": 0 },
                "summary_markdown": "Pending symbolic check.",
                "open_items": ["Verify final identity symbolically"]
            }),
        )
        .unwrap();
    if apply_late_check {
        let chk_seq = ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_RESULT,
                1,
                &json!({ "call_id": "c-chk-late", "tool": "check_run", "ok": true, "process": "check" }),
            )
            .unwrap()
            .seq;
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_CHECK,
                1,
                &json!({
                    "check_id": "chk-late-final",
                    "claim_sha256": claim_sha,
                    "claim_index": 0,
                    "entry_id": "e-final",
                    "math_sha256": math_v1,
                    "name": "identity_symbolic",
                    "registry_sha256": "reg",
                    "params": {},
                    "outcome": "pass",
                    "asked_by": "host",
                    "receipt": { "call_id": "c-chk-late", "result_seq": chk_seq },
                    "evidence": {},
                    "evidence_sha256": "0".repeat(64)
                }),
            )
            .unwrap();
    }
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_PAUSED,
            1,
            &json!({
                "reason": pause_reason,
                "leg": 1,
                "turn": 16,
                "model_calls_used": 16,
                "open_items": [{ "kind": "leg_cap", "used": 17, "max": 16 }]
            }),
        )
        .unwrap();
}

#[test]
fn solve_view_run_state_matches_done_result_sheet_after_late_check_and_leg_cap_pause() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let ledger = Ledger::open(&data).unwrap();

    // (a) Late check lifts final step to Verified, followed by solve.paused { reason: "leg_cap" }.
    let sid_done = "s-n11-done";
    create_solve_session(port, &tok, sid_done);
    seed_session(&ledger, sid_done, true, "leg_cap");
    let view_done = get_json(port, &tok, &format!("/api/sessions/{sid_done}/solve/view"));
    assert_eq!(view_done["result_sheet"]["status_line"], "Done", "{view_done}");
    assert_eq!(view_done["run_state"]["state"], "done", "{view_done}");
    assert_eq!(view_done["run_state"]["label"], "Done", "{view_done}");
    assert!(view_done["run_state"]["reason"].is_null(), "{view_done}");
    assert_eq!(view_done["done"]["narrative_stale"], true, "{view_done}");
    assert_eq!(view_done["done"]["narrative_tier"], "unchecked", "{view_done}");

    // (b) Without late check, run_state remains paused on leg_cap.
    let sid_paused = "s-n11-paused";
    create_solve_session(port, &tok, sid_paused);
    seed_session(&ledger, sid_paused, false, "leg_cap");
    let view_paused = get_json(port, &tok, &format!("/api/sessions/{sid_paused}/solve/view"));
    assert_eq!(view_paused["result_sheet"]["status_line"], "Done with open items", "{view_paused}");
    assert_eq!(view_paused["run_state"]["state"], "paused", "{view_paused}");
    assert_eq!(view_paused["run_state"]["reason"], "leg_cap", "{view_paused}");

    // (c) ApprovalNeeded pause is never overridden even when live result_sheet is Done.
    let sid_approval = "s-n11-approval";
    create_solve_session(port, &tok, sid_approval);
    seed_session(&ledger, sid_approval, true, "approval_needed");
    let view_approval = get_json(port, &tok, &format!("/api/sessions/{sid_approval}/solve/view"));
    assert_eq!(view_approval["result_sheet"]["status_line"], "Done", "{view_approval}");
    assert_eq!(view_approval["run_state"]["state"], "paused", "{view_approval}");
    assert_eq!(view_approval["run_state"]["reason"], "approval_needed", "{view_approval}");

    srv.shutdown();
}
