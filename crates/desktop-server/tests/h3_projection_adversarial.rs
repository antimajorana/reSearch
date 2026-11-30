//! Adversarial H3 tests: Idea consecutive-brief/answer/budget edges, Investigation second-start
//! reset, ChildStatusProjection malformed packet parity, ledger-only session_exists O(1), and
//! live HTTP `/solve/view` + `/api/sessions/{id}` long-session latency benchmark.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::idea::{
    append_explore_session_start, build_idea_statement, IdeaPreset, EVENT_IDEA_ANSWER,
    EVENT_IDEA_BUDGET_RAISED, EVENT_IDEA_CANDIDATES, EVENT_IDEA_STAGE, EVENT_IDEA_STATED,
    EVENT_IDEA_TRIAGE,
};
use desktop_server::idea_projection::IdeaProjection;
use desktop_server::idea_view;
use desktop_server::investigation_handoff::{
    build_search_wider_explore_request, child_handoff_statuses, child_handoff_statuses_cached,
};
use desktop_server::investigation_projection::{
    ChildStatusProjection, DesktopInvestigationProjection,
};
use desktop_server::investigation_skeleton::pin_source_and_build_skeleton;
use desktop_server::solve_view::build_solve_view_with_ledger;
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::{DesktopState, SessionMeta};
use export::handoff::{HANDOFF_PACKET_EVENT, HANDOFF_SENT_EVENT};
use ledger::{fold_events, Ledger, ProjectionCache};
use research_tools::paper_key::PaperKey;
use research_tools::solve_model::{
    compute_math_sha256, event_kinds, ReviewPolicy, RoleModel, SetupAssumption, SolveBudgets,
    SolveRoles, SolveSetup, SolveTarget, SymbolSpec, TargetForm, TaskKind,
};
use research_tools::tool_profile::{MARKER_INVESTIGATION_STARTED, MARKER_SOLVE_STARTED};
use research_tools::{ingest_bytes, IngestRequest, WorkspaceSandbox};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tempfile::TempDir;

fn make_state(data_dir: &Path) -> DesktopState {
    let cfg = test_cfg(data_dir, None, None, None);
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let state = DesktopState::new(cfg, AuthGuard::new(0).unwrap(), Arc::new(SseHub::new()), chatgpt);
    let _ = state.open_ledger().unwrap();
    state
}

fn http_get_json(port: u16, tok: &str, path: &str) -> (u16, Value) {
    let (st, _, raw) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    let v = serde_json::from_slice(&raw)
        .unwrap_or_else(|e| panic!("bad json on {path} ({st}, {e}): {}", String::from_utf8_lossy(&raw)));
    (st, v)
}

