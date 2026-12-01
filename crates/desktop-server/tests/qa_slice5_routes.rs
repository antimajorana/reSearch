//! Integration regression tests for `qa-fix-5-explore` (QA-05, QA-45, QA-46, QA-47, QA-56, assets).

mod common;

use common::{raw_http, test_cfg};
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::cli_turn_explore::{
    check_explore_cli_citations, record_explore_cli_citations, EVENT_IDEA_CHAT_CITATIONS,
};
use desktop_server::idea::{
    append_explore_session_start, build_idea_statement, IdeaPreset, EVENT_IDEA_PAPER,
    EVENT_IDEA_STAGE,
};
use desktop_server::idea_view;
use desktop_server::mode_driver::driver_for;
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::DesktopState;
use ledger::Ledger;
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::lit_providers::LitProvider;
use research_tools::paper_key::Mode;
use research_tools::prior_work::PriorWorkStatus;
use research_tools::prior_work_wording::{format_coverage_scope, format_verdict_sentence};
use research_tools::search_coverage::{
    compute_coverage, CoverageInput, ExplorePreset, LibraryCoverage, PerspectiveKind,
    QueryCoverageRecord, QueryOutcomeStatus,
};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

#[test]
fn qa05_qa47_offline_search_never_emits_finished_and_idle_run_bar_points_to_sharpen() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let port = srv.addr.port();
    let auth = [
        ("X-ReSearch-Token", srv.info.token.as_str()),
        ("Content-Type", "application/json"),
    ];

    let create = serde_json::to_vec(&json!({
        "id": "s-qa05-offline",
        "mode": "explore",
        "text": "Synthetic offline spectral flow idea for stage honesty check.",
        "offline": true,
        "preset": "standard",
        "queries": []
    }))
    .unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &auth, &create);
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    // Ledger must NEVER record `idea.stage` Finished for `search` when offline.
    let ledger = Ledger::open(&data_dir).unwrap();
    let events = ledger.read_session("s-qa05-offline").unwrap();
    assert!(
        !events.iter().any(|e| {
            e.kind == EVENT_IDEA_STAGE
                && e.payload["stage"] == "search"
                && e.payload["state"] == "finished"
        }),
        "offline Explore session must never emit finished for Search stage"
    );

    // View must render Search as Offline (null run_state) and RunBar idle -> sharpen.
    let (st_g, _, get_raw) = raw_http(port, "GET", "/api/sessions/s-qa05-offline", &auth, b"");
    assert_eq!(st_g, 200);
    let body: Value = serde_json::from_slice(&get_raw).unwrap();
    let idea = &body["idea"];
    assert_eq!(idea["offline"], true);
    assert_eq!(idea["empty_state"]["code"], "offline_library_only");
    let search_stage = idea["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "search")
        .unwrap();
    assert_eq!(search_stage["stored_state"], "offline");
    assert!(search_stage["run_state"].is_null());
    assert_eq!(search_stage["run_state_label"], "Offline");
    assert_ne!(search_stage["run_state_label"], "Done");
    assert_eq!(idea["next_stage"], "sharpen");
    assert_eq!(idea["run_bar"]["state"], "idle");
    assert_eq!(idea["run_bar"]["label"], "Not started");
    assert_eq!(idea["run_bar"]["action"], "continue");
    assert_eq!(idea["run_bar"]["stage"], "sharpen");

    // Older ledgers that already contain an offline `search: finished` event also project honestly.
    ledger
        .append_with_hash(
            "s-qa05-offline",
            EVENT_IDEA_STAGE,
            1,
            &json!({ "stage": "search", "state": "finished", "request_id": "legacy-r1" }),
        )
        .unwrap();
    let legacy_events = ledger.read_session("s-qa05-offline").unwrap();
    let legacy_view = idea_view::view(&legacy_events, false);
    let legacy_search = legacy_view["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "search")
        .unwrap();
    assert_eq!(legacy_search["stored_state"], "offline");
    assert!(legacy_search["run_state"].is_null());
    assert_eq!(legacy_search["run_state_label"], "Offline");

    srv.shutdown();
}

#[test]
fn qa45_qa46_cli_citations_emit_canonical_schema_and_view_surfaces_conversation_and_citations() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let sid = "s-qa45-cites";

    let env = ResearchEnv::new(&data);
    let ledger = Ledger::open(&data).unwrap();
    let stmt = build_idea_statement(1, "Canonical Explore citation unification test.", &[], &[]).unwrap();
    append_explore_session_start(&ledger, sid, IdeaPreset::Standard, true, &stmt).unwrap();

    let mux = Mutex::new(Ledger::open(&data).unwrap());
    let rec = ingest_bytes(
        &env.sandbox(),
        &mux,
        &IngestRequest {
            session_id: sid,
            file_name: "paper.tex",
            origin: "upload",
            raw_bytes: b"line1\nline2\nline3\n",
            source_id_hint: Some("src-qa45"),
            section_filter: None,
            title: Some("Synthetic Paper"),
        },
    )
    .unwrap();
    drop(mux);

    ledger
        .append_with_hash(
            sid,
            EVENT_IDEA_PAPER,
            1,
            &json!({ "key": "arxiv:2501.07777", "source_id": rec.source_id, "origin": "upload", "text_basis": "tex", "status": "fetched", "lines_sent": 0, "total_lines": 3 }),
        )
        .unwrap();

    let pre = ledger.read_session(sid).unwrap();
    let path = rec.primary_path.as_deref().unwrap();
    let sha = pre
        .iter()
        .find(|e| e.kind == "source.ingested" && e.payload["source_id"] == rec.source_id)
        .unwrap()
        .payload["files_sha256"][path]
        .as_str()
        .unwrap()
        .to_string();
    let since_seq = pre.last().unwrap().seq;
    let caller = format!("claude-code-cli:{sid}");

    ledger
        .append_with_hash(sid, "session.start", 1, &json!({ "route": "claude-cli", "prompt": "Check lines 1-2." }))
        .unwrap();
    ledger
        .append_with_hash(sid, "tool.request", 1, &json!({ "call_id": "c-1", "tool": "read_paper_lines", "caller": caller }))
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "tool.result",
            1,
            &json!({
                "call_id": "c-1",
                "ok": true,
                "result": {
                    "inline": json!({
                        "a_meta": { "source_id": rec.source_id, "path": path, "file_sha256": sha, "start_line": 1, "end_line": 2, "total_lines": 3 },
                        "lines": ["1: line1", "2: line2"]
                    }).to_string()
                }
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(sid, "model.response", 1, &json!({ "stop_reason": "end_turn" }))
        .unwrap();
    let reply = "Matched [arxiv:2501.07777: L1-2] and unread [arxiv:2501.07777: L3].";
    ledger.append_with_hash(sid, "model.text", 1, &json!({ "text": reply })).unwrap();

    let all_pre = ledger.read_session(sid).unwrap();
    let checked = check_explore_cli_citations(Some(&ledger), &all_pre, since_seq, &caller, reply);
    assert_eq!(checked.len(), 2);
    assert!(checked[0].read && checked[0].status == "matched" && checked[0].paper_key.as_deref() == Some("arxiv:2501.07777"));
    assert!(!checked[1].read && checked[1].status == "unread");

    let cfg = test_cfg(&data, None, None, None);
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), Arc::new(SseHub::new()), chatgpt);
    record_explore_cli_citations(&state, sid, since_seq, &caller, reply).unwrap();

    let post = ledger.read_session(sid).unwrap();
    let cite_ev = post.iter().find(|e| e.kind == EVENT_IDEA_CHAT_CITATIONS).unwrap();
    assert_eq!(cite_ev.payload["turn_seq"], since_seq);
    assert_eq!(cite_ev.payload["matched_count"], 1);
    assert_eq!(cite_ev.payload["unread_count"], 1);
    let cites_arr = cite_ev.payload["citations"].as_array().expect("canonical `citations` array");
    assert_eq!(cites_arr.len(), 2);
    assert_eq!(cites_arr[0]["paper_ref"], "arxiv:2501.07777");
    assert_eq!(cites_arr[0]["matched"], true);
    assert_eq!(cites_arr[1]["matched"], false);
    assert!(cite_ev.payload.get("cites").is_none(), "must emit canonical schema, not legacy `cites`");

    let view = idea_view::view(&post, false);
    assert_eq!(view["chat_citations"].as_array().unwrap().len(), 1);
    let conv = view["conversation"].as_array().unwrap();
    assert!(conv.iter().any(|m| m["role"] == "user" && m["text"] == "Check lines 1-2."));
    assert!(conv.iter().any(|m| m["role"] == "assistant" && m["text"].as_str().unwrap_or("").contains("L1-2")));
}

