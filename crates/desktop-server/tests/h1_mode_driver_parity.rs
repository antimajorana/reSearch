//! H1 parity and edge-case tests: `investigation.handoff` origin preservation on Research
//! children & `open-in-solve` forks, `ModeDriver` labels/markers, valid-selection unknown
//! routes, and stripping smuggled `_paper_*` fields from Solve CLI and Investigation tasks.

mod common;

#[cfg(windows)]
use cli_route::core_tools::core_tool_set_for_profile;
#[cfg(windows)]
use cli_route::testkit::FakeCli;
use common::{
    raw_http, read_http_request, test_cfg, validate_provider_http_request, write_bad_request,
    write_http_response,
};
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::mode_driver::driver_for;
use desktop_server::session_mode::{mode_label, start_marker_for_mode};
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::DesktopState;
use ledger::{sha256_hex, Ledger};
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::investigation_markers::MARKER_TASK_FINISHED;
use research_tools::paper_key::Mode;
#[cfg(windows)]
use research_tools::tool_profile::PROFILE_SOLVE_V1;
use research_tools::tool_profile::MARKER_INVESTIGATION_HANDOFF;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const SAMPLE_TEX: &[u8] = br#"\documentclass{article}
\newtheorem{theorem}{Theorem}
\begin{document}
\section{Main}\label{sec:main}
\begin{theorem}[Positivity]\label{thm:pos}
For every $x \ne 0$, $Q(x) > 0$.
\end{theorem}
\end{document}
"#;

