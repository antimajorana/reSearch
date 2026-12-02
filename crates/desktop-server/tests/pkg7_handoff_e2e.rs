//! Loopback HTTP E2E tests for Lesson 5 (Structured Mode-to-Mode Handoffs):
//! 1. Investigate -> Solve full lifecycle: packet -> handoff -> read-only GET /solve/view (H4)
//!    -> POST /solve/setup -> seeded `evidence.quote` + `reference_lookup` (`Cited`, never `Verified`)
//!    -> `FinalAnswer` + `solve.done` -> `result_sheet.rests_on.cited` & `result_sheet.cited_inputs`;
//! 2. Explore -> Solve citations hand-off: `POST /idea/citations-to-solve` and `POST /idea/handoff`
//!    (`citations_to_solve`), F4 matched vs forged quote handling, setup seeding & revision-2 idempotency;
//! 3. Rule 2 (`deny_unknown_fields` rejects smuggled `tier`/`badge`/`verdict` with HTTP 400 on all
//!    four hand-off/setup routes) and F4 guard rejecting fabricated `QuoteRef` in `cited_premises`.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::idea::{EVENT_IDEA_CANDIDATES, EVENT_IDEA_PAPER};
use desktop_server::start_desktop_server;
use ledger::{sha256_hex, Ledger};
use research_tools::quote_core::{quote_sha256, EVIDENCE_QUOTE_EVENT};
use research_tools::solve_model::{compute_entry_sha256, event_kinds, StepEntryType, StepOrigin};
use research_tools::solve_status::wording;
use research_tools::{ingest_bytes, IngestRequest, WorkspaceSandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use tempfile::TempDir;

const TEX_PAPER: &str = r#"\documentclass{article}
\begin{document}
\section{Setup}\label{sec:setup}
\begin{definition}[Kernel]\label{def:kernel}
For $\alpha > 0$, define $K_\alpha(x) = \exp(-\alpha x)$ on $[0, \infty)$.
\end{definition}

\begin{assumption}[Positivity]\label{asm:pos}
Assume $\alpha > 0$ under Definition~\ref{def:kernel}.
\end{assumption}

\begin{theorem}[Toy Integral]\label{thm:toy}
Under Definition~\ref{def:kernel} and Assumption~\ref{asm:pos}, $\int_0^\infty K_\alpha(x)\,dx = 1/\alpha$.
\end{theorem}
\end{document}
"#;

fn post_json(port: u16, path: &str, tok: &str, payload: &Value) -> (u16, Value) {
    let body = serde_json::to_vec(payload).unwrap();
    let (st, _, raw) = raw_http(port, "POST", path, &[("X-ReSearch-Token", tok)], &body);
    let parsed = serde_json::from_slice::<Value>(&raw)
        .unwrap_or_else(|_| json!({ "_raw": String::from_utf8_lossy(&raw).to_string() }));
    (st, parsed)
}

fn get_json(port: u16, path: &str, tok: &str) -> (u16, Value) {
    let (st, _, raw) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    let parsed = serde_json::from_slice::<Value>(&raw)
        .unwrap_or_else(|_| json!({ "_raw": String::from_utf8_lossy(&raw).to_string() }));
    (st, parsed)
}

fn seed_explore_with_source(
    data_dir: &Path,
    port: u16,
    tok: &str,
    sid: &str,
    with_quote: bool,
) -> (String, String, String, Option<String>) {
    let (st, res) = post_json(
        port, "/api/sessions", tok,
        &json!({ "id": sid, "mode": "explore", "offline": true, "text": "Linear Lanczos growth in free Majorana chains." }),
    );
    assert_eq!(st, 200, "create explore session failed: {res}");

    let source_id = "src-exp-1";
    let rel_path = format!("{source_id}/paper.tex");
    let source_text = concat!(
        "Line 1: Introduction to Krylov complexity.\n",
        "Line 2: Lanczos coefficients grow linearly in the free Majorana chain.\n",
        "Line 3: Open question on projective monitoring.\n",
    );
    let full = data_dir.join("sessions").join(sid).join("sources").join(source_id).join("paper.tex");
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(&full, source_text).unwrap();
    let file_hash = sha256_hex(source_text.as_bytes());

    let ledger = Ledger::open_existing(data_dir).unwrap();
    let src_seq = ledger.append(sid, "source.ingested", 1, &json!({
        "source_id": source_id, "kind": "tex", "primary_path": rel_path, "files": [rel_path],
        "files_sha256": { rel_path.clone(): file_hash.clone() }, "file_sha256": file_hash.clone(), "bytes": source_text.len(),
    })).unwrap();
    ledger.append(sid, EVENT_IDEA_CANDIDATES, 1, &json!({
        "round": 1,
        "candidates": [{ "key": "arxiv:2405.01111", "title": "Krylov Growth", "ids": { "arxiv": "2405.01111" }, "version": "v1" }]
    })).unwrap();
    ledger.append(sid, EVENT_IDEA_PAPER, 1, &json!({
        "key": "arxiv:2405.01111", "status": "read_full", "source_id": source_id, "version": "v1"
    })).unwrap();

    let quote_text = "Lanczos coefficients grow linearly in the free Majorana chain.";
    let ev_id = with_quote.then(|| {
        let xe_seq = ledger.append(sid, EVIDENCE_QUOTE_EVENT, 1, &json!({
            "source_id": source_id, "path": rel_path, "start_line": 2, "end_line": 2,
            "file_sha256": file_hash, "quote_sha256": quote_sha256(quote_text),
            "quote": quote_text, "excerpt": source_text, "source_seq": src_seq,
            "caller": "host:idea:read", "paper_key": "arxiv:2405.01111",
            "role": "states_result", "subclaim_ids": ["sc-1"], "gist": "Free chain exhibits linear Lanczos growth."
        })).unwrap();
        format!("xe-{xe_seq}")
    });
    (rel_path, file_hash, quote_text.to_string(), ev_id)
}

#[test]
fn pkg7_investigate_to_solve_result_sheet_e2e() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let inv_id = "s-pkg7-inv";
    let (st, res) = post_json(port, "/api/sessions", &tok, &json!({ "id": inv_id, "mode": "investigate" }));
    assert_eq!(st, 200, "create investigate failed: {res}");

    let sandbox = WorkspaceSandbox::new(&data_dir, None);
    let ledger_mtx = Mutex::new(Ledger::open_existing(&data_dir).unwrap());
    let ing = ingest_bytes(&sandbox, &ledger_mtx, &IngestRequest {
        session_id: inv_id, file_name: "paper.tex", origin: "upload:paper.tex",
        raw_bytes: TEX_PAPER.as_bytes(), source_id_hint: Some("src-toy"),
        section_filter: None, title: Some("Toy Integral Paper"),
    }).expect("ingest tex");
    drop(ledger_mtx);

    let (st_sk, sk_res) = post_json(
        port, &format!("/api/sessions/{inv_id}/investigation/skeleton"), &tok,
        &json!({ "source_id": ing.source_id, "paper_key": "arxiv:2401.00001", "version": "v1", "pin": true }),
    );
    assert_eq!(st_sk, 200, "skeleton build failed: {sk_res}");
    let thm_tag = sk_res["skeleton"]["nodes"].as_array().unwrap().iter()
        .find(|n| n["kind"] == "theorem").and_then(|n| n["tag"].as_str()).expect("theorem tag").to_string();

    let (st_pkt, pkt_res) = post_json(
        port, &format!("/api/sessions/{inv_id}/investigation/handoff-packet"), &tok,
        &json!({ "action": "derive_solve", "tag": thm_tag }),
    );
    assert_eq!(st_pkt, 200, "handoff-packet failed: {pkt_res}");
    let (st_ho, ho_res) = post_json(port, &format!("/api/sessions/{inv_id}/handoff"), &tok, &pkt_res);
    assert_eq!(st_ho, 201, "handoff create failed: {ho_res}");
    let solve_child = ho_res["session_id"].as_str().unwrap().to_string();
    assert_eq!(ho_res["mode"], "solve");
    assert_eq!(ho_res["receipt"]["quotes_dropped"], 0);
    assert!(ho_res["receipt"]["quotes_matched"].as_u64().unwrap() >= 1);

    let ledger = Ledger::open_existing(&data_dir).unwrap();
    let initial_events = ledger.read_session(&solve_child).unwrap();
    let initial_kinds: Vec<&str> = initial_events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(initial_kinds, vec!["source.ingested", "handoff.packet", "solve.started"]);
    let head_before_get = initial_events.last().unwrap().event_hash.clone();

    // H4 read-only inspection BEFORE setup: GET /solve/view & POST /solve/prefill write ZERO events.
    let (st_v0, v0) = get_json(port, &format!("/api/sessions/{solve_child}/solve/view"), &tok);
    assert_eq!(st_v0, 200, "GET /solve/view before setup failed: {v0}");
    let inherited = &v0["inherited_premises"];
    assert_eq!(inherited["heading"], "Premises from Investigate");
    assert_eq!(inherited["from_mode"], "investigate");
    assert_eq!(inherited["quotes_dropped"], 0);
    let prem_arr = inherited["premises"].as_array().unwrap();
    assert!(!prem_arr.is_empty());
    assert!(prem_arr.iter().all(|p| p["status"] == "cited" && p["badge_label"] == wording::BADGE_CITED));
    assert!(!inherited.to_string().to_ascii_lowercase().contains("verified"));

    let (st_pf, pf_res) = post_json(
        port, &format!("/api/sessions/{solve_child}/solve/prefill"), &tok,
        &json!({ "statement": ho_res["prefill"]["statement"] }),
    );
    assert_eq!(st_pf, 200, "POST /solve/prefill failed: {pf_res}");
    assert_eq!(pf_res["inherited_premises"]["heading"], "Premises from Investigate");

    let after_ro = ledger.read_session(&solve_child).unwrap();
    assert_eq!(after_ro.len(), initial_events.len(), "H4: GET/prefill must not write to child ledger");
    assert_eq!(after_ro.last().unwrap().event_hash, head_before_get);

    // Submit POST /solve/setup -> seeds evidence.quote + reference_lookup (Cited, never Verified).
    let (st_setup, setup_res) = post_json(
        port, &format!("/api/sessions/{solve_child}/solve/setup"), &tok,
        &json!({
            "statement": ho_res["prefill"]["statement"], "task_kind": ho_res["prefill"]["task_kind"],
            "target": ho_res["prefill"]["target"], "conventions": ho_res["prefill"]["conventions"],
            "origin": ho_res["prefill"]["origin"],
        }),
    );
    assert_eq!(st_setup, 200, "POST /solve/setup failed: {setup_res}");
    let cited_ids: Vec<String> = setup_res["cited_entry_ids"].as_array().unwrap().iter()
        .filter_map(|v| v.as_str().map(str::to_string)).collect();
    assert!(!cited_ids.is_empty(), "setup must seed cited_entry_ids: {setup_res}");
    assert!(setup_res["dropped_quotes"].as_array().unwrap().is_empty());

    let post_setup_events = ledger.read_session(&solve_child).unwrap();
    assert!(post_setup_events.iter().any(|e| e.kind == EVIDENCE_QUOTE_EVENT));
    let first_cited_id = cited_ids[0].clone();
    let seeded_step = setup_res["view"]["steps"].as_array().unwrap().iter()
        .find(|s| s["entry_id"] == first_cited_id).expect("seeded cited step");
    assert_eq!(wording::BADGE_CITED, "Found");
    assert_eq!(seeded_step["entry_type"], "reference_lookup");
    assert_eq!(seeded_step["badge"]["own"], "cited");
    assert_eq!(seeded_step["badge"]["label"], "Found");
    assert_ne!(seeded_step["badge"]["label"], "Verified");

    let ci_setup = setup_res["view"]["result_sheet"]["cited_inputs"].as_array().unwrap();
    assert!(ci_setup.iter().any(|ci| {
        ci["entry_id"] == first_cited_id && ci["badge_label"] == "Found"
            && ci["origin_mode"] == "investigate" && ci["source_id"] == ing.source_id
            && ci["start_line"].as_u64().unwrap_or(0) >= 1
    }));

    // Append FinalAnswer depending on seeded cited step + solve.done -> verify result_sheet end-to-end.
    let (final_id, final_summary, final_details) = ("e-99", "Final integral equals 1/alpha", "Follows from cited premise.");
    ledger.append_with_hash(&solve_child, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": final_id, "entry_type": StepEntryType::FinalAnswer.as_str(),
        "summary": final_summary, "details": final_details, "depends_on": [first_cited_id],
        "origin": StepOrigin::Solver, "entry_sha256": compute_entry_sha256(None, final_summary, final_details),
    })).unwrap();
    ledger.append_with_hash(&solve_child, event_kinds::SOLVE_DONE, 1, &json!({
        "final_entry_id": final_id, "own_tier": "unchecked", "effective_tier": "unchecked",
        "criteria": [], "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
        "status": "finished_open_items", "model_calls": { "solver": 0, "verifier": 0, "workers": 0 }
    })).unwrap();

    let (st_final, final_view) = get_json(port, &format!("/api/sessions/{solve_child}/solve/view"), &tok);
    assert_eq!(st_final, 200, "final GET /solve/view failed: {final_view}");
    let rests_on_cited = final_view["result_sheet"]["rests_on"]["cited"].as_array().unwrap();
    assert!(rests_on_cited.iter().any(|v| v.as_str() == Some(first_cited_id.as_str())));
    let matched_ci = final_view["result_sheet"]["cited_inputs"].as_array().unwrap().iter()
        .find(|ci| ci["entry_id"] == first_cited_id).expect("cited entry in final cited_inputs");
    assert_eq!(matched_ci["source_id"], ing.source_id);
    assert!(matched_ci["path"].as_str().unwrap().contains("paper.tex"));
    assert!(matched_ci["start_line"].as_u64().unwrap() >= 1);
    assert!(matched_ci["evidence_seq"].as_u64().is_some());
    assert_eq!(matched_ci["badge_label"], "Found");
}

