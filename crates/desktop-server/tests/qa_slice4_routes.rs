//! Integration tests for Solve QA slice 4 fixes (QA-44, QA-48, QA-64, QA-65).

mod common;

use common::{raw_http, test_cfg};
use desktop_server::solve_view::build_solve_view;
use desktop_server::start_desktop_server;
use ledger::{Event, Ledger};
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::library::{FulltextRecord, Library, LibraryIds, PaperFlags, PaperRecord};
use research_tools::paper_key::PaperKey;
use research_tools::sandbox::WorkspaceSandbox;
use research_tools::solve_model::{
    compute_entry_sha256, compute_math_sha256, event_kinds, StepEntryType, StepOrigin,
};
use research_tools::solve_status::wording;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tempfile::TempDir;

fn ev(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        session: "s-qa44".into(),
        seq,
        ts_ms: (seq as i64) * 100,
        kind: kind.into(),
        schema_version: 1,
        payload,
        prev_hash: "0".repeat(64),
        event_hash: "a".repeat(64),
    }
}

fn minimal_setup() -> Value {
    let math_sha = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    json!({
        "revision": 1, "statement": "Compute sum.", "task_kind": "calculate",
        "target": { "description": "2", "form": "closed_form" },
        "done": [], "conventions": "", "symbols": [], "dimensions": {},
        "assumptions": [], "sources": [],
        "roles": {
            "solver": { "provider": "", "model": "" },
            "verifier": { "provider": "", "model": "" }
        },
        "tool_profile": event_kinds::SOLVE_TOOL_PROFILE_V1,
        "math_sha256": math_sha
    })
}

fn create_solve_session(port: u16, tok: &str, sid: &str) {
    let auth = [("X-ReSearch-Token", tok)];
    let body = serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &auth, &body);
    assert_eq!(st, 200, "create solve session failed: {}", String::from_utf8_lossy(&raw));
}

#[test]
fn qa44_paused_approval_needed_distinguishes_denied_from_pending() {
    let events = vec![
        ev(1, event_kinds::SOLVE_STARTED, json!({})),
        ev(2, event_kinds::SOLVE_SETUP, minimal_setup()),
        ev(3, event_kinds::SOLVE_PAUSED, json!({
            "reason": "approval_needed", "leg": 1, "turn": 1, "model_calls_used": 1, "open_items": []
        })),
    ];

    let view_denied = build_solve_view(&events, false, json!({}), json!({ "pending_approvals": [] }), true);
    assert_eq!(view_denied["run_state"]["state"], "paused");
    assert_eq!(view_denied["run_state"]["label"], "Paused");
    assert_eq!(view_denied["run_state"]["reason"], "approval_needed");

    let view_waiting = build_solve_view(
        &events,
        false,
        json!({}),
        json!({ "pending_approvals": [{ "id": "ap-1" }] }),
        true,
    );
    assert_eq!(view_waiting["run_state"]["state"], "waiting");
    assert_eq!(view_waiting["run_state"]["label"], "Waiting for you");
}