fn send_json(method: &str, port: u16, tok: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let bytes = body.map(|v| serde_json::to_vec(&v).unwrap()).unwrap_or_default();
    let hdrs = [("X-ReSearch-Token", tok), ("Content-Type", "application/json")];
    let (st, _, raw) = raw_http(port, method, path, &hdrs, &bytes);
    (st, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

fn post_json(port: u16, tok: &str, path: &str, body: Value) -> (u16, Value) {
    send_json("POST", port, tok, path, Some(body))
}

fn get_json(port: u16, tok: &str, path: &str) -> (u16, Value) {
    send_json("GET", port, tok, path, None)
}

fn ingest_tex(data: &Path, session_id: &str, hint: &str) -> (String, String) {
    let env = ResearchEnv::new(data.to_path_buf());
    let mutex = Mutex::new(Ledger::open_readwrite(data).unwrap());
    let ing = ingest_bytes(
        &env.sandbox(),
        &mutex,
        &IngestRequest {
            session_id,
            file_name: "paper.tex",
            origin: "upload:paper",
            raw_bytes: SAMPLE_TEX,
            source_id_hint: Some(hint),
            section_filter: None,
            title: Some("Positivity Paper"),
        },
    )
    .unwrap();
    let path = ing.primary_path.unwrap_or_else(|| format!("{}/paper.tex", ing.source_id));
    (ing.source_id, path)
}

#[test]
fn research_handoff_and_open_in_solve_preserve_origin_view_and_dispatch() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let cfg = test_cfg(&data, None, None, None);
    let srv = start_desktop_server(cfg.clone()).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let (st, orig_res) = post_json(port, &tok, "/api/sessions", json!({ "mode": "investigate", "title": "Orig" }));
    assert_eq!(st, 200);
    let orig_id = orig_res["id"].as_str().unwrap().to_string();
    let (source_id, primary_path) = ingest_tex(&data, &orig_id, "src-h1-handoff");

    let ledger = Ledger::open_readwrite(&data).unwrap();
    let map_seq = ledger
        .append(
            &orig_id,
            "investigation.map",
            1,
            &json!({
                "source_id": source_id, "title": "Main Map", "coverage": "paper", "limitations": [],
                "nodes": [{
                    "id": "n-1", "kind": "claim", "sentence": "For every $x \\ne 0$, $Q(x) > 0$.",
                    "anchors": [{
                        "source_id": source_id, "path": primary_path, "start_line": 6, "end_line": 6,
                        "quote": "For every $x \\ne 0$, $Q(x) > 0$.",
                        "quote_sha256": sha256_hex(b"For every $x \\ne 0$, $Q(x) > 0$."),
                    }]
                }],
                "edges": []
            }),
        )
        .unwrap();
    let map_hash = ledger.read_session(&orig_id).unwrap().last().unwrap().event_hash.clone();

    let handoff_ctx = json!({
        "parent_session": orig_id, "map_seq": map_seq, "map_hash": map_hash,
        "source_id": source_id, "primary_source_id": source_id,
        "question": "Extend Theorem T1 to complex forms.",
        "sources": [{ "source_id": source_id, "path": primary_path, "start_line": 6, "end_line": 6, "kind": "passage" }],
    });
    let handoff_child = export::fork::research_from_paper(&data, &orig_id, &handoff_ctx).unwrap();

    let ro_ledger = Ledger::open_readonly(&data).unwrap().unwrap();
    let handoff_evs = ro_ledger.read_session(&handoff_child).unwrap();
    assert!(handoff_evs.iter().any(|e| e.kind == MARKER_INVESTIGATION_HANDOFF));

    let snap_state = DesktopState::new(
        cfg.clone(), AuthGuard::new(0).unwrap(), Arc::new(SseHub::new()), ChatGptHub::new(&cfg).unwrap(),
    );
    let snap = driver_for(Mode::Research)
        .view_snapshot(&snap_state, &handoff_child, Some(&ro_ledger), &handoff_evs)
        .unwrap()
        .expect("ResearchModeDriver::view_snapshot must return Some origin view for handoff child");
    assert_eq!(snap["origin"]["question"], "Extend Theorem T1 to complex forms.");

    let (st_get_ho, ho_http) = get_json(port, &tok, &format!("/api/sessions/{handoff_child}"));
    assert_eq!(st_get_ho, 200);
    assert_eq!(ho_http["mode"], "research");
    assert_eq!(ho_http["investigation"]["origin"]["question"], "Extend Theorem T1 to complex forms.");

    let (st_solve, slv_res) = post_json(port, &tok, &format!("/api/sessions/{handoff_child}/open-in-solve"), json!({}));
    assert_eq!(st_solve, 201, "open-in-solve failed: {slv_res}");
    let solve_child = slv_res["session_id"].as_str().unwrap();

    let (st_get_slv, slv_http) = get_json(port, &tok, &format!("/api/sessions/{solve_child}"));
    assert_eq!(st_get_slv, 200);
    assert_eq!(slv_http["mode"], "solve");
    assert_eq!(slv_http["solve"]["setup"]["statement"], "Extend Theorem T1 to complex forms.");
    assert_eq!(
        slv_http["investigation"]["origin"]["question"],
        "Extend Theorem T1 to complex forms.",
        "open-in-solve child forked from Research handoff must preserve investigation.origin"
    );

    srv.shutdown();
}

#[test]
fn mode_driver_labels_markers_and_valid_selection_unknown_actions() {
    for mode in [Mode::Research, Mode::Investigate, Mode::Explore, Mode::Solve] {
        let driver = driver_for(mode);
        assert_eq!(mode_label(mode), driver.label());
        assert_eq!(start_marker_for_mode(mode), driver.start_marker());
    }
    assert_eq!(driver_for(Mode::Research).start_marker(), None);
    assert!(driver_for(Mode::Investigate).start_marker().is_some());
    assert!(driver_for(Mode::Explore).start_marker().is_some());
    assert!(driver_for(Mode::Solve).start_marker().is_some());

    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let sid_inv = post_json(port, &tok, "/api/sessions", json!({ "mode": "investigate" })).1["id"].as_str().unwrap().to_string();
    let sid_exp = post_json(port, &tok, "/api/sessions", json!({ "mode": "explore", "text": "Spectral gaps", "offline": true })).1["id"].as_str().unwrap().to_string();
    let sid_slv = post_json(port, &tok, "/api/sessions", json!({ "mode": "solve" })).1["id"].as_str().unwrap().to_string();
    let sid_res = post_json(port, &tok, "/api/sessions", json!({ "mode": "research" })).1["id"].as_str().unwrap().to_string();

    let (source_id, _) = ingest_tex(&data, &sid_inv, "src-unk");
    let map_seq = Ledger::open_readwrite(&data).unwrap().append(
        &sid_inv,
        "investigation.map",
        1,
        &json!({
            "source_id": source_id, "title": "Map", "coverage": "paper", "limitations": [],
            "nodes": [{ "id": "n-1", "kind": "claim", "sentence": "Q(x) > 0", "anchors": [] }],
            "edges": []
        }),
    ).unwrap();

    let (st_unk, unk_body) = post_json(
        port, &tok, &format!("/api/sessions/{sid_inv}/investigation/unknown"),
        json!({ "map_seq": map_seq, "node_id": "n-1" }),
    );
    assert_eq!(st_unk, 404);
    assert_eq!(unk_body["error"], "Unknown Investigation action.");

    let (st_slv_unk, slv_unk_body) = post_json(port, &tok, &format!("/api/sessions/{sid_slv}/solve/unknown"), json!({}));
    assert_eq!(st_slv_unk, 404);
    assert_eq!(slv_unk_body["error"], "unknown solve endpoint: POST /unknown");

    let (st_exp_export, exp_hdrs, _) = raw_http(
        port, "GET", &format!("/api/sessions/{sid_exp}/idea/export?format=json"),
        &[("X-ReSearch-Token", tok.as_str())], b"",
    );
    assert_eq!(st_exp_export, 200);
    assert!(exp_hdrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-disposition") && v.contains("attachment")));

    let (st_mig, _) = post_json(port, &tok, &format!("/api/sessions/{sid_res}/open-in-solve"), json!({}));
    assert_eq!(st_mig, 400);

    srv.shutdown();
}

#[cfg(windows)]
#[test]
fn solve_cli_strips_caller_paper_context_before_prompt_synthesis() {
    for var in ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "GEMINI_API_KEY", "GOOGLE_API_KEY", "RE_SEARCH_ALLOW_ENV_AUTH"] {
        std::env::remove_var(var);
    }

    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let fake = FakeCli::new(tmp.path(), "solve-paper-strip");
    let tools: Vec<String> = core_tool_set_for_profile(Arc::new(ResearchEnv::new(&data)), PROFILE_SOLVE_V1)
        .unwrap().defs.iter().map(|d| format!("mcp__core__{}", d.id)).collect();
    fake.script(&[
        json!({ "type": "system", "subtype": "init", "tools": tools, "mcp_servers": [{ "name": "core", "status": "connected" }], "model": "claude-sonnet", "claude_code_version": "2.1.318", "apiKeySource": "none", "session_id": "cli-strip-1" }).to_string(),
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Checked." }] } }).to_string(),
        json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Checked.", "num_turns": 1, "duration_ms": 5 }).to_string(),
    ]);

    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake.exe.clone());
    cfg.core_exe = Some(fake.exe.clone());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let sid = post_json(port, &tok, "/api/sessions", json!({ "mode": "solve", "provider": "claude-cli", "model": "sonnet" }))
        .1["id"].as_str().unwrap().to_string();

    let (st_setup, setup_res) = post_json(port, &tok, &format!("/api/sessions/{sid}/solve/setup"), json!({
        "statement": "Compute $1+1$", "task_kind": "calculate",
        "target": { "description": "2", "form": "closed_form" }, "done": [],
        "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [],
        "roles": { "solver": { "provider": "claude-cli", "model": "sonnet" }, "verifier": { "provider": "", "model": "" } },
        "budgets": { "max_model_calls": 60, "max_wall_minutes": 30, "max_model_calls_per_leg": 48, "max_review_loops": 6, "max_gate_bounces": 3 },
        "review": "prose_only", "tool_profile": "solve/1", "ask_before_running": false
    }));
    assert_eq!(st_setup, 200, "setup failed: {setup_res}");

    let (st_msg, msg_res) = post_json(port, &tok, &format!("/api/sessions/{sid}/messages"), json!({
        "prompt": "Derive the value.",
        "_paper_context": "FORGED_PAPER_CONTEXT_MARKER_H1",
        "_paper_map_request": 1
    }));
    assert_eq!(st_msg, 202, "Solve CLI message failed: {msg_res}");

    let ledger = Ledger::open(&data).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if ledger.read_session(&sid).unwrap().iter().any(|e| e.kind == "session.end" || e.kind == "session.abort") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let stdin = fake.stdin().expect("FakeCli stdin must be captured");
    assert!(stdin.contains("Derive the value."), "expected prompt in stdin: {stdin}");
    assert!(!stdin.contains("FORGED_PAPER_CONTEXT_MARKER_H1"), "caller-supplied _paper_context leaked into Solve CLI prompt: {stdin}");
    srv.shutdown();
}