#[test]
fn qa56_perspective_labels_are_plain_english_and_explore_driver_registers_idea_actions_js() {
    let cov = compute_coverage(&CoverageInput {
        preset: ExplorePreset::Standard,
        perspectives: vec![
            ("p-1".into(), PerspectiveKind::OtherNames),
            ("p-2".into(), PerspectiveKind::SpecialCase),
            ("p-3".into(), PerspectiveKind::AdjacentField),
        ],
        queries: vec![
            QueryCoverageRecord {
                qid: "q-1".into(), provider: LitProvider::Arxiv, perspective_id: Some("p-1".into()),
                perspective_kind: Some(PerspectiveKind::OtherNames), status: QueryOutcomeStatus::Ok,
                hits: 2, cached: false, is_seed_lookup: false, found_papers: vec![],
            },
            QueryCoverageRecord {
                qid: "q-2".into(), provider: LitProvider::Inspire, perspective_id: Some("p-2".into()),
                perspective_kind: Some(PerspectiveKind::SpecialCase), status: QueryOutcomeStatus::Ok,
                hits: 1, cached: false, is_seed_lookup: false, found_papers: vec![],
            },
            QueryCoverageRecord {
                qid: "q-3".into(), provider: LitProvider::Arxiv, perspective_id: Some("p-3".into()),
                perspective_kind: Some(PerspectiveKind::AdjacentField), status: QueryOutcomeStatus::Ok,
                hits: 0, cached: false, is_seed_lookup: false, found_papers: vec![],
            },
        ],
        library: LibraryCoverage::default(),
        ..Default::default()
    });
    let scope = format_coverage_scope(&cov);
    assert!(scope.contains("other names (2 hits)"), "{scope}");
    assert!(scope.contains("special case (1 hit)"), "{scope}");
    assert!(scope.contains("adjacent field (0 results)"), "{scope}");
    assert!(!scope.contains("other_names"), "{scope}");
    assert!(!scope.contains("special_case"), "{scope}");
    assert!(!scope.contains("adjacent_field"), "{scope}");

    let sentence = format_verdict_sentence(PriorWorkStatus::NoneInScope, false, &[], &[], &cov);
    assert!(!sentence.contains("other_names"), "{sentence}");

    let assets = driver_for(Mode::Explore).assets();
    assert!(
        assets.iter().any(|a| a.path == "/assets/idea_actions.js"),
        "ExploreModeDriver must register /assets/idea_actions.js"
    );
}