#[test]
fn pkg7_explore_citations_to_solve_e2e() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let empty_exp = "s-pkg7-exp-empty";
    let _ = seed_explore_with_source(&data_dir, port, &tok, empty_exp, false);
    let (st_empty, empty_res) = post_json(port, &format!("/api/sessions/{empty_exp}/idea/citations-to-solve"), &tok, &json!({}));
    assert_eq!(st_empty, 400, "empty citations must return 400: {empty_res}");

    let exp_id = "s-pkg7-exp";
    let (rel_path, file_hash, good_quote, xe_id_opt) = seed_explore_with_source(&data_dir, port, &tok, exp_id, true);
    let xe_id = xe_id_opt.unwrap();

    // Send: (1) evidence-backed citation, (2) live-shape Explore chat citation (no quote/hash/evidence_id),
    // and (3) forged citation that F4 must drop.
    let (st_c2s, c2s_res) = post_json(
        port, &format!("/api/sessions/{exp_id}/idea/citations-to-solve"), &tok,
        &json!({
            "title": "Check Lanczos linear growth",
            "statement": "Compute b_n for the free Majorana chain.",
            "citations": [
                {
                    "evidence_id": xe_id, "source_id": "src-exp-1", "path": rel_path,
                    "start_line": 2, "end_line": 2, "quote": good_quote,
                    "paper_key": "arxiv:2405.01111", "label": "Linear growth result"
                },
                {
                    "source_id": "src-exp-1", "path": rel_path,
                    "start_line": 3, "end_line": 3,
                    "paper_key": "arxiv:2405.01111"
                },
                {
                    "source_id": "src-exp-1", "path": rel_path, "start_line": 1, "end_line": 1,
                    "file_sha256": file_hash, "quote": "Completely fabricated line not in paper.tex.",
                    "label": "Forged claim"
                }
            ]
        }),
    );
    assert_eq!(st_c2s, 201, "citations-to-solve failed: {c2s_res}");
    assert_eq!(c2s_res["mode"], "solve");
    assert_eq!(c2s_res["receipt"]["quotes_matched"], 2);
    assert!(c2s_res["receipt"]["quotes_dropped"].as_u64().unwrap() >= 1);
    let solve_child = c2s_res["session_id"].as_str().unwrap().to_string();

    let ledger = Ledger::open_existing(&data_dir).unwrap();
    let child_kinds: Vec<String> = ledger.read_session(&solve_child).unwrap().into_iter().map(|e| e.kind).collect();
    assert_eq!(child_kinds, vec!["source.ingested", "handoff.packet", "solve.started"]);

    // Also verify POST /idea/handoff with action: "citations_to_solve".
    let (st_alt, alt_res) = post_json(
        port, &format!("/api/sessions/{exp_id}/idea/handoff"), &tok,
        &json!({ "action": "citations_to_solve", "evidence_ids": [xe_id] }),
    );
    assert_eq!(st_alt, 201, "idea/handoff citations_to_solve failed: {alt_res}");
    assert_eq!(alt_res["receipt"]["quotes_matched"], 1);
    assert_eq!(alt_res["receipt"]["quotes_dropped"], 0);

    // Submit POST /solve/setup rev 1 -> evidence + live-shape quotes become Cited ("Found"), forged stays Given.
    let setup_rev1 = json!({
        "statement": "Compute b_n for the free Majorana chain.", "task_kind": "calculate",
        "target": { "description": "Closed form for b_n", "form": "closed_form" },
        "conventions": "Natural units hbar = 1.", "origin": c2s_res["prefill"]["origin"],
    });
    let (st_s1, s1) = post_json(port, &format!("/api/sessions/{solve_child}/solve/setup"), &tok, &setup_rev1);
    assert_eq!(st_s1, 200, "setup rev 1 failed: {s1}");
    assert_eq!(s1["view"]["inherited_premises"]["heading"], "Premises from Explore");
    assert!(s1["view"]["inherited_premises"]["quotes_dropped"].as_u64().unwrap() >= 1);

    let cited_rev1: Vec<String> = s1["cited_entry_ids"].as_array().unwrap().iter()
        .map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(cited_rev1.len(), 2, "both evidence and live-shape citations must seed: {s1}");

    let steps = s1["view"]["steps"].as_array().unwrap();
    let cited_steps: Vec<&Value> = steps.iter().filter(|s| s["badge"]["own"] == "cited").collect();
    assert_eq!(cited_steps.len(), 2);
    for cs in &cited_steps {
        assert_eq!(cs["entry_type"], "reference_lookup");
        assert_eq!(cs["badge"]["label"], "Found");
        assert_ne!(cs["badge"]["label"], "Verified");
    }
    let live_step = cited_steps.iter()
        .find(|s| s["source_ref"]["start_line"] == 3 && s["source_ref"]["end_line"] == 3)
        .expect("live-shape chat citation must survive F4 into Solve as Tier::Cited");
    assert_eq!(live_step["source_ref"]["source_id"], "src-exp-1");
    assert_eq!(live_step["source_ref"]["path"], rel_path);
    assert_eq!(live_step["badge"]["label"], "Found");

    let forged_step = steps.iter()
        .find(|s| s["summary"].as_str().unwrap_or("").contains("Forged claim"))
        .expect("forged item downgraded to Given assumption");
    assert_eq!(forged_step["entry_type"], "assumption");
    assert_eq!(forged_step["badge"]["own"], "given");
    assert!(forged_step["source_ref"].is_null());

    let ci_arr = s1["view"]["result_sheet"]["cited_inputs"].as_array().unwrap();
    assert_eq!(ci_arr.len(), 2);
    assert_eq!(ci_arr[0]["badge_label"], "Found");
    assert_ne!(ci_arr[0]["badge_label"], "Verified");
    assert!(ci_arr.iter().all(|ci| ci["origin_mode"] == "explore" && ci["badge_label"] == "Found"));
    assert!(ci_arr.iter().any(|ci| ci["start_line"] == 2));
    assert!(ci_arr.iter().any(|ci| ci["start_line"] == 3 && ci["source_id"] == "src-exp-1" && ci["path"] == rel_path));
    assert_eq!(ledger.read_session(&solve_child).unwrap().iter().filter(|e| e.kind == EVIDENCE_QUOTE_EVENT).count(), 2);

    // Setup revision 2 -> idempotent: no duplicate cited entries, originals not superseded.
    let setup_rev2 = json!({
        "statement": "Compute b_n for the free Majorana chain (rev 2).", "task_kind": "calculate",
        "target": { "description": "Closed form for b_n", "form": "closed_form" },
        "conventions": "Natural units hbar = 1, PBC.", "origin": c2s_res["prefill"]["origin"],
    });
    let (st_s2, s2) = post_json(port, &format!("/api/sessions/{solve_child}/solve/setup"), &tok, &setup_rev2);
    assert_eq!(st_s2, 200, "setup rev 2 failed: {s2}");
    let cited_rev2: Vec<String> = s2["cited_entry_ids"].as_array().unwrap().iter()
        .map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(cited_rev2, cited_rev1);
    for cid in &cited_rev1 {
        let step_after_rev2 = s2["view"]["steps"].as_array().unwrap().iter()
            .find(|s| s["entry_id"] == *cid).expect("cited entry present after rev 2");
        assert!(step_after_rev2["superseded_by"].is_null());
    }
    assert_eq!(ledger.read_session(&solve_child).unwrap().iter().filter(|e| e.kind == EVIDENCE_QUOTE_EVENT).count(), 2);
}

