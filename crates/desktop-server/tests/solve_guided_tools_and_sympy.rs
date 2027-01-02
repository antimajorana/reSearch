//! Integration tests for guided `Work together` Solve tool policies, real Linux
//! `bubblewrap` SymPy execution, CLI parity on `POST /solve/continue`, and SymPy-backed
//! `POST /solve/notebook` (`op: "algebra"`).

mod common;

use cli_route::core_tools::core_tool_set_for_profile;
use cli_route::testkit::FakeCli;
use common::{
    disable_auto_approve, raw_http, read_http_request, test_cfg, validate_provider_http_request,
    write_bad_request, write_http_response, MockReply,
};
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::solve_model::{compute_entry_sha256, compute_math_sha256, event_kinds};
use research_tools::tool_profile::PROFILE_SOLVE_V1;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct RecordingMockHttp {
    base_url: String,
    recorded: Arc<Mutex<Vec<(String, Value)>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RecordingMockHttp {
    fn start(count: usize, mut responder: impl FnMut(usize, &Value) -> MockReply + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let rec_bg = Arc::clone(&recorded);
        let handle = thread::spawn(move || {
            for idx in 0..count {
                let Ok((mut stream, _)) = listener.accept() else { break };
                let Ok(req) = read_http_request(&mut stream) else { continue };
                if let Err(err_body) =
                    validate_provider_http_request(&req.method, &req.target, &req.body)
                {
                    write_bad_request(&mut stream, &err_body);
                    continue;
                }
                let parsed: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                let r = responder(idx, &parsed);
                rec_bg.lock().unwrap().push((req.path, parsed));
                let status_line = format!("{} OK", r.status);
                write_http_response(&mut stream, &status_line, r.content_type, &r.body);
            }
        });
        Self { base_url: format!("http://{addr}"), recorded, handle: Some(handle) }
    }

    fn requests(&self) -> Vec<(String, Value)> {
        self.recorded.lock().unwrap().clone()
    }

    fn finish(mut self) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn find_python_with_sympy() -> Option<PathBuf> {
    let mut cands = Vec::new();
    for var in ["RE_SEARCH_PYTHON", "RESEARCH_CORE_PYTHON"] {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() {
                cands.push(PathBuf::from(val));
            }
        }
    }
    if cands.is_empty() {
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in ["python3", "python"] {
                    let cand = dir.join(name);
                    if cand.is_file() {
                        cands.push(cand);
                    }
                }
            }
        }
    }
    for cand in cands {
        let Ok(out) = Command::new(&cand)
            .args(["-c", "import sympy, sys; print(sys.executable)"])
            .output()
        else {
            continue;
        };
        if out.status.success() {
            let real = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let path = if real.is_empty() { cand } else { PathBuf::from(real) };
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn require_sympy_and_sandbox() -> Option<(PathBuf, PathBuf)> {
    let Some(python) = find_python_with_sympy() else {
        eprintln!("SKIPPED: no Python with sympy found (set RE_SEARCH_PYTHON)");
        return None;
    };
    #[cfg(target_os = "linux")]
    if !worker::unix_sandbox::ContainedUnixSandbox::is_available() {
        eprintln!("SKIPPED: Linux bubblewrap sandbox unavailable");
        return None;
    }
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../python/worker.py");
    assert!(script.is_file(), "missing worker script: {}", script.display());
    Some((python, script))
}

fn guided_setup(sp: &str, sm: &str, vp: &str, vm: &str) -> Value {
    let msha = compute_math_sha256(&[], &Default::default(), &[], "");
    json!({
        "revision": 1, "work_together": true,
        "statement": "Verify sin(x)^2 + cos(x)^2 = 1.", "task_kind": "prove",
        "target": { "description": "Trig identity", "form": "closed_form" },
        "done": [{ "id": "d1", "kind": "no_open_flags", "params": {} }],
        "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
        "roles": {
            "solver": { "provider": sp, "model": sm },
            "verifier": { "provider": vp, "model": vm }
        },
        "budgets": {
            "max_model_calls": 60, "max_wall_minutes": 30,
            "max_model_calls_per_leg": 48, "max_review_loops": 6, "max_gate_bounces": 3
        },
        "review": "prose_only", "tool_profile": "solve/1", "math_sha256": msha
    })
}

fn seed_approaches(ledger: &Ledger, sid: &str, route: &str, provider: &str, model: &str) {
    ledger.append_with_hash(sid, "session.start", 1, &json!({
        "route": route, "provider": provider, "model": model,
        "guided_action": "approaches", "tool_profile": "solve/1", "leg": 1
    })).unwrap();
    ledger.append_with_hash(sid, "model.text", 1, &json!({
        "text": "### 1. Simplify directly with SymPy\n### 2. Differentiate both sides"
    })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();
}

fn guidance_tokens(port: u16, tok: &str, sid: &str) -> Value {
    let (st, _, raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/solve/view"), &[("X-ReSearch-Token", tok)], b"");
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));
    serde_json::from_slice::<Value>(&raw).unwrap()["guidance"].clone()
}

fn guided_payload(g: &Value, extra: Value) -> Vec<u8> {
    let mut obj = extra;
    obj["setup_seq"] = g["setup_seq"].clone();
    obj["reply_to"] = if g["last_seq"].is_null() { json!(0) } else { g["last_seq"].clone() };
    obj["branch_id"] = g["notebook"]["active"].clone();
    obj["book_version"] = g["notebook"]["version"].clone();
    serde_json::to_vec(&obj).unwrap()
}

fn extract_tool_names(body: &Value) -> BTreeSet<String> {
    body["tools"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|t| {
                    t.get("name")
                        .and_then(Value::as_str)
                        .or_else(|| t.pointer("/function/name").and_then(Value::as_str))
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn json_reply(status: u16, body: Value) -> MockReply {
    MockReply { status, content_type: "application/json", body: serde_json::to_vec(&body).unwrap() }
}

fn anthropic_tool(id: &str, tool_id: &str, name: &str, input: Value) -> MockReply {
    json_reply(200, json!({
        "id": id, "type": "message", "role": "assistant", "model": "claude-sonnet-4-5",
        "stop_reason": "tool_use",
        "content": [{ "type": "tool_use", "id": tool_id, "name": name, "input": input }],
        "usage": { "input_tokens": 30, "output_tokens": 20 }
    }))
}

fn anthropic_text(id: &str, text: &str) -> MockReply {
    json_reply(200, json!({
        "id": id, "type": "message", "role": "assistant", "model": "claude-sonnet-4-5",
        "stop_reason": "end_turn", "content": [{ "type": "text", "text": text }],
        "usage": { "input_tokens": 25, "output_tokens": 12 }
    }))
}

fn openai_text(id: &str, text: &str) -> MockReply {
    json_reply(200, json!({
        "id": id, "object": "chat.completion", "model": "gpt-4.1",
        "choices": [{
            "index": 0, "message": { "role": "assistant", "content": text }, "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 30, "completion_tokens": 12, "total_tokens": 42 }
    }))
}

fn wait_for_turn_end_approving(
    port: u16,
    tok: &str,
    ledger: &Ledger,
    sid: &str,
    after_seq: u64,
    timeout: Duration,
) -> Vec<Value> {
    let auth = [("X-ReSearch-Token", tok), ("Content-Type", "application/json")];
    let mut approved = Vec::new();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let (st, _, raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/approvals"), &auth, b"");
        if st == 200 {
            let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            for item in body["pending"].as_array().into_iter().flatten() {
                let (Some(call_id), Some(digest)) = (item["call_id"].as_str(), item["digest"].as_str()) else {
                    continue;
                };
                let body = serde_json::to_vec(&json!({
                    "digest": digest, "approved": true, "approve_for_session": false
                })).unwrap();
                let (pst, _, praw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/approvals/{call_id}"), &auth, &body);
                assert_eq!(pst, 200, "approval post failed: {}", String::from_utf8_lossy(&praw));
                approved.push(item.clone());
            }
        }
        if ledger.read_session(sid).unwrap().iter().any(|e| {
            e.seq > after_seq && matches!(e.kind.as_str(), "session.end" | "session.abort" | "solve.paused")
        }) {
            return approved;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for turn end after seq {after_seq}: {:#?}", ledger.read_session(sid).unwrap());
}

#[test]
fn guided_step_and_review_wire_tools_and_bwrap_sympy_eval() {
    let Some((python, script)) = require_sympy_and_sandbox() else { return };
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let ledger = Ledger::open(&data_dir).unwrap();
    let sid = "s-guided-sympy";
    let setup = guided_setup("anthropic", "claude-sonnet-4-5", "openai", "gpt-4.1");
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &setup).unwrap();
    let e1_sha = compute_entry_sha256(None, "Given identity", "Show sin(x)^2 + cos(x)^2 = 1.");
    ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-1", "entry_type": "assumption", "summary": "Given identity",
        "details": "Show sin(x)^2 + cos(x)^2 = 1.", "depends_on": [],
        "entry_sha256": e1_sha, "origin": "given"
    })).unwrap();
    seed_approaches(&ledger, sid, "api", "anthropic-messages", "claude-sonnet-4-5");
    std::fs::write(data_dir.join("providers.json"), serde_json::to_vec(&json!({
        "providers": {
            "anthropic": { "api_key": "sk-test-guided-ant" },
            "openai": { "api_key": "sk-test-guided-oai" }
        }
    })).unwrap()).unwrap();

    let mock = RecordingMockHttp::start(4, |idx, body| match idx {
        0 => anthropic_tool("msg_step_1", "tu_sympy", "sympy_eval", json!({
            "code": "import sympy as sp\nx = sp.Symbol('x')\nsp.simplify(sp.sin(x)**2 + sp.cos(x)**2 - 1)"
        })),
        1 => {
            let ref_id = body["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|m| m["content"].as_array().into_iter().flatten())
                .filter(|b| b["type"] == "tool_result" && b["tool_use_id"] == "tu_sympy")
                .find_map(|b| {
                    let s = b["content"].as_str()?;
                    serde_json::from_str::<Value>(s).ok()?["tool_call_ref"].as_str().map(str::to_string)
                })
                .expect("sympy_eval tool_call_ref in step turn 2 request");
            anthropic_tool("msg_step_2", "tu_step", "step_record", json!({
                "entry_type": "result", "depends_on": ["e-1"], "tool_call_refs": [ref_id],
                "summary": "Pythagorean identity holds",
                "details": "SymPy simplified sin(x)^2 + cos(x)^2 - 1 to 0."
            }))
        }
        2 => anthropic_text("msg_step_3", "Step 1 verified symbolically: residual is 0."),
        _ => openai_text("chatcmpl_rev_1", "Independent check: step e-2 holds."),
    });

    let mut cfg = test_cfg(&data_dir, None, Some(mock.base_url.clone()), None);
    cfg.python = Some(python);
    cfg.worker_script = Some(script);
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let auth = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];
    disable_auto_approve(port, &tok);

    // 1. Guided "step" turn: real bwrap sympy_eval + step_record.
    let g1 = guidance_tokens(port, &tok, sid);
    let before_step = ledger.read_session(sid).unwrap().last().unwrap().seq;
    let step_body = guided_payload(&g1, json!({ "guided_action": "step", "note": "Take approach 1." }));
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/continue"), &auth, &step_body);
    assert_eq!(st, 202, "{}", String::from_utf8_lossy(&raw));

    let approved = wait_for_turn_end_approving(port, &tok, &ledger, sid, before_step, Duration::from_secs(60));
    assert_eq!(approved.len(), 1, "expected worker-session approval: {approved:#?}");
    assert_eq!((&approved[0]["tool_id"], &approved[0]["scope"], &approved[0]["contained"]),
               (&json!("sympy_eval"), &json!("worker-session"), &json!(true)));

    let step_evs: Vec<_> = ledger.read_session(sid).unwrap().into_iter().filter(|e| e.seq > before_step).collect();
    assert!(!step_evs.iter().any(|e| matches!(e.kind.as_str(), "session.abort" | "solve.paused")), "{step_evs:#?}");
    let resume_step = step_evs.iter().find(|e| e.kind == "session.resume").expect("session.resume for step");
    assert_eq!(resume_step.payload["guided_action"], "step");
    #[cfg(target_os = "linux")]
    assert!(approved[0]["containment"].as_str().unwrap_or("").contains("bwrap"), "{:#?}", approved[0]);
    let sympy_call_id = step_evs.iter()
        .find(|e| e.kind == "tool.request" && e.payload["tool"] == "sympy_eval")
        .and_then(|e| e.payload["call_id"].as_str())
        .expect("sympy_eval tool.request")
        .to_string();
    let sympy_res = step_evs.iter().find(|e| e.kind == "tool.result" && e.payload["call_id"] == sympy_call_id)
        .unwrap_or_else(|| panic!("expected sympy_eval tool.result in {step_evs:#?}"));
    assert_eq!(sympy_res.payload["ok"], true, "{sympy_res:#?}");
    assert!(sympy_res.payload["result"].to_string().contains('0'), "{sympy_res:#?}");
    let step_call_id = step_evs.iter()
        .find(|e| e.kind == "tool.request" && e.payload["tool"] == "step_record")
        .and_then(|e| e.payload["call_id"].as_str())
        .expect("step_record tool.request");
    assert!(step_evs.iter().any(|e| e.kind == "tool.result" && e.payload["call_id"] == step_call_id && e.payload["ok"] == true), "{step_evs:#?}");
    assert!(step_evs.iter().any(|e| e.kind == "proof.entry" && e.payload["entry_id"] == "e-2"), "{step_evs:#?}");
    assert!(step_evs.iter().any(|e| e.kind == "approval.answered" && e.payload["approved"] == true && e.payload["scope"] == "worker-session"));

    let reqs_after_step = mock.requests();
    assert_eq!(reqs_after_step.len(), 3, "expected 3 Anthropic calls for step turn");
    let step_tools = extract_tool_names(&reqs_after_step[0].1);
    assert!(step_tools.contains("sympy_eval") && step_tools.contains("step_record"), "{step_tools:?}");
    assert!(!step_tools.contains("solve_finish"), "step tools must exclude solve_finish: {step_tools:?}");

    // 2. Guided "review" turn: read-only verification tools only.
    let g2 = guidance_tokens(port, &tok, sid);
    let before_rev = ledger.read_session(sid).unwrap().last().unwrap().seq;
    let rev_body = guided_payload(&g2, json!({ "guided_action": "review", "note": "Review step 1 independently." }));
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/continue"), &auth, &rev_body);
    assert_eq!(st, 202, "{}", String::from_utf8_lossy(&raw));

    assert!(wait_for_turn_end_approving(port, &tok, &ledger, sid, before_rev, Duration::from_secs(30)).is_empty());
    let rev_evs: Vec<_> = ledger.read_session(sid).unwrap().into_iter().filter(|e| e.seq > before_rev).collect();
    assert!(!rev_evs.iter().any(|e| matches!(e.kind.as_str(), "session.abort" | "solve.paused")), "{rev_evs:#?}");
    assert!(rev_evs.iter().any(|e| e.kind == "session.resume" && e.payload["guided_action"] == "review"));

    let all_reqs = mock.requests();
    assert_eq!(all_reqs.len(), 4, "expected 4th request for review turn");
    assert!(all_reqs[3].0.ends_with("/chat/completions"), "unexpected review path: {}", all_reqs[3].0);
    let rev_tools = extract_tool_names(&all_reqs[3].1);
    for allowed in ["sympy_eval", "check_run", "expr_show", "ledger_query"] {
        assert!(rev_tools.contains(allowed), "review tools missing {allowed}: {rev_tools:?}");
    }
    for forbidden in ["step_record", "solve_finish", "ledger_supersede", "fs_write"] {
        assert!(!rev_tools.contains(forbidden), "review tools must exclude {forbidden}: {rev_tools:?}");
    }

    srv.shutdown();
    mock.finish();
}

#[test]
fn guided_work_together_cli_route_accepts_continue_without_old_rejection() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let fake = FakeCli::new(tmp.path(), "claude-guided");
    let tools: Vec<String> = core_tool_set_for_profile(Arc::new(ResearchEnv::new(&data_dir)), PROFILE_SOLVE_V1)
        .unwrap().defs.iter().map(|d| format!("mcp__core__{}", d.id)).collect();
    fake.script(&[
        json!({
            "type": "system", "subtype": "init", "tools": tools,
            "mcp_servers": [{ "name": "core", "status": "connected" }],
            "model": "claude-sonnet", "claude_code_version": "2.1.318",
            "apiKeySource": "none", "session_id": "cli-guided-1"
        }).to_string(),
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Guided CLI step done." }] } }).to_string(),
        json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Guided CLI step done.", "num_turns": 1, "duration_ms": 5 }).to_string(),
    ]);

    let ledger = Ledger::open(&data_dir).unwrap();
    let sid = "s-guided-cli";
    let mut cfg = test_cfg(&data_dir, None, None, None);
    cfg.claude_exe = Some(fake.exe.clone());
    cfg.core_exe = Some(fake.exe.clone());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let auth = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let create_body = serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap();
    let (cst, _, craw) = raw_http(port, "POST", "/api/sessions", &auth, &create_body);
    assert_eq!(cst, 200, "{}", String::from_utf8_lossy(&craw));
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &guided_setup("claude-cli", "sonnet", "", "")).unwrap();
    seed_approaches(&ledger, sid, "claude-code-cli", "claude-cli", "sonnet");

    let g = guidance_tokens(port, &tok, sid);
    let before = ledger.read_session(sid).unwrap().last().unwrap().seq;
    let body = guided_payload(&g, json!({
        "guided_action": "step", "note": "Proceed with approach 1.",
        "provider": "claude-cli", "model": "sonnet"
    }));
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/continue"), &auth, &body);
    let raw_str = String::from_utf8_lossy(&raw);
    assert!(!raw_str.contains("Choose ChatGPT or an API solver to work together."), "old rejection returned: {raw_str}");
    assert_eq!(st, 202, "expected CLI guided continue to be accepted: {raw_str}");

    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if ledger.read_session(sid).unwrap().iter()
            .any(|e| e.seq > before && matches!(e.kind.as_str(), "session.end" | "session.abort"))
        {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let evs: Vec<_> = ledger.read_session(sid).unwrap().into_iter().filter(|e| e.seq > before).collect();
    assert!(evs.iter().any(|e| e.kind == "session.resume" && e.payload["guided_action"] == "step"), "{evs:#?}");
    assert!(evs.iter().any(|e| e.kind == "session.end"), "{evs:#?}");
    assert!(fake.stdin().expect("fake CLI stdin").contains("Guided turn rule: advance one logical step"));
    srv.shutdown();
}

#[test]
fn solve_notebook_algebra_uses_real_sympy_and_rejects_unsafe_input() {
    let Some((python, script)) = require_sympy_and_sandbox() else { return };
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let ledger = Ledger::open(&data_dir).unwrap();
    let sid = "s-nb-sympy";
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &guided_setup("anthropic", "claude-sonnet-4-5", "", "")).unwrap();

    let mut cfg = test_cfg(&data_dir, None, None, None);
    cfg.python = Some(python);
    cfg.worker_script = Some(script);
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let auth = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let post_algebra = |expr: &str| {
        let body = guided_payload(&guidance_tokens(port, &tok, sid), json!({ "op": "algebra", "text": expr }));
        common::raw_http_with_read_timeout(
            port,
            "POST",
            &format!("/api/sessions/{sid}/solve/notebook"),
            &auth,
            &body,
            Duration::from_secs(60),
        )
    };

    let (st_ok, _, raw_ok) = post_algebra("sin(x)^2 + cos(x)^2 = 1");
    assert_eq!(st_ok, 200, "{}", String::from_utf8_lossy(&raw_ok));
    let items_1 = guidance_tokens(port, &tok, sid)["notebook"]["items"].as_array().cloned().unwrap();
    assert_eq!(items_1.len(), 1);
    assert_eq!(items_1[0]["outcome"], "Identity holds (verified symbolically via SymPy).");

    let (st_no, _, raw_no) = post_algebra("sin(x) + cos(x) = 1");
    assert_eq!(st_no, 200, "{}", String::from_utf8_lossy(&raw_no));
    let items_2 = guidance_tokens(port, &tok, sid)["notebook"]["items"].as_array().cloned().unwrap();
    assert_eq!(items_2.len(), 2);
    let outcome_no = items_2[1]["outcome"].as_str().unwrap_or("");
    assert!(outcome_no.contains("Not an identity"), "{outcome_no}");
    assert!(outcome_no.contains("residual") || outcome_no.contains("disagree at"), "{outcome_no}");

    let (st_bad, _, raw_bad) = post_algebra("__import__('os').system('echo pwned') = 0");
    assert_eq!(st_bad, 400, "expected 400 for unsafe input: {}", String::from_utf8_lossy(&raw_bad));
    assert_eq!(guidance_tokens(port, &tok, sid)["notebook"]["items"].as_array().unwrap().len(), 2);

    srv.shutdown();
}