#[test]
fn idea_projection_consecutive_briefs_answers_partial_budget_and_second_start_parity() {
    let tmp = TempDir::new().unwrap();
    let state = make_state(tmp.path());
    let ledger = state.open_ledger().unwrap();
    let sid = "adv-idea";

    let stmt1 = build_idea_statement(1, "Does Krylov growth track entanglement phase?", &["hep-th".into()], &[]).unwrap();
    let stmt2 = build_idea_statement(2, "Refined Krylov growth in monitored Majorana chains", &["quant-ph".into()], &[]).unwrap();
    let blob = ledger.put_blob(b"<feed/>").unwrap();

    let steps: Vec<(&str, Value)> = vec![
        (
            "idea.started",
            json!({
                "preset": "standard",
                "offline": false,
                "budget": { "max_queries": 10 }
            }),
        ),
        (EVENT_IDEA_STATED, serde_json::to_value(&stmt1).unwrap()),
        (
            "idea.brief",
            json!({
                "restatement": "First brief",
                "assumptions": ["A1"],
                "subclaims": [{ "text": "sc1", "idea_quote": "Krylov growth" }],
                "terms": [{ "term": "Krylov", "aliases": ["Lanczos"] }],
                "perspectives": [
                    { "id": "p-1", "kind": "exact", "question": "q1", "enabled": true, "queries": [{ "provider": "arxiv", "q": "Krylov" }] },
                    { "id": "p-2", "kind": "other_names", "question": "q2", "enabled": true, "queries": [] }
                ],
                "questions": [{ "id": "qn-1", "prompt": "Which chain?" }],
                "exclusions": []
            }),
        ),
        (
            EVENT_IDEA_ANSWER,
            json!({
                "question_answers": { "qn-1": "Majorana" },
                "perspectives": [
                    { "id": "p-1", "enabled": false },
                    { "id": "p-2", "enabled": true }
                ],
                "pause_before_reading": true
            }),
        ),
        (
            "idea.brief",
            json!({
                "restatement": "Second brief overrides questions and perspectives",
                "assumptions": ["A2"],
                "subclaims": [{ "text": "sc2", "idea_quote": "entanglement phase" }],
                "terms": [{ "term": "Majorana", "aliases": [] }],
                "perspectives": [
                    { "id": "p-3", "kind": "exact", "question": "q3", "enabled": true, "queries": [{ "provider": "inspire", "q": "Majorana Krylov" }] }
                ],
                "questions": [{ "id": "qn-2", "prompt": "Include noisy case?" }],
                "exclusions": ["exclude:old"]
            }),
        ),
        (
            EVENT_IDEA_ANSWER,
            json!({
                "question_answers": { "qn-2": "No" },
                "reading_list": ["arxiv:2501.01234"],
                "pause_before_reading": false
            }),
        ),
        (
            EVENT_IDEA_CANDIDATES,
            json!({
                "round": 2,
                "candidates": [{
                    "key": "arxiv:2501.01234",
                    "ids": { "arxiv": "2501.01234" },
                    "title": "Synthetic Paper",
                    "authors": ["A. Author"],
                    "year": 2025,
                    "abstract_text": "We analyze Krylov growth.",
                    "abstract_ref": { "raw_blob": blob, "provider": "arxiv", "verbatim": true },
                    "found_by": ["q-1"],
                    "perspectives": ["p-3"],
                    "score": 0.9,
                    "withdrawn_or_retracted": false,
                    "in_library": false,
                    "owned": false,
                    "user_seed": false,
                    "cited_by_origin": false
                }]
            }),
        ),
        (
            EVENT_IDEA_TRIAGE,
            json!({
                "items": [{ "key": "arxiv:2501.01234", "relevance": "core", "subclaim_ids": ["sc2"], "why": "Direct." }],
                "reading_list": ["arxiv:2501.01234"]
            }),
        ),
        (
            EVENT_IDEA_ANSWER,
            json!({
                "reading_list": ["arxiv:2501.01234", "doi:10.1000/extra"],
                "pause_before_reading": true
            }),
        ),
        (
            EVENT_IDEA_BUDGET_RAISED,
            json!({ "extra_queries": 5, "extra_papers": 2, "extra_model_calls": 9 }),
        ),
        (
            "idea.started",
            json!({
                "preset": "deep",
                "offline": true,
                "budget": { "max_queries": 25, "max_papers": 8 }
            }),
        ),
        (EVENT_IDEA_STATED, serde_json::to_value(&stmt2).unwrap()),
        (EVENT_IDEA_STAGE, json!({ "stage": "search", "state": "finished", "request_id": "req-2" })),
    ];

    let cache: ProjectionCache<IdeaProjection> = ProjectionCache::new();
    for (idx, (kind, payload)) in steps.into_iter().enumerate() {
        ledger.append(sid, kind, 1, &payload).unwrap();
        let all = ledger.read_session(sid).unwrap();
        let incremental = cache.get_or_update(&ledger, sid).unwrap();
        let fresh = fold_events::<IdeaProjection>(&all);
        assert_eq!(incremental, fresh, "IdeaProjection mismatch at prefix {}", idx + 1);

        let cached_view = idea_view::view_cached(&state, Some(&ledger), sid, false).unwrap();
        let direct_view = idea_view::view(&all, false);
        assert_eq!(cached_view, direct_view, "idea_view mismatch at prefix {}", idx + 1);
    }

    // Re-fold second time on unchanged head must stay cache hit and match quick preset helper too.
    let before_hits = state.projections.idea.stats().hits;
    let _ = idea_view::view_cached(&state, Some(&ledger), sid, false).unwrap();
    assert_eq!(state.projections.idea.stats().hits, before_hits + 1);

    let quick_sid = "adv-idea-quick";
    append_explore_session_start(&ledger, quick_sid, IdeaPreset::Quick, true, &stmt1).unwrap();
    let q_cached = idea_view::view_cached(&state, Some(&ledger), quick_sid, true).unwrap();
    let q_direct = idea_view::view(&ledger.read_session(quick_sid).unwrap(), true);
    assert_eq!(q_cached, q_direct);
}