#[test]
fn pkg7_rule2_and_f4_guard_rejects_smuggled_fields_and_fabricated_quotes() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let (inv_id, exp_id, solve_id) = ("s-guard-inv", "s-guard-exp", "s-guard-solve");
    assert_eq!(post_json(port, "/api/sessions", &tok, &json!({ "id": inv_id, "mode": "investigate" })).0, 200);
    let (rel_path, file_hash, good_quote, _) = seed_explore_with_source(&data_dir, port, &tok, exp_id, true);
    assert_eq!(post_json(port, "/api/sessions", &tok, &json!({ "id": solve_id, "mode": "solve" })).0, 200);

    // 1. Rule 2: smuggled `tier`/`badge`/`verdict` -> HTTP 400 on all four routes, plus simultaneous action+kind.
    assert_eq!(
        post_json(
            port, &format!("/api/sessions/{exp_id}/idea/handoff"), &tok,
            &json!({ "action": "citations_to_solve", "kind": "unexpected", "citations": [{ "source_id": "src-exp-1", "path": rel_path, "start_line": 2, "end_line": 2, "quote": good_quote }] }),
        ).0,
        400,
    );
    for forbidden in ["tier", "badge", "verdict"] {
        let mut pkt = json!({
            "from": { "session": inv_id, "mode": "investigate", "id": "n-1" },
            "target_mode": "solve", "title": "Smuggled test",
            "statement": { "text": "x = 1", "quotes": [] },
            "ask": { "kind": "solve", "fields": { "task_kind": "prove", "target": { "description": "prove x = 1", "form": "proof" } } }
        });
        pkt.as_object_mut().unwrap().insert(forbidden.into(), json!("verified"));
        assert_eq!(post_json(port, &format!("/api/sessions/{inv_id}/handoff"), &tok, &json!({ "packet": pkt })).0, 400);

        let mut c2s_top = json!({ "citations": [{ "source_id": "src-exp-1", "path": rel_path, "start_line": 2, "end_line": 2, "quote": good_quote }] });
        c2s_top.as_object_mut().unwrap().insert(forbidden.into(), json!("verified"));
        assert_eq!(post_json(port, &format!("/api/sessions/{exp_id}/idea/citations-to-solve"), &tok, &c2s_top).0, 400);

        let mut cite_obj = json!({ "source_id": "src-exp-1", "path": rel_path, "start_line": 2, "end_line": 2, "quote": good_quote });
        cite_obj.as_object_mut().unwrap().insert(forbidden.into(), json!("verified"));
        assert_eq!(post_json(port, &format!("/api/sessions/{exp_id}/idea/citations-to-solve"), &tok, &json!({ "citations": [cite_obj] })).0, 400);

        let mut ih = json!({ "action": "citations_to_solve", "citations": [{ "source_id": "src-exp-1", "path": rel_path, "start_line": 2, "end_line": 2, "quote": good_quote }] });
        ih.as_object_mut().unwrap().insert(forbidden.into(), json!("verified"));
        assert_eq!(post_json(port, &format!("/api/sessions/{exp_id}/idea/handoff"), &tok, &ih).0, 400);

        let mut premise = json!({
            "id": "cp-1", "role": "citation", "from_mode": "explore",
            "from_session": exp_id, "from_node_id": "xe-1", "label": "Smuggled", "text": "Some claim"
        });
        premise.as_object_mut().unwrap().insert(forbidden.into(), json!("verified"));
        let (st_su, _) = post_json(
            port, &format!("/api/sessions/{solve_id}/solve/setup"), &tok,
            &json!({ "statement": "Compute x.", "task_kind": "calculate", "target": { "description": "Compute x", "form": "closed_form" }, "cited_premises": [premise] }),
        );
        assert_eq!(st_su, 400, "POST /solve/setup cited_premises must reject `{forbidden}`");
    }

    // 2. Mismatched explicit quote_sha256 + forged quote must NOT poison valid citation and must be dropped by F4.
    let (st_mix, mix_res) = post_json(
        port, &format!("/api/sessions/{exp_id}/idea/citations-to-solve"), &tok,
        &json!({
            "citations": [
                { "source_id": "src-exp-1", "path": rel_path, "start_line": 2, "end_line": 2, "quote": good_quote },
                { "source_id": "src-exp-1", "path": rel_path, "start_line": 2, "end_line": 2, "quote_sha256": quote_sha256(&good_quote), "quote": "Poisoned text." }
            ]
        }),
    );
    assert_eq!(st_mix, 201, "mixed citations request failed: {mix_res}");
    assert_eq!(mix_res["receipt"]["quotes_matched"], 1);
    assert_eq!(mix_res["receipt"]["quotes_dropped"], 1);

    // 3. F4 guard: fabricated QuoteRef in POST /solve/setup `cited_premises` is rejected by F4.
    let fabricated_text = "Fabricated theorem that does not exist in any ingested source.";
    let (st_fab, fab_res) = post_json(
        port, &format!("/api/sessions/{solve_id}/solve/setup"), &tok,
        &json!({
            "statement": "Compute x from fabricated quote.", "task_kind": "calculate",
            "target": { "description": "Compute x", "form": "closed_form" },
            "cited_premises": [{
                "id": "cp-forged", "role": "citation", "from_mode": "explore",
                "from_session": exp_id, "from_node_id": "xe-999",
                "label": "Fabricated theorem", "text": fabricated_text,
                "quote_ref": {
                    "source_id": "src-missing", "path": "src-missing/paper.tex",
                    "start_line": 1, "end_line": 1, "file_sha256": file_hash,
                    "quote_sha256": quote_sha256(fabricated_text)
                },
                "excerpt": fabricated_text
            }]
        }),
    );
    assert_eq!(st_fab, 200, "setup with fabricated quote should succeed while dropping quote: {fab_res}");
    assert!(!fab_res["dropped_quotes"].as_array().unwrap().is_empty());
    assert!(fab_res["cited_entry_ids"].as_array().unwrap().is_empty());

    let ledger = Ledger::open_existing(&data_dir).unwrap();
    assert!(!ledger.read_session(solve_id).unwrap().iter().any(|e| e.kind == EVIDENCE_QUOTE_EVENT));

    let (st_v, solve_view) = get_json(port, &format!("/api/sessions/{solve_id}/solve/view"), &tok);
    assert_eq!(st_v, 200);
    assert!(solve_view["steps"].as_array().unwrap().iter().all(|s| s["badge"]["own"] != "cited" && s["entry_type"] != "reference_lookup"));
    assert!(solve_view["result_sheet"]["cited_inputs"].as_array().unwrap().is_empty());
}