#[test]
fn qa48_attach_source_binds_target_entry_validates_404_and_preserves_anticheat() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let port = srv.addr.port();
    let tok = srv.info.token.clone();
    let auth = [("X-ReSearch-Token", tok.as_str())];

    let sid = "s-qa48";
    create_solve_session(port, &tok, sid);
    let ledger = Ledger::open(&data_dir).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &minimal_setup()).unwrap();

    // Seed library paper for pre-ingest 404 check.
    let lib_text = b"Line 1\nLibrary lemma holds for x > 0.\nLine 3\n";
    let blob_sha = ledger.put_blob(lib_text).unwrap();
    let key = PaperKey::parse("arxiv:2501.00099").unwrap();
    let lib = Library::open(&data_dir).unwrap();
    lib.upsert_paper(&PaperRecord {
        key: key.clone(),
        ids: LibraryIds { arxiv: Some("2501.00099".into()), ..Default::default() },
        title: "Test Paper".into(),
        authors: vec!["A. Author".into()],
        year: Some(2025),
        abstract_text: String::new(),
        bibtex: String::new(),
        flags: PaperFlags::default(),
        first_seen_ms: 1,
        last_seen_ms: 1,
    }).unwrap();
    lib.upsert_fulltext(&FulltextRecord {
        key, version: Some("v1".into()), raw_blob: Some(blob_sha), format: "tex".into(),
        bytes: lib_text.len() as u64, origin: "library".into(), fetched_ms: 1,
        file_path: None, file_size: None, file_mtime_ms: None, file_sha256: None,
    }).unwrap();

    // Seed ingested source + two Derivation steps: e-1 (user-attached) and e-2 (model-authored quote).
    let sandbox = WorkspaceSandbox::new(&data_dir, None);
    let mtx = Mutex::new(Ledger::open(&data_dir).unwrap());
    let src_bytes = b"Line 1\nTheorem 2.1: the series converges.\nLine 3\n";
    let ing = ingest_bytes(&sandbox, &mtx, &IngestRequest {
        session_id: sid, file_name: "paper.tex", origin: "upload:paper.tex",
        raw_bytes: src_bytes, source_id_hint: Some("src-qa48"),
        section_filter: None, title: Some("QA48 Paper"),
    }).unwrap();

    for (eid, summary) in [("e-1", "User-cited derivation"), ("e-2", "Model-cited derivation")] {
        let sha = compute_entry_sha256(None, summary, "details");
        ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
            "entry_id": eid, "entry_type": StepEntryType::Derivation.as_str(),
            "summary": summary, "details": "details", "depends_on": [],
            "origin": StepOrigin::Solver, "entry_sha256": sha,
        })).unwrap();
    }

    // 1. Unknown entry_id returns 404 BEFORE ingesting library source or appending quote.
    let count_before_404 = ledger.read_session(sid).unwrap().len();
    let bad_entry_req = serde_json::to_vec(&json!({
        "library_key": "arxiv:2501.00099", "start_line": 2, "end_line": 2,
        "quote": "Library lemma holds for x > 0.", "entry_id": "e-missing"
    })).unwrap();
    let (st, _, _) = raw_http(port, "POST", "/api/sessions/s-qa48/solve/attach-source", &auth, &bad_entry_req);
    assert_eq!(st, 404);
    assert_eq!(ledger.read_session(sid).unwrap().len(), count_before_404);

    // 2. Valid attach-source with entry_id on Derivation e-1 binds source_ref and upgrades to Found.
    let ok_req = serde_json::to_vec(&json!({
        "source_id": ing.source_id, "start_line": 2, "end_line": 2,
        "quote": "Theorem 2.1: the series converges.", "entry_id": "e-1"
    })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions/s-qa48/solve/attach-source", &auth, &ok_req);
    assert_eq!(st, 200, "attach-source failed: {}", String::from_utf8_lossy(&raw));
    let val: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(val["ok"], true);

    let evs = ledger.read_session(sid).unwrap();
    let eq_ev = evs.iter().rev().find(|e| e.kind == event_kinds::EVIDENCE_QUOTE).expect("evidence.quote");
    assert_eq!(eq_ev.payload["by"], "user");
    assert_eq!(eq_ev.payload["target_entry_id"], "e-1");

    let step_e1 = val["view"]["steps"].as_array().unwrap().iter()
        .find(|s| s["entry_id"] == "e-1").expect("e-1 in view.steps");
    assert_eq!(step_e1["source_ref"], val["quote_ref"]);
    assert_eq!(step_e1["badge"]["effective"], "cited");
    assert_eq!(step_e1["badge"]["label"], wording::BADGE_CITED);

    // 3. Anti-cheat: model-authored evidence.quote (no by: "user") on Derivation e-2 stays Unchecked.
    let file_sha = ledger::sha256_hex(src_bytes);
    let q_sha = research_tools::quote_core::quote_sha256("Theorem 2.1: the series converges.");
    ledger.append_with_hash(sid, event_kinds::EVIDENCE_QUOTE, 1, &json!({
        "source_id": ing.source_id, "path": ing.files[0],
        "start_line": 2, "end_line": 2,
        "file_sha256": file_sha, "quote_sha256": q_sha,
        "quote": "Theorem 2.1: the series converges.",
        "excerpt": "Theorem 2.1: the series converges.",
        "source_seq": 1, "caller": "solver", "target_entry_id": "e-2",
    })).unwrap();
    let (st, _, view_raw) = raw_http(port, "GET", "/api/sessions/s-qa48/solve/view", &auth, b"");
    assert_eq!(st, 200);
    let view: Value = serde_json::from_slice(&view_raw).unwrap();
    let step_e2 = view["steps"].as_array().unwrap().iter()
        .find(|s| s["entry_id"] == "e-2").expect("e-2 in view.steps");
    assert_eq!(step_e2["source_ref"], Value::Null, "non-user quote must not bind source_ref");
    assert_ne!(step_e2["badge"]["effective"], "cited");
    assert_ne!(step_e2["badge"]["label"], wording::BADGE_CITED);
    assert_eq!(step_e2["badge"]["effective"], "unchecked");

    // 4. Superseded target step returns 409 conflict.
    ledger.append_with_hash(sid, event_kinds::PROOF_SUPERSEDE, 1, &json!({
        "entry_id": "e-2", "replaced_by": "e-1"
    })).unwrap();
    let sup_req = serde_json::to_vec(&json!({
        "source_id": ing.source_id, "start_line": 2, "end_line": 2,
        "quote": "Theorem 2.1: the series converges.", "entry_id": "e-2"
    })).unwrap();
    let (st, _, _) = raw_http(port, "POST", "/api/sessions/s-qa48/solve/attach-source", &auth, &sup_req);
    assert_eq!(st, 409);

    // 5. User-attached source on an already-Verified step preserves Tier::Verified while binding source_ref.
    let math_sha = minimal_setup()["math_sha256"].as_str().unwrap().to_string();
    let sym_seq = ledger.append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({
        "call_id": "c-v", "tool": "sympy_eval", "ok": true, "result": { "value": "0", "error": null, "process": "solver" }
    })).unwrap().seq;
    for (name, sha) in [("L", "sha-l"), ("R", "sha-r")] {
        ledger.append_with_hash(sid, event_kinds::SOLVE_EXPR, 1, &json!({
            "name": name, "version": 1, "srepr_blob": format!("b-{name}"), "srepr_sha256": sha,
            "latex": name, "str_preview": name, "free_symbols": [],
            "produced_by": { "call_id": "c-v", "result_seq": sym_seq }, "portable": true
        })).unwrap();
    }
    let claims = vec![research_tools::solve_model::Claim {
        form: research_tools::solve_model::ClaimForm::Equation,
        lhs: research_tools::solve_model::HandleRef::new("L", 1).unwrap(),
        rhs: research_tools::solve_model::HandleRef::new("R", 1).unwrap(),
        relation: research_tools::solve_model::ClaimRelation::Eq,
        order: None, domain: None, how: None,
    }];
    let claim_sha = research_tools::solve_model::compute_claim_sha256(&claims, |h| {
        Some(if h.name == "L" { "sha-l" } else { "sha-r" })
    }).unwrap();
    let esha = compute_entry_sha256(Some(&claim_sha), "Verified step", "details");
    ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-3", "entry_type": StepEntryType::Derivation.as_str(),
        "summary": "Verified step", "details": "details", "depends_on": [],
        "claims": claims, "claim_sha256": claim_sha, "entry_sha256": esha,
        "origin": StepOrigin::Solver,
    })).unwrap();
    let chk_seq = ledger.append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({
        "call_id": "c-chk-v1", "tool": "check_run", "ok": true, "process": "check"
    })).unwrap().seq;
    ledger.append_with_hash(sid, event_kinds::SOLVE_CHECK, 1, &json!({
        "check_id": "chk-v1", "claim_sha256": claim_sha, "claim_index": 0,
        "entry_id": "e-3", "math_sha256": math_sha, "name": "identity_symbolic",
        "registry_sha256": "reg-1", "params": {}, "outcome": "pass",
        "asked_by": "host", "receipt": { "call_id": "c-chk-v1", "result_seq": chk_seq },
        "evidence": { "residual": "0" }, "evidence_sha256": "ev-v1"
    })).unwrap();
    let ver_req = serde_json::to_vec(&json!({
        "source_id": ing.source_id, "start_line": 2, "end_line": 2,
        "quote": "Theorem 2.1: the series converges.", "entry_id": "e-3"
    })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions/s-qa48/solve/attach-source", &auth, &ver_req);
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));
    let v_val: Value = serde_json::from_slice(&raw).unwrap();
    let step_e3 = v_val["view"]["steps"].as_array().unwrap().iter()
        .find(|s| s["entry_id"] == "e-3").expect("e-3 in view.steps");
    assert_eq!(step_e3["source_ref"], v_val["quote_ref"]);
    assert_eq!(step_e3["badge"]["effective"], "verified");
    assert_eq!(step_e3["badge"]["label"], wording::BADGE_VERIFIED);
    srv.shutdown();
}