#[test]
fn investigation_second_start_and_malformed_child_packet_parity() {
    const TEX: &str = r#"\documentclass{article}
\begin{document}
\section{Setup}\label{sec:s}
\begin{theorem}[Spectral Gap]\label{thm:gap}
For every $n \ge 2$, $\lambda_2 \ge c / n^2$.
\end{theorem}
\end{document}"#;

    let tmp = TempDir::new().unwrap();
    let state = make_state(tmp.path());
    let sandbox = WorkspaceSandbox::new(&state.cfg.data_dir, None);
    let ledger_mutex = Mutex::new(state.open_ledger().unwrap());
    let inv_sid = "adv-inv-reset";

    state
        .save_meta(&SessionMeta {
            id: inv_sid.into(),
            title: "Second Start Reset".into(),
            ..Default::default()
        })
        .unwrap();

    // Leg 1: investigation.started -> ingest -> skeleton -> map -> task marker.
    {
        let l = ledger_mutex.lock().unwrap();
        l.append(inv_sid, MARKER_INVESTIGATION_STARTED, 1, &json!({})).unwrap();
    }
    let ing = ingest_bytes(
        &sandbox,
        &ledger_mutex,
        &IngestRequest {
            session_id: inv_sid,
            file_name: "paper.tex",
            origin: "upload:paper.tex",
            raw_bytes: TEX.as_bytes(),
            source_id_hint: Some("src-1"),
            section_filter: None,
            title: Some("Paper"),
        },
    )
    .unwrap();
    let sk = pin_source_and_build_skeleton(
        &state,
        inv_sid,
        &ing.source_id,
        Some(PaperKey::parse("arxiv:2401.10002").unwrap()),
        None,
        None,
    )
    .unwrap();
    let thm_tag = sk
        .skeleton
        .nodes
        .iter()
        .filter_map(|n| n.tag.clone())
        .next()
        .unwrap_or_else(|| "T1".into());
    {
        let l = ledger_mutex.lock().unwrap();
        l.append(inv_sid, "investigation.map", 1, &json!({ "nodes": [{ "id": "old-node", "kind": "claim" }], "edges": [] }))
            .unwrap();
        l.append(inv_sid, "investigation.task.requested", 1, &json!({ "task": "old_task" }))
            .unwrap();
    }
    let _ = thm_tag;

    // Leg 2: SECOND investigation.started resets investigation state slice!
    {
        let l = ledger_mutex.lock().unwrap();
        l.append(inv_sid, MARKER_INVESTIGATION_STARTED, 1, &json!({ "restart": true })).unwrap();
    }
    let _ = pin_source_and_build_skeleton(
        &state,
        inv_sid,
        &ing.source_id,
        Some(PaperKey::parse("arxiv:2401.10002").unwrap()),
        None,
        None,
    )
    .unwrap();
    {
        let l = ledger_mutex.lock().unwrap();
        l.append(
            inv_sid,
            "investigation.map",
            1,
            &json!({ "nodes": [{ "id": "fresh-node", "kind": "claim" }], "edges": [] }),
        )
        .unwrap();
    }

    let ro = state.open_ledger_readonly().unwrap().unwrap();
    let all_inv = ro.read_session(inv_sid).unwrap();
    let inv_cache: ProjectionCache<DesktopInvestigationProjection> = ProjectionCache::new();
    let prefix_dir = tmp.path().join("inv-prefix");
    let prefix_ledger = Ledger::open_readwrite(&prefix_dir).unwrap();
    for (idx, ev) in all_inv.iter().enumerate() {
        prefix_ledger.append(inv_sid, &ev.kind, ev.schema_version, &ev.payload).unwrap();
        let got = inv_cache.get_or_update(&prefix_ledger, inv_sid).unwrap();
        let expected = fold_events::<DesktopInvestigationProjection>(&prefix_ledger.read_session(inv_sid).unwrap());
        assert_eq!(got, expected, "DesktopInvestigationProjection mismatch at seq {}", idx + 1);
    }

    // Malformed first handoff.packet in child must behave identically to infer_child_action_kind
    // (stop on first packet event and fall back to target_mode, NOT adopt a later packet).
    let parent = "adv-parent";
    let child = "adv-child";
    {
        let l = ledger_mutex.lock().unwrap();
        l.append(parent, MARKER_INVESTIGATION_STARTED, 1, &json!({})).unwrap();
    }
    state
        .save_meta(&SessionMeta { id: parent.into(), title: "Parent".into(), ..Default::default() })
        .unwrap();
    let ing_p = ingest_bytes(
        &sandbox,
        &ledger_mutex,
        &IngestRequest {
            session_id: parent,
            file_name: "p.tex",
            origin: "upload:p.tex",
            raw_bytes: TEX.as_bytes(),
            source_id_hint: Some("src-p"),
            section_filter: None,
            title: Some("P"),
        },
    )
    .unwrap();
    let sk_p = pin_source_and_build_skeleton(
        &state,
        parent,
        &ing_p.source_id,
        Some(PaperKey::parse("arxiv:2401.10002").unwrap()),
        None,
        None,
    )
    .unwrap();
    let tag = sk_p
        .skeleton
        .nodes
        .iter()
        .filter_map(|n| n.tag.clone())
        .next()
        .expect("skeleton node tag");
    let prior_pkt = build_search_wider_explore_request(&state, parent, &tag).unwrap().packet;
    {
        let l = ledger_mutex.lock().unwrap();
        l.append(
            parent,
            HANDOFF_SENT_EVENT,
            1,
            &json!({
                "child_session": child,
                "from": { "id": "S0" },
                "target_mode": "explore",
                "title": "Child Explore"
            }),
        )
        .unwrap();
        // Child event 1: malformed handoff.packet
        l.append(child, HANDOFF_PACKET_EVENT, 1, &json!({ "corrupted": true })).unwrap();
        // Child event 2: valid prior_work packet (must NOT be picked over broken first packet)
        l.append(child, HANDOFF_PACKET_EVENT, 1, &serde_json::to_value(&prior_pkt).unwrap())
            .unwrap();
        // Child event 3: verdict
        l.append(child, "idea.verdict", 1, &json!({ "status": "none_in_scope" })).unwrap();
    }

    let parent_events = ro.read_session(parent).unwrap();
    let child_events = ro.read_session(child).unwrap();
    let expected_statuses = child_handoff_statuses(&ro, &parent_events).unwrap();
    let cached_statuses = child_handoff_statuses_cached(&state, &ro, &parent_events).unwrap();
    assert_eq!(cached_statuses, expected_statuses);
    assert_eq!(cached_statuses.len(), 1);
    assert_eq!(cached_statuses[0].action_kind, "extend_explore");

    // Prefix parity for ChildStatusProjection across all child events.
    let ccache: ProjectionCache<ChildStatusProjection> = ProjectionCache::new();
    let cdir = tmp.path().join("child-prefix");
    let cledger = Ledger::open_readwrite(&cdir).unwrap();
    for ev in &child_events {
        cledger.append(child, &ev.kind, ev.schema_version, &ev.payload).unwrap();
        let got = ccache.get_or_update(&cledger, child).unwrap();
        assert_eq!(got, fold_events::<ChildStatusProjection>(&cledger.read_session(child).unwrap()));
    }

    // Exercise handle_get_handoffs cache hits + live HTTP /handoffs & /investigation/mapview.
    drop(ledger_mutex);
    let hits_before = state.projections.child_status.stats().hits;
    let (_, direct_h) = desktop_server::handoff::handle_get_handoffs(&state, parent).unwrap();
    assert_eq!(direct_h["child_statuses"][0]["action_kind"], "extend_explore");
    assert_eq!(state.projections.child_status.stats().hits, hits_before + 1);

    let srv = start_desktop_server(test_cfg(tmp.path(), None, None, None)).unwrap();
    let port = srv.addr.port();
    let tok = srv.info.token.clone();
    let (st1, h1) = http_get_json(port, &tok, &format!("/api/sessions/{parent}/handoffs"));
    assert_eq!(st1, 200, "{h1}");
    assert_eq!(h1["child_statuses"][0]["action_kind"], "extend_explore");
    let (st_mv, mv) = http_get_json(port, &tok, &format!("/api/sessions/{inv_sid}/investigation/mapview"));
    assert_eq!(st_mv, 200, "{mv}");
    assert!(!mv.to_string().contains("old-node"), "second start reset leaked old map: {mv}");
    srv.shutdown();
}

