//! H3 tests: incremental `SessionProjection` prefix equivalence, superseded/stale honesty,
//! DB truncation/hash-mismatch invalidation, and 350+ event Solve latency benchmark.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::idea_projection::IdeaProjection;
use desktop_server::idea_view;
use desktop_server::investigation_projection::DesktopInvestigationProjection;
use desktop_server::investigation_view;
use desktop_server::solve_projection::SolveViewProjection;
use desktop_server::solve_view::{build_solve_view_from_projection, build_solve_view_with_ledger};
use desktop_server::start_desktop_server;
use desktop_server::state::{now_ms, SessionMeta, CLAUDE_CLI_ROUTE};
use desktop_server::usage_projection::SessionUsageProjection;
use desktop_server::usage_stats::{summarize_from_projection, summarize_session_usage};
use ledger::{fold_events, Ledger, ProjectionCache};
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, Claim, ClaimForm,
    ClaimRelation, ReceiptRef, SolveExpr, StepEntryType, StepOrigin,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;
use tempfile::TempDir;

fn get_with_hdrs(
    port: u16,
    tok: &str,
    path: &str,
    extra: &[(&str, &str)],
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let mut hdrs = vec![("X-ReSearch-Token", tok)];
    hdrs.extend_from_slice(extra);
    raw_http(port, "GET", path, &hdrs, b"")
}

fn get_json(port: u16, tok: &str, path: &str) -> Value {
    let (st, _, body) = get_with_hdrs(port, tok, path, &[]);
    assert_eq!(st, 200, "GET {path}: {}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).expect("valid json")
}

fn save_meta(data_dir: &Path, meta: &SessionMeta) {
    let dir = data_dir.join("sessions").join(&meta.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("meta.json"), serde_json::to_vec_pretty(meta).unwrap()).unwrap();
}

fn valid_solve_setup(statement: &str, math_sha: &str, ask_before_running: bool, max_calls: u32) -> Value {
    json!({
        "revision": 1,
        "statement": statement,
        "task_kind": "calculate",
        "target": { "description": "val", "form": "closed_form" },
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
            "max_model_calls": max_calls,
            "max_wall_minutes": 10,
            "max_model_calls_per_leg": 16,
            "max_review_loops": 2,
            "max_gate_bounces": 2
        },
        "review": "final_only",
        "tool_profile": "solve/1",
        "math_sha256": math_sha,
        "ask_before_running": ask_before_running
    })
}