#[test]
fn qa64_and_qa65_writeup_error_and_continue_provider_error_wording() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let port = srv.addr.port();
    let tok = srv.info.token.clone();
    let auth = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let sid = "s-qa64-65";
    create_solve_session(port, &tok, sid);
    let ledger = Ledger::open(&data_dir).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &minimal_setup()).unwrap();

    // QA-64: writeup on Solve session with only setup returns clear message without `solve.done`.
    let wu_err = export::writeup_solve::build_solve_writeup(&data_dir, sid).unwrap_err();
    assert!(wu_err.contains("Solve write-up requires a final answer or completed result."), "{wu_err}");
    assert!(!wu_err.contains("solve.done"), "{wu_err}");
    let (st, _, raw) = raw_http(port, "GET", "/api/sessions/s-qa64-65/writeup?format=tex", &auth, b"");
    assert_eq!(st, 400, "{}", String::from_utf8_lossy(&raw));
    let wu_json: Value = serde_json::from_slice(&raw).unwrap();
    let route_err = wu_json["error"].as_str().unwrap();
    assert!(route_err.contains("Solve write-up requires a final answer or completed result."), "{route_err}");
    assert!(!route_err.contains("solve.done"), "{route_err}");

    // QA-65: continue with no connected provider returns Solve-specific error without legacy strings.
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions/s-qa64-65/solve/continue", &auth, b"{}");
    assert_eq!(st, 400, "{}", String::from_utf8_lossy(&raw));
    let cont_json: Value = serde_json::from_slice(&raw).unwrap();
    let cont_err = cont_json["error"].as_str().unwrap();
    assert!(cont_err.contains("Solve needs a connected model provider"), "{cont_err}");
    for forbidden in ["Proof Narrator", "Explain", "claude-cli", "antigravity"] {
        assert!(!cont_err.contains(forbidden), "unexpected `{forbidden}` in `{cont_err}`");
    }
    srv.shutdown();
}