fn build_realistic_solve_session(ledger: &Ledger, sid: &str, steps_count: usize) {
    let symbols = vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }];
    let assumptions = vec![SetupAssumption { id: "a1".into(), text: "x real".into() }];
    let math_sha = compute_math_sha256(&symbols, &BTreeMap::new(), &assumptions, "");
    let solver = RoleModel { provider: "openai".into(), model: "gpt-5".into() };
    let verifier = RoleModel { provider: "anthropic".into(), model: "claude-sonnet-4-6".into() };
    let setup = SolveSetup {
        revision: 1,
        statement: "Prove polynomial identity".into(),
        task_kind: TaskKind::Calculate,
        target: SolveTarget {
            description: "Structured proof".into(),
            form: TargetForm::Proof,
            order: None,
            digits: None,
        },
        done: vec![],
        conventions: String::new(),
        symbols,
        dimensions: BTreeMap::new(),
        assumptions,
        given_source: None,
        sources: vec![],
        roles: SolveRoles { solver, verifier, compute: None },
        budgets: SolveBudgets::default(),
        review: ReviewPolicy::ProseOnly,
        tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(),
        origin: None,
        math_sha256: math_sha,
    };

    let shared_blob = ledger
        .put_blob(&serde_json::to_vec(&json!({ "code": "simplify((x - 1)*(x + 1) - (x**2 - 1))" })).unwrap())
        .unwrap();

    ledger.append_with_hash(sid, MARKER_SOLVE_STARTED, 1, &json!({})).unwrap();
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &serde_json::to_value(&setup).unwrap())
        .unwrap();

    for i in 1..=steps_count {
        let cid = format!("call-{i}");
        let eid = format!("e-{i}");
        ledger.append_with_hash(sid, "model.request", 1, &json!({ "role": "solver", "provider": "openai", "model": "gpt-5" })).unwrap();
        ledger.append_with_hash(sid, "model.response", 1, &json!({ "usage": { "input_tokens": 120, "output_tokens": 45 } })).unwrap();
        ledger.append_with_hash(sid, event_kinds::TOOL_REQUEST, 1, &json!({ "call_id": cid, "tool": "sympy_eval", "caller": "solver:solve", "args": { "blob": shared_blob } })).unwrap();
        ledger.append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": cid, "ok": true, "result": { "value": "0", "error": null } })).unwrap();
        let deps = if i > 1 { vec![format!("e-{}", i - 1)] } else { vec![] };
        ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
            "entry_id": eid, "entry_type": "symbolic_computation", "summary": format!("Step {i}"),
            "details": "Algebraic simplification", "depends_on": deps, "tool_call_refs": [cid], "origin": { "role": "solver" }
        })).unwrap();
        ledger.append_with_hash(sid, event_kinds::SOLVE_CHECK, 1, &json!({
            "check_id": format!("chk-{i}"), "entry_id": format!("e-{i}"), "check": "identity_symbolic", "passed": true
        })).unwrap();
    }
}