fn build_verified_step_events(
    math_sha: &str,
    eid: &str,
    etype: StepEntryType,
    deps: Vec<&str>,
    out: &mut Vec<(&'static str, Value)>,
) {
    let safe = eid.replace('-', "_");
    let mut handle_shas = BTreeMap::new();
    let lhs_expr = SolveExpr {
        name: format!("lhs_{safe}"),
        version: 1,
        srepr_blob: format!("blob-l-{safe}"),
        srepr_sha256: format!("sha_l_{eid}"),
        latex: format!("lhs_{safe}"),
        str_preview: format!("lhs_{safe}"),
        free_symbols: vec![],
        produced_by: ReceiptRef { call_id: format!("c-{eid}"), result_seq: 1 },
        owner_entry: None,
        portable: true,
        unevaluated_srepr: None,
        unevaluated_srepr_sha256: None,
        source_expr: None,
    };
    let rhs_expr = SolveExpr {
        name: format!("rhs_{safe}"),
        version: 1,
        srepr_blob: format!("blob-r-{safe}"),
        srepr_sha256: format!("sha_r_{eid}"),
        latex: format!("rhs_{safe}"),
        str_preview: format!("rhs_{safe}"),
        free_symbols: vec![],
        produced_by: ReceiptRef { call_id: format!("c-{eid}"), result_seq: 2 },
        owner_entry: None,
        portable: true,
        unevaluated_srepr: None,
        unevaluated_srepr_sha256: None,
        source_expr: None,
    };
    let lhs = lhs_expr.handle().unwrap();
    let rhs = rhs_expr.handle().unwrap();
    handle_shas.insert(lhs.clone(), lhs_expr.srepr_sha256.clone());
    handle_shas.insert(rhs.clone(), rhs_expr.srepr_sha256.clone());
    out.push((event_kinds::SOLVE_EXPR, serde_json::to_value(&lhs_expr).unwrap()));
    out.push((event_kinds::SOLVE_EXPR, serde_json::to_value(&rhs_expr).unwrap()));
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
    let entry_sha = compute_entry_sha256(Some(&claim_sha), &format!("Step {eid}"), "");
    out.push((
        event_kinds::PROOF_ENTRY,
        json!({
            "entry_id": eid,
            "entry_type": etype.as_str(),
            "summary": format!("Step {eid}"),
            "depends_on": deps,
            "claims": claims,
            "claim_sha256": claim_sha,
            "entry_sha256": entry_sha,
            "origin": StepOrigin::Solver,
            "math_sha256": math_sha,
        }),
    ));
    out.push((
        event_kinds::SOLVE_CHECK,
        json!({
            "check_id": format!("chk-{eid}"),
            "claim_sha256": claim_sha,
            "claim_index": 0,
            "entry_id": eid,
            "math_sha256": math_sha,
            "name": "identity_symbolic",
            "registry_sha256": "reg",
            "params": {},
            "outcome": "pass",
            "asked_by": "host",
            "receipt": { "call_id": format!("c-chk-{eid}"), "result_seq": 3 },
            "evidence": {},
            "evidence_sha256": "0".repeat(64),
        }),
    ));
}

fn solve_stream_with_supersede(ledger: &Ledger) -> Vec<(&'static str, Value)> {
    let sympy_blob = ledger
        .put_blob(br#"{"code":"import sympy as sp\nx = sp.Symbol('x', real=True)\nresult = sp.simplify(x**2)"}"#)
        .unwrap();
    let lesson_blob = ledger.put_blob(b"- Always check domain boundaries").unwrap();
    let math_v1 = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    let mut evs: Vec<(&'static str, Value)> = vec![
        ("solve.started", json!({})),
        ("session.start", json!({ "mode": "solve", "provider": "anthropic" })),
        (event_kinds::SOLVE_SETUP, valid_solve_setup("Prove $x^2 \\ge 0$", &math_v1, true, 24)),
        ("lessons.supplied", json!({ "run_id": "r1", "lesson_ids": ["L1"], "blob": "- Always check domain boundaries", "raw_blob": lesson_blob })),
        ("solve.plan", json!({ "steps": [{ "id": "p-1", "text": "Square real x" }] })),
        ("model.request", json!({ "turn": 1 })),
        ("tool.request", json!({ "call_id": "c-inline", "tool": "sympy_eval", "args": { "code": "x**2 >= 0" } })),
        ("tool.result", json!({ "call_id": "c-inline", "tool": "sympy_eval", "ok": true, "summary": "True" })),
        ("tool.request", json!({ "call_id": "c-blob", "tool": "sympy_eval", "args": { "blob": sympy_blob } })),
        ("tool.result", json!({ "call_id": "c-blob", "tool": "sympy_eval", "ok": true, "summary": "x**2" })),
    ];
    build_verified_step_events(&math_v1, "e-7", StepEntryType::Derivation, vec![], &mut evs);
    build_verified_step_events(&math_v1, "e-8", StepEntryType::FinalAnswer, vec!["e-7"], &mut evs);
    evs.push((
        event_kinds::SOLVE_DONE,
        json!({
            "final_entry_id": "e-8",
            "own_tier": "verified",
            "effective_tier": "verified",
            "status": "finished",
            "criteria": [
                { "id": "final_result_tier", "met": true, "evidence": { "actual": "verified" } },
                { "id": "closure_verified", "met": true, "evidence": {} }
            ],
            "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
            "model_calls": { "solver": 1, "verifier": 0, "workers": 0 }
        }),
    ));
    // Supersede e-7 -> makes e-8 stale and invalidates the previous solve.done!
    build_verified_step_events(&math_v1, "e-9", StepEntryType::Derivation, vec![], &mut evs);
    evs.push((event_kinds::PROOF_SUPERSEDE, json!({ "entry_id": "e-7", "replaced_by": "e-9" })));
    // Second solve.done rerooting onto e-10.
    build_verified_step_events(&math_v1, "e-10", StepEntryType::FinalAnswer, vec!["e-9"], &mut evs);
    evs.push((event_kinds::PROOF_SUPERSEDE, json!({ "entry_id": "e-8", "replaced_by": "e-10" })));
    evs.push((
        event_kinds::SOLVE_DONE,
        json!({
            "final_entry_id": "e-10",
            "own_tier": "verified",
            "effective_tier": "verified",
            "status": "finished",
            "criteria": [
                { "id": "final_result_tier", "met": true, "evidence": { "actual": "verified" } },
                { "id": "closure_verified", "met": true, "evidence": {} }
            ],
            "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
            "model_calls": { "solver": 2, "verifier": 0, "workers": 0 }
        }),
    ));
    evs.push(("session.end", json!({ "stop_reason": "end_turn" })));
    evs
}

#[test]
fn solve_projection_prefix_equivalence_and_superseded_honesty_via_http() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
    let stream = solve_stream_with_supersede(&ledger);
    save_meta(tmp.path(), &SessionMeta { id: "s-solve".into(), title: "S".into(), ..Default::default() });
    save_meta(tmp.path(), &SessionMeta { id: "s-stale".into(), title: "Stale".into(), ..Default::default() });

    let supersede_idx = stream.iter().position(|(k, _)| *k == event_kinds::PROOF_SUPERSEDE).unwrap();
    for (k, p) in &stream[..=supersede_idx] {
        ledger.append("s-stale", k, 1, p).unwrap();
    }

    let cache: ProjectionCache<SolveViewProjection> = ProjectionCache::new();
    for (idx, (kind, payload)) in stream.iter().enumerate() {
        ledger.append("s-solve", kind, 1, payload).unwrap();
        let ro = Ledger::open_readonly(tmp.path()).unwrap().unwrap();
        let proj = cache.get_or_update(&ro, "s-solve").unwrap();
        let events = ro.read_session("s-solve").unwrap();
        assert_eq!(proj, fold_events::<SolveViewProjection>(&events), "proj mismatch at prefix {}", idx + 1);
        for running in [false, true] {
            let v_proj = build_solve_view_from_projection(&proj, Some(&ro), running, json!({}), json!({}), true);
            let v_full = build_solve_view_with_ledger(&events, Some(&ro), running, json!({}), json!({}), true);
            assert_eq!(v_proj, v_full, "solve_view mismatch at prefix {} running={running}", idx + 1);
        }
    }

    let srv = start_desktop_server(test_cfg(tmp.path(), None, None, None)).unwrap();
    let port = srv.addr.port();
    let tok = &srv.info.token;

    // 1. Live HTTP check on frozen post-supersede session:
    // e-7 MUST carry superseded_by="e-9", e-8 MUST be stale, and result_sheet MUST report "Not done: 1 step stale" with met:false!
    let stale_view = get_json(port, tok, "/api/sessions/s-stale/solve/view");
    let e7 = stale_view["steps"].as_array().unwrap().iter().find(|s| s["entry_id"] == "e-7").unwrap();
    assert_eq!(e7["superseded_by"], json!("e-9"));
    let e8 = stale_view["steps"].as_array().unwrap().iter().find(|s| s["entry_id"] == "e-8").unwrap();
    assert_eq!(e8["badge"]["stale"], json!(true));
    assert_eq!(stale_view["result_sheet"]["done"], json!(false));
    assert_eq!(stale_view["result_sheet"]["status_line"], json!("Not done: 1 step stale"));
    for c in stale_view["result_sheet"]["criteria"].as_array().unwrap() {
        assert_eq!(c["met"], json!(false), "stale criterion reported met=true: {stale_view}");
    }

    // 2. Repeated polling + second solve.done updates cleanly.
    let v1 = get_json(port, tok, "/api/sessions/s-solve/solve/view");
    assert_eq!(v1["result_sheet"]["done"], json!(true));
    assert_eq!(v1["done"]["final_entry_id"], json!("e-10"));
    srv.shutdown();
}

#[test]
fn idea_projection_prefix_equivalence_with_revisions() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
    let cache: ProjectionCache<IdeaProjection> = ProjectionCache::new();

    let stream = vec![
        ("handoff.packet", json!({ "from": { "source_id": "src-0" }, "citations": [] })),
        ("source.ingested", json!({ "source_id": "src-p", "title": "Paper P", "pdf_pages": [{ "page": 3, "first_line": 10, "last_line": 25, "basis": "scan_text_layer" }] })),
        ("idea.started", json!({ "pipeline_version": 2, "preset": "thorough", "offline": false })),
        ("idea.stated", json!({ "rev": 1, "text": "Does Q converge?", "fields": ["math.AP"], "seeds": ["arxiv:2501.00001"] })),
        ("idea.stage", json!({ "stage": "sharpen", "state": "finished" })),
        ("idea.brief", json!({ "subclaims": [{ "id": "sc-1", "text": "convergence" }], "perspectives": [{ "id": "p1", "kind": "exact", "queries": ["Q converge"] }] })),
        ("idea.answer", json!({ "question_id": "q1", "answer": "Hilbert space", "pause_before_reading": true })),
        ("idea.search_planned", json!({ "offline": false, "queries": [{ "qid": "q1", "provider": "arxiv", "q": "Q converge" }] })),
        ("idea.search_finished", json!({ "offline": false, "results": [{ "qid": "q1", "provider": "arxiv", "q": "Q converge", "status": "ok", "count": 2 }] })),
        ("idea.candidates", json!({ "round": 1, "candidates": [{ "key": "arxiv:2501.00002", "title": "Cand", "in_library": true }] })),
        ("idea.triage", json!({ "items": [{ "key": "arxiv:2501.00002", "relevance": "core" }], "reading_list": ["arxiv:2501.00002"] })),
        ("idea.paper", json!({ "key": "arxiv:2501.00002", "status": "read_full", "text_basis": "scan_text_layer" })),
        ("evidence.abstract", json!({ "paper_key": "arxiv:2501.00002", "quote": "abs quote", "start": 0, "end": 9, "provider": "arxiv" })),
        ("evidence.quote", json!({ "paper_key": "arxiv:2501.00002", "source_id": "src-p", "path": "paper.tex", "start_line": 12, "end_line": 15, "quote": "Theorem 1 holds", "subclaim_ids": ["sc-1"] })),
        ("context.supplied", json!({ "caller": "reader:1:arxiv:2501.00002" })),
        ("idea.exchange", json!({ "stage": "map", "paper_key": "arxiv:2501.00002" })),
        ("model.request", json!({ "turn": 1 })),
        ("idea.citation_net", json!({ "kind": "cited_since", "target_key": "arxiv:2501.00002", "node_id": "n1", "since_year": 2024, "is_open_question": false, "round2": true, "round": 2, "stopped_at_cap": false })),
        ("idea.map", json!({ "idea_rev": 1, "nodes": [{ "id": "n1", "kind": "result", "label": "L1", "statement": "Proven", "status": "active", "evidence": ["xe-14"] }], "edges": [], "overlaps": [] })),
        ("idea.verdict", json!({ "verdicts": [{ "subclaim_id": "sc-1", "status": "none_in_scope" }] })),
        ("idea.note", json!({ "target_kind": "verdict", "target_id": "sc-1", "subclaim_id": "sc-1", "action": "confirm_same", "comment": "ok" })),
        ("idea.directions", json!({ "directions": [{ "title": "Next step" }] })),
        ("idea.budget_raised", json!({ "extra_queries": 4, "extra_papers": 1, "extra_model_calls": 5 })),
        ("idea.stated", json!({ "rev": 2, "text": "Refined question" })),
    ];

    for (idx, (kind, payload)) in stream.iter().enumerate() {
        ledger.append("s-idea", kind, 1, payload).unwrap();
        let ro = Ledger::open_readonly(tmp.path()).unwrap().unwrap();
        let proj = cache.get_or_update(&ro, "s-idea").unwrap();
        let all = ro.read_session("s-idea").unwrap();
        assert_eq!(proj, fold_events::<IdeaProjection>(&all), "IdeaProjection mismatch at prefix {}", idx + 1);
        for running in [false, true] {
            assert_eq!(
                idea_view::view_from_projection(&proj, running),
                idea_view::view(&all, running),
                "idea_view mismatch at prefix {} running={running}",
                idx + 1
            );
        }
    }
    let final_proj = cache.get_or_update(&ledger, "s-idea").unwrap();
    let v_final = idea_view::view_from_projection(&final_proj, false);
    assert_eq!(v_final["statement_revisions"], json!(2));
    assert_eq!(v_final["map_stale"], json!(true));
    assert_eq!(v_final["evidence"].as_array().unwrap().len(), 1);
}