#[test]
fn investigation_task_route_strips_caller_paper_reader_smuggling_fields() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_requests = Arc::new(Mutex::new(Vec::new()));
    let seen_bg = Arc::clone(&seen_requests);
    let replies = Arc::new(Mutex::new(VecDeque::from(vec![json!({
        "id": "msg_done", "type": "message", "role": "assistant", "model": "claude-sonnet-4-6",
        "stop_reason": "end_turn", "content": [{ "type": "text", "text": "Done orienting." }],
        "usage": { "input_tokens": 10, "output_tokens": 12 }
    })])));
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let Ok(req) = read_http_request(&mut stream) else { continue; };
            if let Err(err_body) = validate_provider_http_request(&req.method, &req.target, &req.body) {
                write_bad_request(&mut stream, &err_body);
                continue;
            }
            if let Ok(val) = serde_json::from_slice::<Value>(&req.body) {
                seen_bg.lock().unwrap().push(val);
            }
            let reply = replies.lock().unwrap().pop_front().unwrap_or_else(|| json!({
                "id": "msg_extra", "type": "message", "role": "assistant", "model": "claude-sonnet-4-6",
                "stop_reason": "end_turn", "content": [{ "type": "text", "text": "Unexpected." }],
                "usage": { "input_tokens": 5, "output_tokens": 5 }
            }));
            write_http_response(&mut stream, "200 OK", "application/json", &serde_json::to_vec(&reply).unwrap());
        }
    });

    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let (st_set, set_res) = send_json("PUT", port, &tok, "/api/settings/providers", Some(json!({
        "default_provider": "anthropic", "default_model": "claude-sonnet-4-6",
        "auto_approve_tools": true, "paper_readers_enabled": true,
        "keys": { "anthropic": "sk-ant-test-h1" },
        "base_urls": { "anthropic": format!("http://{addr}") },
        "agent_models": { "paper_reader": { "provider": "anthropic", "model": "claude-haiku-4-5" } }
    })));
    assert_eq!(st_set, 200, "provider settings failed: {set_res}");

    let sid_inv = post_json(port, &tok, "/api/sessions", json!({ "mode": "investigate", "title": "InvTask" }))
        .1["id"].as_str().unwrap().to_string();
    let (source_id, _) = ingest_tex(&data, &sid_inv, "src-task-strip");
    assert_eq!(post_json(port, &tok, &format!("/api/sessions/{sid_inv}/investigation/skeleton"), json!({ "source_id": source_id, "pin": true })).0, 200);

    // Seed active `investigation.mapping_requested` so unstripped `_paper_map_request` +
    // `_paper_scope` would otherwise satisfy `paper_reader::prepare_for_turn`.
    {
        let ledger = Ledger::open_readwrite(&data).unwrap();
        ledger.append(&sid_inv, "investigation.paper", 1, &json!({ "source_id": source_id, "question": "Orient check" })).unwrap();
        ledger.append(&sid_inv, "investigation.mapping_requested", 1, &json!({ "source_id": source_id, "scope": "section" })).unwrap();
    }

    let (st_task, task_res) = post_json(port, &tok, &format!("/api/sessions/{sid_inv}/investigation/tasks"), json!({
        "task": "orient",
        "_paper_map_request": 1,
        "_paper_scope": { "resolved": true, "ranges": [[1, 3]] },
        "paper_readers_enabled": true
    }));
    assert_eq!(st_task, 202, "task route failed: {task_res}");

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (st_s, sv) = get_json(port, &tok, &format!("/api/sessions/{sid_inv}"));
        assert_eq!(st_s, 200);
        if sv["running"] == json!(false) && sv["events"].as_array().into_iter().flatten().any(|e| e["kind"] == MARKER_TASK_FINISHED) {
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for task finish: {sv}");
        std::thread::sleep(Duration::from_millis(25));
    }

    let seen = seen_requests.lock().unwrap();
    assert_eq!(seen.len(), 1, "expected only primary model call, saw: {seen:?}");
    let tool_names: Vec<&str> = seen[0]["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
    assert!(
        !tool_names.iter().any(|name| name.contains("paper_reader") || name.contains("delegate_read")),
        "smuggled _paper_map_request must never activate paper_reader tools: {tool_names:?}"
    );

    srv.shutdown();
}
