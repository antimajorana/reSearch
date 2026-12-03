//! F1 and F25 regressions for `step_record`: receipt co-citations by superseded or sibling
//! steps must not make a new step Stale, the correction-and-supersede path must lead to a
//! recordable `final_answer`, and a claim-less `final_answer` is refused for `calculate` and `check_derivation`.

use super::*;
use ledger::sha256_hex;
use tempfile::TempDir;

fn setup_env() -> (TempDir, ResearchEnv, Ledger, String) {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&ws).unwrap();
    let ledger = Ledger::open(&data).unwrap();
    let env = ResearchEnv::with_workspace(data, ws).unwrap();
    (tmp, env, ledger, "s-steps-supersede".to_string())
}

fn seed_setup(ledger: &Ledger, sid: &str, task_kind: &str, form: &str) {
    ledger
        .append(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Test problem",
                "task_kind": task_kind,
                "target": { "description": "x", "form": form },
                "roles": {
                    "solver": { "provider": "anthropic", "model": "claude-sonnet-4-6" },
                    "verifier": { "provider": "openai", "model": "gpt-5" }
                },
                "tool_profile": "solve/1",
                "math_sha256": "0".repeat(64),
            }),
        )
        .unwrap();
}

fn seed_sympy(ledger: &Ledger, sid: &str, call_id: &str, exprs: &[(&str, &str)]) {
    ledger
        .append(sid, event_kinds::TOOL_REQUEST, 1, &json!({ "call_id": call_id, "tool": "sympy_eval", "caller": "solver" }))
        .unwrap();
    let inline = serde_json::to_string(&json!({ "value": "ok", "error": null, "process": "solver" })).unwrap();
    let rseq = ledger
        .append(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": call_id, "ok": true, "result": { "inline": inline } }))
        .unwrap();
    for &(name, srepr) in exprs {
        let sha = sha256_hex(srepr.as_bytes());
        ledger.put_blob(srepr.as_bytes()).unwrap();
        ledger
            .append(
                sid,
                event_kinds::SOLVE_EXPR,
                1,
                &json!({
                    "name": name, "version": 1, "srepr_blob": sha.clone(), "srepr_sha256": sha,
                    "latex": name, "str_preview": srepr, "free_symbols": [],
                    "produced_by": { "call_id": call_id, "result_seq": rseq }, "portable": true
                }),
            )
            .unwrap();
    }
}

fn supersede(ledger: &Ledger, sid: &str, entry_id: &str, replaced_by: &str) {
    ledger
        .append(sid, event_kinds::PROOF_SUPERSEDE, 1, &json!({ "entry_id": entry_id, "replaced_by": replaced_by }))
        .unwrap();
}

fn record(env: &ResearchEnv, ledger: &Ledger, sid: &str, args: Value) -> Result<Value, String> {
    run_step_record(env, ledger, sid, "solver", &args)
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
        .unwrap_or_default()
}

#[test]
fn receipt_cited_by_superseded_step_is_not_a_derived_dependency() {
    let (_tmp, env, ledger, sid) = setup_env();
    seed_sympy(&ledger, &sid, "call-A", &[]);
    let e1 = record(&env, &ledger, &sid, json!({
        "entry_type": "symbolic_computation", "summary": "first try", "details": "d",
        "tool_call_refs": ["call-A"]
    }))
    .unwrap();
    assert_eq!(e1["entry_id"], "e-1");
    seed_sympy(&ledger, &sid, "call-B", &[
        ("basel_lhs", "Sum(Pow(Symbol('n'), Integer(-2)), Tuple(Symbol('n'), Integer(1), oo))"),
        ("basel_rhs", "Mul(Rational(1, 6), Pow(pi, Integer(2)))"),
    ]);
    let e2 = record(&env, &ledger, &sid, json!({
        "entry_type": "symbolic_computation", "summary": "redo", "details": "d",
        "tool_call_refs": ["call-B"]
    }))
    .unwrap();
    assert_eq!(e2["entry_id"], "e-2");
    supersede(&ledger, &sid, "e-1", "e-2");

    // The final cites both receipts, but its handles all come from call-B (as in the ledger).
    let fin = record(&env, &ledger, &sid, json!({
        "entry_type": "final_answer", "summary": "Basel", "details": "d",
        "depends_on": ["e-2"], "tool_call_refs": ["call-B", "call-A"],
        "claims": [{ "form": "equation", "lhs": "basel_lhs@1", "rhs": "basel_rhs@1", "relation": "eq" }]
    }))
    .unwrap();
    let derived = ids(&fin["derived_depends_on"]);
    assert!(!derived.contains(&"e-1".to_string()), "superseded e-1 must not be derived: {derived:?}");
    assert_eq!(derived, vec!["e-2".to_string()]);
    let lowered = ids(&fin["badge"]["lowered_by"]);
    assert!(!lowered.contains(&"e-1".to_string()), "badge lowered by superseded e-1: {fin}");
    assert_ne!(fin["effective_tier"], json!("stale"), "{fin}");
}

#[test]
fn correction_then_supersede_leads_to_a_recordable_final_answer() {
    let (_tmp, env, ledger, sid) = setup_env();
    seed_sympy(&ledger, &sid, "c-1", &[
        ("a", "Add(Symbol('x'), Integer(1))"),
        ("b", "Add(Integer(1), Symbol('x'))"),
    ]);
    let claim = json!([{ "form": "equation", "lhs": "a@1", "rhs": "b@1", "relation": "eq" }]);
    record(&env, &ledger, &sid, json!({
        "entry_type": "assumption", "summary": "x real", "details": "d"
    }))
    .unwrap();
    let owner = record(&env, &ledger, &sid, json!({
        "entry_type": "symbolic_computation", "summary": "expand", "details": "d",
        "tool_call_refs": ["c-1"]
    }))
    .unwrap();
    assert_eq!(owner["entry_id"], "e-2");
    let fin = record(&env, &ledger, &sid, json!({
        "entry_type": "final_answer", "summary": "x+1 = 1+x", "details": "d",
        "depends_on": ["e-1"], "tool_call_refs": ["c-1"], "claims": claim
    }))
    .unwrap();
    assert_eq!(fin["entry_id"], "e-3");

    // The correction co-cites c-1 with the final it replaces; its receipt owner is e-2 only.
    let corr = record(&env, &ledger, &sid, json!({
        "entry_type": "correction", "summary": "restate", "details": "d",
        "depends_on": ["e-1"], "tool_call_refs": ["c-1"], "claims": claim
    }))
    .unwrap();
    assert_eq!(corr["entry_id"], "e-4");
    let derived = ids(&corr["derived_depends_on"]);
    assert!(!derived.contains(&"e-3".to_string()), "correction must not depend on the final it replaces: {derived:?}");
    supersede(&ledger, &sid, "e-3", "e-4");

    // The duplicate rule still refuses restating e-4's claims without depending on it.
    let err = record(&env, &ledger, &sid, json!({
        "entry_type": "final_answer", "summary": "again", "details": "d",
        "depends_on": ["e-1"], "tool_call_refs": ["c-1"], "claims": claim
    }))
    .unwrap_err();
    assert!(err.contains("already covered by active step `e-4`") && err.contains("depends_on"), "{err}");
    let err = record(&env, &ledger, &sid, json!({
        "entry_type": "symbolic_computation", "summary": "dup", "details": "d",
        "depends_on": ["e-4"], "tool_call_refs": ["c-1"], "claims": claim
    }))
    .unwrap_err();
    assert!(err.contains("already covered by active step `e-4`"), "{err}");

    // A final_answer that lists the covering correction in `depends_on` may restate it.
    let refin = record(&env, &ledger, &sid, json!({
        "entry_type": "final_answer", "summary": "x+1 = 1+x", "details": "d",
        "depends_on": ["e-4"], "tool_call_refs": ["c-1"], "claims": claim
    }))
    .unwrap();
    assert_eq!(refin["entry_id"], "e-5");
    assert!(!ids(&refin["derived_depends_on"]).contains(&"e-3".to_string()), "{refin}");
}

#[test]
fn claimless_final_answer_is_refused_for_calculate_and_check_derivation() {
    for (kind, form) in [("check_derivation", "per_step_verdict"), ("calculate", "closed_form")] {
        let (_tmp, env, ledger, sid) = setup_env();
        seed_setup(&ledger, &sid, kind, form);
        let state = SolveState::from_events(&ledger.read_session(&sid).unwrap());
        assert!(state.setup.is_some(), "setup payload must parse");
        seed_sympy(&ledger, &sid, "c-1", &[]);
        record(&env, &ledger, &sid, json!({
            "entry_type": "assumption", "summary": "given", "details": "d"
        }))
        .unwrap();
        let err = record(&env, &ledger, &sid, json!({
            "entry_type": "final_answer", "summary": "all steps correct", "details": "prose verdict",
            "depends_on": ["e-1"], "tool_call_refs": ["c-1"]
        }))
        .unwrap_err();
        assert!(err.contains(&format!("`final_answer` requires `claims` for task kind `{kind}`")), "{err}");
        assert!(err.contains("save_expr") && err.contains("entry_type `result`"), "{err}");
        // Nothing was appended: the next step still gets e-2.
        let res = record(&env, &ledger, &sid, json!({
            "entry_type": "result", "summary": "all steps correct", "details": "prose verdict",
            "depends_on": ["e-1"]
        }))
        .unwrap();
        assert_eq!(res["entry_id"], "e-2");
    }
}

#[test]
fn claimless_final_answer_is_accepted_for_prove_with_generic_advice() {
    let (_tmp, env, ledger, sid) = setup_env();
    seed_setup(&ledger, &sid, "prove", "proof");
    seed_sympy(&ledger, &sid, "c-1", &[]);
    record(&env, &ledger, &sid, json!({
        "entry_type": "assumption", "summary": "given", "details": "d"
    }))
    .unwrap();
    let out = record(&env, &ledger, &sid, json!({
        "entry_type": "final_answer", "summary": "QED", "details": "prose proof",
        "depends_on": ["e-1"], "tool_call_refs": ["c-1"]
    }))
    .unwrap();
    assert_eq!(out["own_tier"], "unchecked");
    let reason = out["own_tier_reason"].as_str().expect("claim-less final must explain");
    assert!(!reason.contains("`final_answer` itself must carry"), "{reason}");
    assert!(reason.contains("no `claims`") && reason.contains("save_expr"), "{reason}");
}

#[test]
fn legacy_claimless_final_under_check_derivation_gets_task_specific_advice() {
    // A ledger written before the gate: the final was recorded, then the setup says check_derivation.
    let (_tmp, env, ledger, sid) = setup_env();
    seed_sympy(&ledger, &sid, "c-1", &[]);
    record(&env, &ledger, &sid, json!({
        "entry_type": "assumption", "summary": "given", "details": "d"
    }))
    .unwrap();
    record(&env, &ledger, &sid, json!({
        "entry_type": "final_answer", "summary": "all steps correct", "details": "prose verdict",
        "depends_on": ["e-1"], "tool_call_refs": ["c-1"]
    }))
    .unwrap();
    seed_setup(&ledger, &sid, "check_derivation", "per_step_verdict");
    let state = SolveState::from_events(&ledger.read_session(&sid).unwrap());
    let tier = state.tiers.get("e-2").expect("final has a tier");
    let reason = explain_unchecked_own_tier(&state, "e-2", tier).expect("claim-less final must explain");
    assert!(reason.contains("`final_answer` itself must carry"), "{reason}");
    assert!(reason.contains("task kind `check_derivation`"), "{reason}");
    assert!(reason.contains("stays Unchecked even when every step it depends on is Verified"), "{reason}");
}