#[test]
fn investigation_and_usage_projection_prefix_and_http_mapview() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path();
    let tex = br#"\documentclass{article}
\newtheorem{theorem}{Theorem}
\begin{document}
\section{Main}\label{sec:main}
\begin{theorem}[Positivity]\label{thm:pos}
$Q(x) > 0$.
\end{theorem}
\end{document}
"#;
    let env = research_tools::ResearchEnv::new(data_dir);
    let ledger_mutex = std::sync::Mutex::new(Ledger::open_readwrite(data_dir).unwrap());
    {
        let lg = ledger_mutex.lock().unwrap();
        lg.append("s-inv", "investigation.started", 1, &json!({ "source_id": "src-1" })).unwrap();
    }
    let ing = research_tools::ingest_bytes(
        &env.sandbox(),
        &ledger_mutex,
        &research_tools::IngestRequest {
            session_id: "s-inv",
            file_name: "paper.tex",
            origin: "upload:paper.tex",
            raw_bytes: tex,
            source_id_hint: Some("src-1"),
            section_filter: None,
            title: Some("Positivity Paper"),
        },
    )
    .unwrap();
    let source_id = ing.source_id.clone();
    let ledger = ledger_mutex.into_inner().unwrap();
    let today_noon = (now_ms().div_euclid(86_400_000)) * 86_400_000 + 12 * 3_600_000;

    save_meta(data_dir, &SessionMeta { id: "s-child".into(), title: "Child".into(), ..Default::default() });
    ledger.append_with_ts("s-child", "solve.started", 1, &json!({}), today_noon).unwrap();
    ledger.append_with_ts("s-child", "solve.done", 1, &json!({ "outcome": "finished" }), today_noon + 10).unwrap();

    save_meta(data_dir, &SessionMeta {
        id: "s-inv".into(),
        title: "Untitled".into(),
        route: Some(CLAUDE_CLI_ROUTE.into()),
        default_model: Some("sonnet".into()),
        allow_model_title: Some(true),
        created_ms: today_noon,
        ..Default::default()
    });

    let inv_cache: ProjectionCache<DesktopInvestigationProjection> = ProjectionCache::new();
    let usage_cache: ProjectionCache<SessionUsageProjection> = ProjectionCache::new();
    let cli_meta = Some(SessionMeta {
        id: "s-inv".into(),
        route: Some(CLAUDE_CLI_ROUTE.into()),
        default_model: Some("sonnet".into()),
        allow_model_title: Some(true),
        created_ms: today_noon,
        ..Default::default()
    });

    let ro0 = Ledger::open_readonly(data_dir).unwrap().unwrap();
    assert_eq!(inv_cache.get_or_update(&ro0, "s-inv").unwrap(), fold_events(&ro0.read_session("s-inv").unwrap()));
    assert_eq!(usage_cache.get_or_update(&ro0, "s-inv").unwrap(), fold_events(&ro0.read_session("s-inv").unwrap()));

    let inv_stream = vec![
        ("investigation.paper", json!({ "source_id": &source_id, "question": "Check pos" })),
        ("session.start", json!({ "prompt": "Check positivity theorem" })),
        ("cli.init", json!({ "model": "claude-sonnet-4-6" })),
        ("cli.result", json!({ "num_turns": 2, "usage": { "input_tokens": 0, "output_tokens": 0 } })),
        ("investigation.mapping_requested", json!({ "source_id": &source_id, "conventions_requested": false })),
        ("investigation.summary", json!({ "request_seq": 7, "title": "Positivity Summary", "text": "Short" })),
        ("investigation.task_requested", json!({ "task": "read_section", "source_id": &source_id, "tags": [] })),
        ("model.request", json!({ "provider": "anthropic-messages", "model": "claude-opus-4-6" })),
        ("model.attempt", json!({ "outcome": "retried" })),
        ("model.response", json!({ "usage": { "input_tokens": 120, "output_tokens": 30 } })),
        ("delegate.turn", json!({ "call_id": "d1" })),
        ("delegate.end", json!({ "call_id": "d1", "turns": 2 })),
        ("investigation.task_finished", json!({ "request_seq": 9, "status": "done" })),
        ("investigation.cited_lookup", json!({ "bib_key": "k1", "short_ref": "Author24" })),
        ("handoff.sent", json!({ "child_session": "s-child", "target_mode": "solve", "title": "Derive", "from": { "id": "sec:main" } })),
        ("investigation.mapping_finished", json!({ "request_seq": 7, "status": "mapped" })),
        ("session.end", json!({ "stop_reason": "end_turn" })),
    ];

    for (idx, (kind, payload)) in inv_stream.iter().enumerate() {
        ledger.append_with_ts("s-inv", kind, 1, payload, today_noon + idx as i64).unwrap();
        let ro = Ledger::open_readonly(data_dir).unwrap().unwrap();
        let inv_proj = inv_cache.get_or_update(&ro, "s-inv").unwrap();
        let usage_proj = usage_cache.get_or_update(&ro, "s-inv").unwrap();
        let all = ro.read_session("s-inv").unwrap();

        assert_eq!(inv_proj, fold_events::<DesktopInvestigationProjection>(&all));
        assert_eq!(usage_proj, fold_events::<SessionUsageProjection>(&all));
        for running in [false, true] {
            assert_eq!(
                investigation_view::view_from_projection(&inv_proj, running),
                investigation_view::view(&all, running),
                "investigation_view mismatch at prefix {}",
                idx + 1
            );
        }
        assert_eq!(
            summarize_from_projection("s-inv", None, &usage_proj),
            summarize_session_usage("s-inv", None, &all),
        );
        assert_eq!(
            summarize_from_projection("s-inv", cli_meta.as_ref(), &usage_proj),
            summarize_session_usage("s-inv", cli_meta.as_ref(), &all),
        );
    }

    let srv = start_desktop_server(test_cfg(data_dir, None, None, None)).unwrap();
    let (st, hdrs, body) = get_with_hdrs(srv.addr.port(), &srv.info.token, "/api/sessions/s-inv/investigation/mapview", &[]);
    assert_eq!(st, 200, "mapview: {}", String::from_utf8_lossy(&body));
    let mv: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(mv["handoff_statuses"][0]["state"], json!("finished"));
    let etag = hdrs.iter().find(|(k, _)| k.eq_ignore_ascii_case("etag")).map(|(_, v)| v.clone()).unwrap();
    let (st_304, _, _) = get_with_hdrs(srv.addr.port(), &srv.info.token, "/api/sessions/s-inv/investigation/mapview", &[("If-None-Match", &etag)]);
    assert_eq!(st_304, 304);

    let usage_json = get_json(srv.addr.port(), &srv.info.token, "/api/usage");
    assert_eq!(usage_json["totals"]["all_time"]["calls"], json!(4));
    srv.shutdown();
}