#[test]
fn ledger_only_session_without_meta_uses_session_head_and_dedup_blob_receipts() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
    let sid = "adv-ledger-only";
    // Intentionally NO SessionMeta written on disk!
    build_realistic_solve_session(&ledger, sid, 8);
    drop(ledger);

    let srv = start_desktop_server(test_cfg(tmp.path(), None, None, None)).unwrap();
    let port = srv.addr.port();
    let tok = srv.info.token.clone();

    let (st_missing, _) = http_get_json(port, &tok, "/api/sessions/does-not-exist/solve/view");
    assert_eq!(st_missing, 404);

    let (st1, v1) = http_get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(st1, 200, "{v1}");
    assert_eq!(v1["steps"].as_array().unwrap().len(), 8);
    assert_eq!(v1["receipts"].as_array().unwrap().len(), 8);
    assert!(v1["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["code"].as_str().unwrap_or_default().contains("simplify")));

    // Append +1 event externally -> next GET /solve/view folds incrementally!
    let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-9",
                "entry_type": "final_answer",
                "summary": "Final",
                "details": "0",
                "depends_on": ["e-8"]
            }),
        )
        .unwrap();
    drop(ledger);

    let (st2, v2) = http_get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(st2, 200, "{v2}");
    assert_eq!(v2["steps"].as_array().unwrap().len(), 9);
    srv.shutdown();
}

