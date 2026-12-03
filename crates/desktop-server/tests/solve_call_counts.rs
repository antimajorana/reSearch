//! v0.3.1 re-test (F5 follow-up): when a Solve session ends Done, `solve.done`'s model-call total
//! (through the fold, which applies `solve.done_calls`), the run bar (`/solve/view`
//! `run_state.model_calls_used`) and the top bar (`/api/usage?session_id=` `session.calls`) are the
//! same number, although calls follow `solve_finish` (the closing reply, the CLI `cli.result`).

#[cfg(windows)]
mod cli_support;
mod common;

use common::{raw_http, test_cfg, MockHttp, MockReply};
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::solve_model::{compute_entry_sha256, compute_math_sha256, event_kinds};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn get(port: u16, tok: &str, path: &str) -> Value {
    let (st, _, raw) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    assert_eq!(st, 200, "{path}: {}", String::from_utf8_lossy(&raw));
    serde_json::from_slice(&raw).unwrap()
}

/// Wait until the run is Done and no turn runs, then return (done total, run bar, top bar).
fn counts_at_end(port: u16, tok: &str, sid: &str) -> (u64, u64, u64) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut view = Value::Null;
    while Instant::now() < deadline {
        view = get(port, tok, &format!("/api/sessions/{sid}/solve/view"));
        if view["run_state"]["running"] == false && view["done"].is_object() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(view["done"].is_object(), "run never finished: {view}");
    let mc = &view["done"]["model_calls"];
    let done_total = ["solver", "verifier", "workers"].iter().map(|k| mc[*k].as_u64().unwrap_or(0)).sum();
    let run_bar = view["run_state"]["model_calls_used"].as_u64().expect("run bar count");
    let usage = get(port, tok, &format!("/api/usage?session_id={sid}"));
    let top_bar = usage["session"]["calls"].as_u64().expect("top bar count");
    (done_total, run_bar, top_bar)
}

fn anthropic(id: &str, stop: &str, content: Value) -> MockReply {
    MockReply {
        status: 200,
        content_type: "application/json",
        body: serde_json::to_vec(&json!({
            "id": id, "type": "message", "role": "assistant", "model": "claude-sonnet-4-5",
            "stop_reason": stop, "content": content, "usage": { "input_tokens": 30, "output_tokens": 20 }
        }))
        .unwrap(),
    }
}

fn openai_verdict() -> MockReply {
    let args = json!({ "verdicts": [{ "entry_id": "e-2", "verdict": "accepted", "summary": "Valid.", "checks_cited": [] }] });
    MockReply {
        status: 200,
        content_type: "application/json",
        body: serde_json::to_vec(&json!({
            "id": "chatcmpl_1", "object": "chat.completion", "model": "gpt-4.1",
            "choices": [{ "index": 0, "finish_reason": "tool_calls", "message": { "role": "assistant", "content": null,
                "tool_calls": [{ "id": "call_v1", "type": "function", "function": { "name": "report_verdict", "arguments": args.to_string() } }] } }],
            "usage": { "prompt_tokens": 40, "completion_tokens": 18, "total_tokens": 58 }
        }))
        .unwrap(),
    }
}