#[test]
fn http_cache_invalidates_on_db_replacement_and_truncation() {
    let dir_a = TempDir::new().unwrap();
    let dir_b = TempDir::new().unwrap();
    let math_sha = compute_math_sha256(&[], &BTreeMap::new(), &[], "");

    save_meta(dir_a.path(), &SessionMeta { id: "s1".into(), title: "S1".into(), ..Default::default() });
    {
        let la = Ledger::open_readwrite(dir_a.path()).unwrap();
        for (k, p) in [
            ("solve.started", json!({})),
            (event_kinds::SOLVE_SETUP, valid_solve_setup("Original Theorem A", &math_sha, false, 24)),
            ("model.request", json!({ "provider": "anthropic" })),
            ("model.response", json!({ "usage": { "input_tokens": 100, "output_tokens": 50 } })),
        ] {
            la.append("s1", k, 1, &p).unwrap();
        }
    }

    {
        let lb = Ledger::open_readwrite(dir_b.path()).unwrap();
        for (k, p) in [
            ("solve.started", json!({})),
            (event_kinds::SOLVE_SETUP, valid_solve_setup("Replaced Theorem B", &math_sha, false, 24)),
            ("model.request", json!({ "provider": "openai" })),
            ("model.response", json!({ "usage": { "input_tokens": 400, "output_tokens": 90 } })),
        ] {
            lb.append("s1", k, 1, &p).unwrap();
        }
    }

    let srv = start_desktop_server(test_cfg(dir_a.path(), None, None, None)).unwrap();
    let v1 = get_json(srv.addr.port(), &srv.info.token, "/api/sessions/s1/solve/view");
    assert_eq!(v1["setup"]["statement"], json!("Original Theorem A"));
    assert_eq!(get_json(srv.addr.port(), &srv.info.token, "/api/usage")["totals"]["all_time"]["input_tokens"], json!(100));

    std::fs::copy(dir_b.path().join("ledger.db"), dir_a.path().join("ledger.db")).unwrap();
    let _ = std::fs::remove_file(dir_a.path().join("ledger.db-wal"));
    let _ = std::fs::remove_file(dir_a.path().join("ledger.db-shm"));

    let v2 = get_json(srv.addr.port(), &srv.info.token, "/api/sessions/s1/solve/view");
    assert_eq!(v2["setup"]["statement"], json!("Replaced Theorem B"));
    assert_eq!(get_json(srv.addr.port(), &srv.info.token, "/api/usage")["totals"]["all_time"]["input_tokens"], json!(400));

    let dir_c = TempDir::new().unwrap();
    {
        let lc = Ledger::open_readwrite(dir_c.path()).unwrap();
        lc.append("s1", "solve.started", 1, &json!({})).unwrap();
        lc.append("s1", event_kinds::SOLVE_SETUP, 1, &valid_solve_setup("Truncated Theorem C", &math_sha, false, 24)).unwrap();
    }
    std::fs::copy(dir_c.path().join("ledger.db"), dir_a.path().join("ledger.db")).unwrap();
    let v3 = get_json(srv.addr.port(), &srv.info.token, "/api/sessions/s1/solve/view");
    assert_eq!(v3["setup"]["statement"], json!("Truncated Theorem C"));
    srv.shutdown();
}

