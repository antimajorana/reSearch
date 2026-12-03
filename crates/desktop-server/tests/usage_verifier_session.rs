//! v0.3.1 audit F5/F6: a Solve session's CLI verifier turns run in the audit session
//! `verifier:<sid>-vrf`. Their tokens (cache reads included) must reach the session's usage line
//! (top bar), `GET /api/sessions/{id}` and the global Settings > Usage totals. Each review counts
//! as one model call there, as in the run bar (`verifier.request`), so the two counters agree.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::start_desktop_server;
use desktop_server::state::{now_ms, SessionMeta};
use ledger::Ledger;
use serde_json::{json, Value};
use tempfile::TempDir;

const SID: &str = "s-vrf-usage";
const VRF: &str = "verifier:s-vrf-usage-vrf";

#[test]
fn cli_verifier_audit_session_is_folded_into_parent_usage() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let ledger = Ledger::open(&data_dir).unwrap();
    let t0 = now_ms() - 60_000;

    let meta = SessionMeta { id: SID.into(), title: "Verifier usage".into(), created_ms: t0, ..Default::default() };
    let dir = data_dir.join("sessions").join(SID);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("meta.json"), serde_json::to_vec_pretty(&meta).unwrap()).unwrap();

    // Solver: two ChatGPT calls in the parent session.
    ledger.append_with_ts(SID, "session.start", 1, &json!({ "provider": "chatgpt-responses", "model": "gpt-5" }), t0).unwrap();
    for i in 0..2 {
        ledger.append_with_ts(SID, "model.request", 1, &json!({ "turn": 1, "model": "gpt-5" }), t0 + 10 + i).unwrap();
        ledger.append_with_ts(SID, "model.response", 1, &json!({
            "turn": 1, "model": "gpt-5", "usage": { "input_tokens": 100, "output_tokens": 10 }
        }), t0 + 20 + i).unwrap();
    }
    ledger.append_with_ts(SID, "verifier.request", 1, &json!({ "batch_id": "rv-cli-1-ab", "audit_session": VRF }), t0 + 30).unwrap();

    // Claude Code verifier turn in the audit session: 5 provider turns, with cache reads.
    ledger.append_with_ts(VRF, "verifier.cli_start", 1, &json!({
        "route": "claude-code-cli", "model_requested": "sonnet", "caller": "verifier:solve", "role": "verifier"
    }), t0 + 40).unwrap();
    ledger.append_with_ts(VRF, "model.tool_use", 1, &json!({ "id": "t1", "name": "mcp__core__report_verdict", "generation_id": "msg_1" }), t0 + 41).unwrap();
    ledger.append_with_ts(VRF, "cli.result", 1, &json!({
        "num_turns": 5,
        "usage": { "input_tokens": 98, "output_tokens": 2136, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 24 }
    }), t0 + 50).unwrap();
    drop(ledger);

    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let port = srv.addr.port();
    let token = srv.info.token.clone();
    let hdr = [("X-ReSearch-Token", token.as_str())];

    let (st, _, raw) = raw_http(port, "GET", &format!("/api/usage?session_id={SID}"), &hdr, b"");
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));
    let filt: Value = serde_json::from_slice(&raw).unwrap();
    let sess = &filt["session"];
    // 2 solver calls + 1 review (the run bar's unit), although the review used 5 provider turns.
    assert_eq!(sess["calls"], 3, "{filt}");
    assert_eq!(sess["input_tokens"], 298, "{filt}");
    assert_eq!(sess["output_tokens"], 2156, "{filt}");
    assert_eq!(sess["cached_tokens"], 1024, "{filt}");

    let (st_s, _, raw_s) = raw_http(port, "GET", &format!("/api/sessions/{SID}"), &hdr, b"");
    assert_eq!(st_s, 200);
    let sess_json: Value = serde_json::from_slice(&raw_s).unwrap();
    assert_eq!(sess_json["usage"]["calls"], 3, "{sess_json}");

    let (st_all, _, raw_all) = raw_http(port, "GET", "/api/usage", &hdr, b"");
    assert_eq!(st_all, 200);
    let all: Value = serde_json::from_slice(&raw_all).unwrap();
    assert_eq!(all["totals"]["all_time"]["calls"], 3, "{all}");
    assert_eq!(all["totals"]["all_time"]["cached_tokens"], 1024, "{all}");
    let rows = all["by_session"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "the audit session is never its own row: {all}");
    assert_eq!(rows[0]["session_id"], SID);
    let cli = all["by_provider_model"].as_array().unwrap().iter()
        .find(|r| r["provider"] == "claude-cli" && r["model"] == "sonnet")
        .unwrap_or_else(|| panic!("missing claude-cli verifier row: {all}"));
    assert_eq!(cli["calls"], 1);
    assert_eq!(cli["output_tokens"], 2136, "the review keeps all its tokens: {all}");

    srv.shutdown();
}