#[test]
fn http_long_solve_session_latency_benchmark() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
    let sid = "adv-http-bench";
    // 2 + 65 * 6 = 392 events with shared SymPy blob + checks + model metrics.
    build_realistic_solve_session(&ledger, sid, 65);
    let total_events = ledger.read_session(sid).unwrap().len();
    assert!(total_events >= 390, "expected 390+ events, got {total_events}");

    // Uncached baseline: read full session + fold SolveViewProjection + build view.
    let t_before = Instant::now();
    for _ in 0..20 {
        let evs = ledger.read_session(sid).unwrap();
        let _ = build_solve_view_with_ledger(&evs, Some(&ledger), false, json!({}), json!({}), true);
    }
    let avg_before_ms = t_before.elapsed().as_secs_f64() * 1000.0 / 20.0;
    drop(ledger);

    let srv = start_desktop_server(test_cfg(tmp.path(), None, None, None)).unwrap();
    let port = srv.addr.port();
    let tok = srv.info.token.clone();

    // Warm up cache once via HTTP.
    let (st0, _) = http_get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(st0, 200);

    let t_after_hit = Instant::now();
    for _ in 0..20 {
        let (st, v) = http_get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
        assert_eq!(st, 200);
        assert_eq!(v["steps"].as_array().unwrap().len(), 65);
    }
    let avg_after_hit_ms = t_after_hit.elapsed().as_secs_f64() * 1000.0 / 20.0;

    let ledger_rw = Ledger::open_readwrite(tmp.path()).unwrap();
    let t_after_inc = Instant::now();
    for k in 1..=10 {
        ledger_rw
            .append_with_hash(
                sid,
                event_kinds::NOTE,
                1,
                &json!({ "text": format!("note-{k}") }),
            )
            .unwrap();
        let (st, _) = http_get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
        assert_eq!(st, 200);
    }
    let avg_after_inc_ms = t_after_inc.elapsed().as_secs_f64() * 1000.0 / 10.0;

    let t_sess = Instant::now();
    for _ in 0..10 {
        let (st, v) = http_get_json(port, &tok, &format!("/api/sessions/{sid}"));
        assert_eq!(st, 200);
        assert!(v.get("solve").is_some());
    }
    let avg_session_get_ms = t_sess.elapsed().as_secs_f64() * 1000.0 / 10.0;

    println!(
        "[H3 HTTP benchmark | {total_events} events] before_uncached={avg_before_ms:.2}ms | http_solve_view_hit={avg_after_hit_ms:.2}ms | http_solve_view_plus1={avg_after_inc_ms:.2}ms | http_get_session={avg_session_get_ms:.2}ms"
    );
    assert!(
        avg_after_hit_ms < 300.0 && avg_after_inc_ms < 300.0,
        "HTTP cached /solve/view exceeded 300ms: hit={avg_after_hit_ms:.2}ms inc={avg_after_inc_ms:.2}ms"
    );
    srv.shutdown();
}