#[test]
fn long_solve_session_latency_benchmark() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
    let sid = "s-bench";
    let math_v1 = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    ledger.append(sid, "solve.started", 1, &json!({})).unwrap();
    ledger.append(sid, "session.start", 1, &json!({ "mode": "solve" })).unwrap();
    ledger.append(sid, event_kinds::SOLVE_SETUP, 1, &valid_solve_setup("Benchmark 45-step derivation", &math_v1, false, 100)).unwrap();
    ledger.append(sid, "solve.plan", 1, &json!({ "steps": [{ "id": "p-1", "text": "Compute sequence" }] })).unwrap();

    let mut total_events = 4usize;
    let blob_hash = ledger.put_blob(br#"{"code":"import sympy as sp\nres = 1 + 1"}"#).unwrap();
    let mut step_evs = Vec::new();
    for i in 1..=45u64 {
        let eid = format!("e-{i}");
        let deps: Vec<String> = if i == 1 { vec![] } else { vec![format!("e-{}", i - 1)] };
        let dep_refs: Vec<&str> = deps.iter().map(String::as_str).collect();
        step_evs.push(("model.request", json!({ "turn": i })));
        step_evs.push(("model.text", json!({ "text": format!("Deriving step {i}") })));
        let cid = format!("call-{i}");
        step_evs.push(("tool.request", json!({ "call_id": cid, "tool": "sympy_eval", "args": { "blob": blob_hash } })));
        step_evs.push(("tool.result", json!({ "call_id": cid, "tool": "sympy_eval", "ok": true, "summary": "ok" })));
        build_verified_step_events(&math_v1, &eid, StepEntryType::Derivation, dep_refs, &mut step_evs);
        step_evs.push(("model.response", json!({ "usage": { "input_tokens": 500, "output_tokens": 120 } })));
    }
    for (k, p) in &step_evs {
        ledger.append(sid, k, 1, p).unwrap();
        total_events += 1;
    }
    assert!(total_events >= 380, "expected >= 380 events, got {total_events}");

    let mut baseline_checksum = 0usize;
    let t_before = Instant::now();
    for _ in 0..20 {
        let ro = Ledger::open_readonly(tmp.path()).unwrap().unwrap();
        let evs = ro.read_session(sid).unwrap();
        let view = build_solve_view_with_ledger(&evs, Some(&ro), false, json!({}), json!({}), true);
        baseline_checksum += view["steps"].as_array().unwrap().len();
    }
    let before_avg_ms = t_before.elapsed().as_secs_f64() * 1000.0 / 20.0;

    let cache: ProjectionCache<SolveViewProjection> = ProjectionCache::new();
    {
        let ro = Ledger::open_readonly(tmp.path()).unwrap().unwrap();
        let _ = cache.get_or_update(&ro, sid).unwrap();
    }

    let mut switch_checksum = 0usize;
    let t_switch = Instant::now();
    for _ in 0..20 {
        let ro = Ledger::open_readonly(tmp.path()).unwrap().unwrap();
        let proj = cache.get_or_update(&ro, sid).unwrap();
        let view = build_solve_view_from_projection(&proj, Some(&ro), false, json!({}), json!({}), true);
        switch_checksum += view["steps"].as_array().unwrap().len();
    }
    let after_switch_avg_ms = t_switch.elapsed().as_secs_f64() * 1000.0 / 20.0;

    let mut inc_checksum = 0usize;
    let t_inc = Instant::now();
    for i in 0..20 {
        ledger.append(sid, "note", 1, &json!({ "text": format!("tick-{i}") })).unwrap();
        let ro = Ledger::open_readonly(tmp.path()).unwrap().unwrap();
        let proj = cache.get_or_update(&ro, sid).unwrap();
        let view = build_solve_view_from_projection(&proj, Some(&ro), false, json!({}), json!({}), true);
        inc_checksum += view["steps"].as_array().unwrap().len();
    }
    let after_inc_avg_ms = t_inc.elapsed().as_secs_f64() * 1000.0 / 20.0;

    assert_eq!(baseline_checksum, switch_checksum);
    assert_eq!(baseline_checksum, inc_checksum);
    println!(
        "[H3 Benchmark events={total_events}] Before(uncached)={before_avg_ms:.2} ms/poll | After(switch)={after_switch_avg_ms:.2} ms/poll | After(+1_inc)={after_inc_avg_ms:.2} ms/poll | stats={:?}",
        cache.stats()
    );
    assert!(after_switch_avg_ms < 300.0, "cached switch avg {after_switch_avg_ms:.2} ms >= 300ms");
    assert!(after_inc_avg_ms < 300.0, "cached incremental avg {after_inc_avg_ms:.2} ms >= 300ms");
}
