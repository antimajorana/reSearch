//! End-to-end HTTP integration test for Explore conversation turns (`POST /api/sessions/{id}/messages`)
//! over subscription CLIs (`claude-cli` and `antigravity`) with `DESKTOP_MODE_EXPLORE_CLI_ENABLED = true`.

mod common;

use cli_route::testkit::FakeCli;
use common::{raw_http, test_cfg};
use desktop_server::cli_turn_explore::EVENT_IDEA_CHAT_CITATIONS;
use desktop_server::idea::EVENT_IDEA_PAPER;
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::tool_profile::{explore_v1, PROFILE_EXPLORE_V1};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn clear_env_auth() {
    for var in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "RE_SEARCH_ALLOW_ENV_AUTH",
    ] {
        std::env::remove_var(var);
    }
}

fn wait_for_turn_complete(
    port: u16,
    sid: &str,
    auth: &[(&str, &str)],
    ledger: &Ledger,
) -> Vec<ledger::Event> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, _, raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}"), auth, b"");
        let running = serde_json::from_slice::<Value>(&raw)
            .ok()
            .and_then(|v| v["running"].as_bool())
            .unwrap_or(true);
        let evs = ledger.read_session(sid).unwrap_or_default();
        if !running
            && evs
                .iter()
                .any(|e| e.kind == "session.end" || e.kind == "session.abort")
        {
            return evs;
        }
        assert!(
            Instant::now() < deadline,
            "Explore CLI turn for {sid} did not complete; events: {:?}",
            evs.iter().map(|e| &e.kind).collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn seed_explore_paper_and_read(data: &std::path::Path, sid: &str, caller: &str) {
    let env = ResearchEnv::new(data);
    let ledger_mux = Mutex::new(Ledger::open(data).unwrap());
    let rec = ingest_bytes(
        &env.sandbox(),
        &ledger_mux,
        &IngestRequest {
            session_id: sid,
            file_name: "paper_a.tex",
            origin: "upload",
            raw_bytes: b"line1 Krylov\nline2 Majorana\nline3 saturation\n",
            source_id_hint: Some("src-a"),
            section_filter: None,
            title: Some("Paper A"),
        },
    )
    .unwrap();
    drop(ledger_mux);

    let ledger = Ledger::open(data).unwrap();
    ledger
        .append_with_hash(
            sid,
            EVENT_IDEA_PAPER,
            1,
            &json!({
                "key": "arxiv:2501.01234",
                "source_id": rec.source_id,
                "origin": "upload",
                "text_basis": "tex",
                "status": "read_passages",
                "lines_sent": 2,
                "total_lines": 3
            }),
        )
        .unwrap();

    let evs = ledger.read_session(sid).unwrap();
    let path = rec.primary_path.as_deref().unwrap();
    let sha = evs
        .iter()
        .find(|e| e.kind == "source.ingested" && e.payload["source_id"] == rec.source_id)
        .unwrap()
        .payload["files_sha256"][path]
        .as_str()
        .unwrap()
        .to_string();

    // Credit lines 1-2 to this CLI caller so F4 citation check sees 1 matched + 1 unread.
    ledger
        .append_with_hash(
            sid,
            "tool.request",
            1,
            &json!({
                "call_id": "c-pre-read",
                "tool": "read_paper_lines",
                "caller": caller,
                "args": { "inline": json!({ "source_id": rec.source_id, "path": path, "start_line": 1, "end_line": 2 }).to_string() }
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "tool.result",
            1,
            &json!({
                "call_id": "c-pre-read",
                "ok": true,
                "result": {
                    "inline": json!({
                        "a_meta": {
                            "source_id": rec.source_id,
                            "path": path,
                            "file_sha256": sha,
                            "start_line": 1,
                            "end_line": 2,
                            "total_lines": 3
                        },
                        "lines": ["1: line1 Krylov", "2: line2 Majorana"]
                    }).to_string()
                }
            }),
        )
        .unwrap();
}

#[test]
fn explore_conversation_turn_runs_e2e_on_claude_cli_and_antigravity() {
    clear_env_auth();

    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();

    let fake_claude = FakeCli::new(tmp.path(), "fake-claude");
    let fake_agy = FakeCli::new_agy(tmp.path(), "fake-agy");

    let explore_ids: Vec<String> = explore_v1().mcp_defs().into_iter().map(|d| d.id).collect();
    let claude_tools: Vec<String> = explore_ids
        .iter()
        .map(|id| format!("mcp__core__{id}"))
        .collect();
    let agy_tools: Vec<String> = explore_ids
        .iter()
        .map(|id| format!("mcp_core_{id}"))
        .collect();

    let claude_reply = "Paper A discusses Krylov growth [arxiv:2501.01234: L1-2] and also mentions [arxiv:2501.01234: L3].";
    fake_claude.script(&[
        json!({
            "type": "system",
            "subtype": "init",
            "tools": claude_tools,
            "mcp_servers": [{ "name": "core", "status": "connected" }],
            "model": "claude-sonnet-4-6",
            "claude_code_version": "2.1.318",
            "apiKeySource": "none",
            "session_id": "cli-exp-1"
        })
        .to_string(),
        json!({
            "type": "assistant",
            "message": { "content": [{ "type": "text", "text": claude_reply }] }
        })
        .to_string(),
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "result": claude_reply,
            "num_turns": 1,
            "duration_ms": 5
        })
        .to_string(),
    ]);

    let agy_reply = "Antigravity sees [arxiv:2501.01234: L1-2] and unread [arxiv:2501.01234: L3].";
    fake_agy.script(&[
        json!({
            "event": "init",
            "conversation_id": "agy-exp-1",
            "init": {
                "permission_mode": "request-review",
                "tools": agy_tools,
                "model": "gemini-3.8-flash-medium",
                "cwd": "."
            }
        })
        .to_string(),
        json!({
            "event": "step_update",
            "step_update": {
                "step_index": 0,
                "step_type": "agent_response",
                "state": "DONE",
                "text_delta": agy_reply
            }
        })
        .to_string(),
        json!({
            "event": "result",
            "result": {
                "status": "SUCCESS",
                "response": agy_reply,
                "num_turns": 1,
                "duration_seconds": 0.1
            }
        })
        .to_string(),
    ]);

    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake_claude.exe.clone());
    cfg.agy_exe = Some(fake_agy.exe.clone());
    cfg.core_exe = Some(fake_claude.exe.clone());
    cfg.connection_env = Some(BTreeMap::new());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let auth = [
        ("X-ReSearch-Token", tok.as_str()),
        ("Content-Type", "application/json"),
    ];

    // Acknowledge Antigravity on this pre-merge branch.
    let (st_ack, _, raw_ack) =
        raw_http(port, "POST", "/api/connections/antigravity/acknowledge", &auth, b"{}");
    assert_eq!(st_ack, 200, "{}", String::from_utf8_lossy(&raw_ack));

    let ledger = Ledger::open(&data).unwrap();

    // 1. Explore conversation turn on `claude-cli`.
    let sid_cl = "s-exp-cli-cl";
    let create_cl = serde_json::to_vec(&json!({
        "id": sid_cl,
        "mode": "explore",
        "text": "Test Krylov growth in monitored chains.",
        "provider": "claude-cli",
        "offline": true,
        "queries": []
    }))
    .unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &auth, &create_cl);
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));
    seed_explore_paper_and_read(&data, sid_cl, &format!("claude-code-cli:{sid_cl}"));

    let msg_cl = serde_json::to_vec(&json!({
        "prompt": "Summarize Paper A.",
        "provider": "claude-cli",
        "model": "sonnet"
    }))
    .unwrap();
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid_cl}/messages"), &auth, &msg_cl);
    assert_eq!(st, 202, "claude-cli Explore turn rejected: {}", String::from_utf8_lossy(&raw));

    let evs_cl = wait_for_turn_complete(port, sid_cl, &auth, &ledger);
    assert!(
        evs_cl.iter().any(|e| e.kind == "session.end"),
        "expected session.end for claude-cli; got {:?}",
        evs_cl.iter().map(|e| (&e.kind, &e.payload)).collect::<Vec<_>>()
    );
    let cl_mcp: Value =
        serde_json::from_str(&fake_claude.read("mcp_copy.json").expect("claude mcp_copy.json")).unwrap();
    assert_eq!(
        cl_mcp["mcpServers"]["core"]["env"]["CORE_TOOL_PROFILE"],
        PROFILE_EXPLORE_V1
    );
    let cl_cites = evs_cl
        .iter()
        .find(|e| e.kind == EVENT_IDEA_CHAT_CITATIONS)
        .expect("expected idea.chat_citations on claude-cli");
    // Pre-turn reads before turn_start_seq must not be credited under F4; both citations are unread.
    assert_eq!(cl_cites.payload["matched_count"], 0);
    assert_eq!(cl_cites.payload["unread_count"], 2);
    assert!(!cl_cites.payload.to_string().to_ascii_lowercase().contains("verified"));

    // 2. Explore conversation turn on `antigravity`.
    let sid_agy = "s-exp-cli-agy";
    let create_agy = serde_json::to_vec(&json!({
        "id": sid_agy,
        "mode": "explore",
        "text": "Test Krylov growth in monitored chains.",
        "provider": "antigravity",
        "offline": true,
        "queries": []
    }))
    .unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &auth, &create_agy);
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));
    seed_explore_paper_and_read(&data, sid_agy, &format!("antigravity:{sid_agy}"));

    let msg_agy = serde_json::to_vec(&json!({
        "prompt": "Summarize Paper A on Antigravity.",
        "provider": "antigravity",
        "model": "gemini-3.8-flash-medium"
    }))
    .unwrap();
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid_agy}/messages"), &auth, &msg_agy);
    assert_eq!(st, 202, "antigravity Explore turn rejected: {}", String::from_utf8_lossy(&raw));

    let evs_agy = wait_for_turn_complete(port, sid_agy, &auth, &ledger);
    assert!(
        evs_agy.iter().any(|e| e.kind == "session.end"),
        "expected session.end for antigravity; got {:?}",
        evs_agy.iter().map(|e| (&e.kind, &e.payload)).collect::<Vec<_>>()
    );
    let agy_mcp: Value =
        serde_json::from_str(&fake_agy.read("mcp_copy.json").expect("agy mcp_copy.json")).unwrap();
    assert_eq!(
        agy_mcp["mcpServers"]["core"]["env"]["CORE_TOOL_PROFILE"],
        PROFILE_EXPLORE_V1
    );
    let agy_cites = evs_agy
        .iter()
        .find(|e| e.kind == EVENT_IDEA_CHAT_CITATIONS)
        .expect("expected idea.chat_citations on antigravity");
    // Pre-turn reads before turn_start_seq must not be credited under F4; both citations are unread.
    assert_eq!(agy_cites.payload["matched_count"], 0);
    assert_eq!(agy_cites.payload["unread_count"], 2);
    assert!(!agy_cites.payload.to_string().to_ascii_lowercase().contains("verified"));
}
