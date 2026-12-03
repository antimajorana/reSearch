//! F20 regression: `POST /idea/continue` at the Search stage must not read the chat-model
//! `provider` (sent by the client's model picker) as a literature-service filter.
//!
//! Loopback mocks only; zero live network calls, zero model calls, zero third-party paper text.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::idea::{
    append_explore_session_start, build_idea_statement, next_stage, IdeaPreset, IdeaStage,
    EVENT_IDEA_BRIEF, EVENT_IDEA_SEARCH_PLANNED, EVENT_IDEA_STAGE,
};
use desktop_server::start_desktop_server;
use ledger::Ledger;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use tempfile::TempDir;

const IDEA: &str = "Use Krylov complexity and Lanczos coefficients to detect the monitored Majorana chain transition.";

fn spawn_mock_lit_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.org/abs/2501.01234v1</id>
    <title>Synthetic Krylov Fixture</title>
    <summary>Self-written fixture abstract about Lanczos growth.</summary>
    <published>2025-01-10T00:00:00Z</published>
    <author><name>A. Author</name></author>
  </entry>
</feed>"#;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/atom+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://{addr}")
}

#[test]
fn continue_at_search_ignores_chat_model_provider() {
    let lit_base = spawn_mock_lit_server();
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, Some(&lit_base))).unwrap();
    let port = srv.addr.port();
    let auth = [("X-ReSearch-Token", srv.info.token.as_str()), ("Content-Type", "application/json")];
    let ledger = Ledger::open(&data_dir).unwrap();

    for (sid, chat_provider) in [("s-f20-chatgpt", "chatgpt"), ("s-f20-claude", "claude-cli")] {
        // Seed a session whose next stage is post-Brief Search (Sharpen finished).
        let stmt = build_idea_statement(1, IDEA, &[], &[]).unwrap();
        append_explore_session_start(&ledger, sid, IdeaPreset::Quick, false, &stmt).unwrap();
        ledger.append(sid, EVENT_IDEA_BRIEF, 1, &json!({ "idea_rev": 1 })).unwrap();
        ledger.append(sid, EVENT_IDEA_STAGE, 1, &json!({ "stage": "sharpen", "state": "finished" })).unwrap();
        assert_eq!(next_stage(&ledger.read_session(sid).unwrap()), Some(IdeaStage::Search));

        // The body the Explore page sends: the model picker's choice plus the queries to run.
        let body = serde_json::to_vec(&json!({
            "provider": chat_provider,
            "model": "model-x",
            "reasoning_effort": "high",
            "queries": [{ "provider": "arxiv", "q": "Krylov complexity Majorana" }],
        }))
        .unwrap();
        let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/idea/continue"), &auth, &body);
        let text = String::from_utf8_lossy(&raw).to_string();
        assert!(!text.contains("unknown provider"), "{chat_provider}: status {st}, body {text}");
        assert_eq!(st, 200, "{chat_provider}: {text}");

        // A plan is only appended when no literature filter is active, and the stage must run.
        let evs = ledger.read_session(sid).unwrap();
        assert!(evs.iter().any(|e| e.kind == EVENT_IDEA_SEARCH_PLANNED), "{chat_provider}: no search plan");
        assert!(
            evs.iter().any(|e| e.kind == EVENT_IDEA_STAGE
                && e.payload["stage"] == "search"
                && e.payload["state"] == "requested"),
            "{chat_provider}: Search stage never requested"
        );
    }
}