/// In-core: `solve.done` is written at `solve_finish` (2 solver + 1 verifier); the closing
/// `end_turn` reply that follows makes it 4 everywhere.
#[test]
fn in_core_closing_reply_is_counted_in_solve_done_run_bar_and_top_bar() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-counts-incore";
    let msha = compute_math_sha256(&[], &Default::default(), &[], "");
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &json!({
        "revision": 1, "statement": "Compute sum", "task_kind": "calculate",
        "target": { "description": "2", "form": "closed_form" },
        "done": [{ "id": "d1", "kind": "closure_tier_at_least", "params": { "tier": "model_agreed" } }],
        "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
        "roles": { "solver": { "provider": "anthropic", "model": "claude-sonnet-4-5" }, "verifier": { "provider": "openai", "model": "gpt-4.1" } },
        "budgets": { "max_model_calls": 60, "max_wall_minutes": 30, "max_model_calls_per_leg": 48, "max_review_loops": 6, "max_gate_bounces": 3 },
        "review": "prose_only", "tool_profile": "solve/1", "math_sha256": msha
    })).unwrap();
    let e1_sha = compute_entry_sha256(None, "Given summands", "Summands are 1 and 1.");
    ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-1", "entry_type": "assumption", "summary": "Given summands",
        "details": "Summands are 1 and 1.", "depends_on": [], "entry_sha256": e1_sha, "origin": "given"
    })).unwrap();
    std::fs::write(data.join("providers.json"), serde_json::to_vec(&json!({ "providers": {
        "anthropic": { "api_key": "sk-test-counts" }, "openai": { "api_key": "sk-test-counts-vrf" }
    } })).unwrap()).unwrap();

    let step = json!({ "entry_type": "result", "depends_on": ["e-1"], "summary": "Sum equals two", "details": "1 + 1 = 2." });
    let finish = json!({ "final_entry_id": "e-2", "summary_markdown": "Step e-2 concludes the sum is 2." });
    let mock = MockHttp::start(vec![
        anthropic("msg_1", "tool_use", json!([{ "type": "tool_use", "id": "tu_step", "name": "step_record", "input": step }])),
        anthropic("msg_2", "tool_use", json!([{ "type": "tool_use", "id": "tu_fin", "name": "solve_finish", "input": finish }])),
        openai_verdict(),
        anthropic("msg_3", "end_turn", json!([{ "type": "text", "text": "Finished." }])),
    ]);
    let srv = start_desktop_server(test_cfg(&data, None, Some(mock.base_url.clone()), None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let auth = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];
    let body = serde_json::to_vec(&json!({ "prompt": "Compute sum", "provider": "anthropic", "model": "claude-sonnet-4-5" })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/messages"), &auth, &body);
    assert_eq!(st, 202, "{}", String::from_utf8_lossy(&raw));

    let (done_total, run_bar, top_bar) = counts_at_end(port, &tok, sid);
    let evs = ledger.read_session(sid).unwrap();
    let done_ev = evs.iter().find(|e| e.kind == event_kinds::SOLVE_DONE).expect("solve.done");
    assert_eq!(done_ev.payload["model_calls"], json!({ "solver": 2, "verifier": 1, "workers": 0 }), "snapshot at finish");
    assert!(evs.iter().any(|e| e.kind == event_kinds::SOLVE_DONE_CALLS), "final count recorded");
    assert_eq!((done_total, run_bar, top_bar), (4, 4, 4), "solve.done, run bar and top bar must agree");
    srv.shutdown();
    mock.finish();
}

/// Claude subscription route through the real `core.exe`: `solve_finish` runs inside the CLI turn,
/// before the closing generation and the `cli.result` that charges it.
#[cfg(windows)]
#[test]
fn cli_closing_generation_is_counted_in_solve_done_run_bar_and_top_bar() {
    use cli_support::clear_env_auth;
    use cli_support::mcp_driver::{resolve_real_core_exe, McpCliHandle};

    clear_env_auth();
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let cli = McpCliHandle::new(tmp.path(), "claude-mcp", false);
    cli.set_solver_plan(&[
        format!("CALL step_record {}", json!({ "entry_type": "assumption", "summary": "Given summands", "details": "1 and 1" })),
        format!("CALL step_record {}", json!({ "entry_type": "result", "summary": "Sum is 2", "details": "1 + 1 = 2", "depends_on": ["__STEP_0__"] })),
        format!("CALL solve_finish {}", json!({ "final_entry_id": "__STEP_1__", "summary_markdown": "The sum is 2." })),
        "FINAL_TEXT Finished on the CLI.".to_string(),
    ]);
    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(cli.exe.clone());
    cfg.core_exe = Some(resolve_real_core_exe());
    cfg.connection_env = Some(std::collections::BTreeMap::new());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let hdrs = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];
    let post = |path: &str, body: Value| {
        let (st, _, raw) = raw_http(port, "POST", path, &hdrs, &serde_json::to_vec(&body).unwrap());
        assert!(st == 200 || st == 202, "{path}: {st} {}", String::from_utf8_lossy(&raw));
        serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null)
    };
    let created = post("/api/sessions", json!({ "mode": "solve", "provider": "claude-cli", "model": "claude-sonnet-4-6" }));
    let sid = created["id"].as_str().unwrap().to_string();
    post(&format!("/api/sessions/{sid}/solve/setup"), json!({
        "statement": "Compute $1+1$", "task_kind": "calculate", "target": { "description": "2", "form": "closed_form" },
        "done": [], "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [],
        "roles": { "solver": { "provider": "claude-cli", "model": "claude-sonnet-4-6" }, "verifier": { "provider": "", "model": "" } },
        "budgets": { "max_model_calls": 24, "max_wall_minutes": 30, "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 3 },
        "review": "off", "tool_profile": "solve/1", "ask_before_running": false
    }));
    post(&format!("/api/sessions/{sid}/solve/continue"), json!({}));

    let (done_total, run_bar, top_bar) = counts_at_end(port, &tok, &sid);
    let evs = Ledger::open(&data).unwrap().read_session(&sid).unwrap();
    let done_ev = evs.iter().find(|e| e.kind == event_kinds::SOLVE_DONE).expect("solve.done");
    assert_eq!(done_ev.payload["status"], "finished", "{done_ev:?}");
    assert!(evs.iter().any(|e| e.kind == "cli.result"), "the turn ended normally");
    assert!(run_bar >= 1, "the closing generation is charged");
    let mc = &done_ev.payload["model_calls"];
    let at_finish: u64 = ["solver", "verifier", "workers"].iter().map(|k| mc[*k].as_u64().unwrap_or(0)).sum();
    assert!(at_finish < run_bar, "the snapshot at finish misses the closing generation: {mc}");
    assert!(evs.iter().any(|e| e.kind == event_kinds::SOLVE_DONE_CALLS), "final count recorded");
    assert_eq!((done_total, top_bar), (run_bar, run_bar), "solve.done, run bar and top bar must agree");
    srv.shutdown();
}
