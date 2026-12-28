//! Shared helpers for `#22` true E2E Solve CLI & in-core parity tests.
#![allow(dead_code)]

use crate::common::{
    raw_http, read_http_request, validate_provider_http_request, write_bad_request,
};
use ledger::{Event, Ledger};
use serde_json::{json, Value};
use std::io::Write;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const TOY_PROBLEM_STMT: &str =
    "Compute and prove the identity $(x + 1)^2 = x^2 + 2x + 1$ for real $x$.";

pub fn toy_setup_body(solver: (&str, &str), verifier: (&str, &str), same_model_tier: bool) -> Value {
    let tier = if same_model_tier {
        "model_agreed_same_model"
    } else {
        "model_agreed"
    };
    json!({
        "statement": TOY_PROBLEM_STMT,
        "task_kind": "prove",
        "target": { "description": "algebraic identity", "form": "proof" },
        "done": [
            { "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": tier } },
            { "id": "closure_model_agreed", "kind": "closure_tier_at_least", "params": { "tier": tier } },
            { "id": "no_open_flags", "kind": "no_open_flags", "params": {} }
        ],
        "conventions": "real x",
        "symbols": [{ "name": "x", "assumptions": ["real"] }],
        "dimensions": {},
        "assumptions": [],
        "roles": {
            "solver": { "provider": solver.0, "model": solver.1 },
            "verifier": { "provider": verifier.0, "model": verifier.1 }
        },
        "budgets": {
            "max_model_calls": 60,
            "max_wall_minutes": 30,
            "max_model_calls_per_leg": 48,
            "max_review_loops": 6,
            "max_gate_bounces": 3
        },
        "review": "all",
        "tool_profile": "solve/1",
        "ask_before_running": false
    })
}

pub fn solver_mcp_plan() -> Vec<String> {
    vec![
        format!(
            "CALL sympy_eval {}",
            json!({
                "code": "import sympy as sp\nx = sp.Symbol('x', real=True)\nsave_expr('lhs', (x + 1)**2)\nsave_expr('rhs', x**2 + 2*x + 1)\nresult = sp.expand((x + 1)**2 - (x**2 + 2*x + 1))"
            })
        ),
        format!(
            "CALL step_record {}",
            json!({
                "entry_type": "symbolic_computation",
                "summary": "Expand binomial via SymPy",
                "details": "Computed LHS (x+1)^2 and RHS x^2+2x+1 in Python/SymPy.",
                "depends_on": [],
                "tool_call_refs": ["__LAST_CALL_REF__"],
                "claims": [{ "form": "equation", "lhs": "lhs@1", "rhs": "rhs@1", "relation": "eq" }]
            })
        ),
        format!(
            "CALL step_record {}",
            json!({
                "entry_type": "final_answer",
                "summary": "Conclude (x+1)^2 = x^2 + 2x + 1",
                "details": "Follows directly from the checked algebraic expansion.",
                "depends_on": ["__STEP_0__"]
            })
        ),
        format!(
            "CALL solve_finish {}",
            json!({
                "final_entry_id": "__STEP_1__",
                "summary_markdown": "The identity holds for real $x$ based on checked closure step `__STEP_0__`."
            })
        ),
        "FINAL_TEXT Derived and recorded Solve steps through real core.exe MCP.".into(),
    ]
}

pub fn verifier_mcp_plan() -> Vec<String> {
    vec![
        "EXPECT_VERIFIER_TOOLS".into(),
        "CALL_EXPECT_ERR step_record {\"entry_type\":\"assumption\",\"summary\":\"illegal\",\"details\":\"x\",\"depends_on\":[]}".into(),
        "CALL_EXPECT_ERR solve_finish {\"final_entry_id\":\"__TARGET_0__\",\"summary_markdown\":\"x\"}".into(),
        "CALL_EXPECT_ERR set_session_title {\"title\":\"illegal\"}".into(),
        "CALL ledger_query {}".into(),
        format!(
            "CALL sympy_eval {}",
            json!({
                "code": "import sympy as sp\nresult = sp.simplify(expr('lhs') - expr('rhs'))"
            })
        ),
        format!(
            "CALL check_run {}",
            json!({ "entry_id": "__CLAIMED_STEP__", "check": "identity_symbolic", "claim_index": 0 })
        ),
        format!(
            "CALL report_verdict {}",
            json!({
                "verdicts": [{
                    "entry_id": "__TARGET_0__",
                    "verdict": "accepted",
                    "summary": "Verified target step against checked expansion in isolated sandbox.",
                    "checks_cited": []
                }]
            })
        ),
        "FINAL_TEXT Verifier checked target step via real 7-tool verifier MCP.".into(),
    ]
}

/// Dynamic OpenAI Chat Completions mock driving the exact same toy Solve + optional Verifier flow.
pub struct OpenAiToyServer {
    pub base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl OpenAiToyServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            let mut step1_id = String::from("e-1");
            let mut step2_id = String::from("e-2");
            let mut req_idx = 0usize;

            while !stop_bg.load(Ordering::Relaxed) {
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = stream.set_nonblocking(false);
                let Ok(req) = read_http_request(&mut stream) else {
                    continue;
                };
                if let Err(err_body) =
                    validate_provider_http_request(&req.method, &req.target, &req.body)
                {
                    write_bad_request(&mut stream, &err_body);
                    continue;
                }
                req_idx += 1;
                let parsed: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                let tool_names: Vec<&str> = parsed["tools"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| t["function"]["name"].as_str())
                            .collect()
                    })
                    .unwrap_or_default();
                let msgs = parsed["messages"].as_array().cloned().unwrap_or_default();

                let body = if tool_names.contains(&"report_verdict")
                    && !tool_names.contains(&"solve_finish")
                {
                    // Verifier loop turn: extract target_id from prompt or latest step2_id, accept cleanly.
                    let target = msgs
                        .iter()
                        .filter_map(|m| m["content"].as_str())
                        .find_map(|txt| {
                            let marker = "`e-";
                            txt.find(marker).and_then(|pos| {
                                let sub = &txt[pos + 1..];
                                sub.split('`').next().map(str::to_string)
                            })
                        })
                        .unwrap_or_else(|| step2_id.clone());
                    openai_tool_reply(
                        &format!("chatcmpl_vrf_{req_idx}"),
                        &format!("call_vrf_{req_idx}"),
                        "report_verdict",
                        &json!({
                            "verdicts": [{
                                "entry_id": target,
                                "verdict": "accepted",
                                "summary": "In-core OpenAI verifier accepted step.",
                                "checks_cited": []
                            }]
                        }),
                    )
                } else {
                    let tool_msgs: Vec<&Value> =
                        msgs.iter().filter(|m| m["role"] == "tool").collect();
                    match tool_msgs.len() {
                        0 => openai_tool_reply(
                            "chatcmpl_s1",
                            "call_sympy_1",
                            "sympy_eval",
                            &json!({
                                "code": "import sympy as sp\nx = sp.Symbol('x', real=True)\nsave_expr('lhs', (x + 1)**2)\nsave_expr('rhs', x**2 + 2*x + 1)\nresult = sp.expand((x + 1)**2 - (x**2 + 2*x + 1))"
                            }),
                        ),
                        1 => {
                            let sympy_ref = tool_msgs[0]["content"]
                                .as_str()
                                .and_then(|t| serde_json::from_str::<Value>(t).ok())
                                .and_then(|v| v["tool_call_ref"].as_str().map(str::to_string))
                                .unwrap_or_else(|| "call_sympy_1".into());
                            openai_tool_reply(
                                "chatcmpl_s2",
                                "call_step_1",
                                "step_record",
                                &json!({
                                    "entry_type": "symbolic_computation",
                                    "summary": "Expand binomial via SymPy",
                                    "details": "Computed LHS (x+1)^2 and RHS x^2+2x+1 in Python/SymPy.",
                                    "depends_on": [],
                                    "tool_call_refs": [sympy_ref],
                                    "claims": [{ "form": "equation", "lhs": "lhs@1", "rhs": "rhs@1", "relation": "eq" }]
                                }),
                            )
                        }
                        2 => {
                            if let Some(txt) = tool_msgs[1]["content"].as_str() {
                                if let Ok(v) = serde_json::from_str::<Value>(txt) {
                                    if let Some(eid) = v["entry_id"].as_str() {
                                        step1_id = eid.to_string();
                                    }
                                }
                            }
                            openai_tool_reply(
                                "chatcmpl_s3",
                                "call_step_2",
                                "step_record",
                                &json!({
                                    "entry_type": "final_answer",
                                    "summary": "Conclude (x+1)^2 = x^2 + 2x + 1",
                                    "details": "Follows directly from the checked algebraic expansion.",
                                    "depends_on": [step1_id]
                                }),
                            )
                        }
                        3 => {
                            if let Some(txt) = tool_msgs[2]["content"].as_str() {
                                if let Ok(v) = serde_json::from_str::<Value>(txt) {
                                    if let Some(eid) = v["entry_id"].as_str() {
                                        step2_id = eid.to_string();
                                    }
                                }
                            }
                            openai_tool_reply(
                                "chatcmpl_s4",
                                "call_finish",
                                "solve_finish",
                                &json!({
                                    "final_entry_id": step2_id,
                                    "summary_markdown": format!("The identity holds for real $x$ based on checked closure step `{step1_id}`.")
                                }),
                            )
                        }
                        _ => serde_json::to_vec(&json!({
                            "id": format!("chatcmpl_end_{req_idx}"),
                            "object": "chat.completion",
                            "model": "gpt-4.1",
                            "choices": [{
                                "index": 0,
                                "message": { "role": "assistant", "content": "Finished in-core Solve." },
                                "finish_reason": "stop"
                            }],
                            "usage": { "prompt_tokens": 20, "completion_tokens": 8, "total_tokens": 28 }
                        }))
                        .unwrap(),
                    }
                };

                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            stop,
            handle: Some(handle),
        }
    }

    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn openai_tool_reply(id: &str, call_id: &str, name: &str, args: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "id": id,
        "object": "chat.completion",
        "model": "gpt-4.1",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": call_id,
                    "type": "function",
                    "function": { "name": name, "arguments": args.to_string() }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": { "prompt_tokens": 25, "completion_tokens": 12, "total_tokens": 37 }
    }))
    .unwrap()
}

/// Wait for a newly started integration fixture to become idle after its leg.
/// The idle allowance accommodates Windows runtime staging and the 90-second
/// Python hello budget. Observed progress never extends the hard limit.
/// A completed leg with a missing result fails immediately at the caller.
pub fn wait_solve_leg(port: u16, tok: &str, sid: &str, ledger: &Ledger) -> (Value, Vec<Event>) {
    let auth = [("X-ReSearch-Token", tok)];
    let start = Instant::now();
    let mut last_progress = start;
    let mut last_seq = 0;
    let mut saw_running = false;
    loop {
        let (st, _, raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/solve/view"), &auth, b"");
        assert_eq!(st, 200, "Solve view for {sid}: {}", String::from_utf8_lossy(&raw));
        let view: Value = serde_json::from_slice(&raw).expect("parse Solve view");
        let events = ledger.read_session(sid).expect("read Solve test ledger");
        if let Some(event) = events.last().filter(|e| e.seq > last_seq) {
            last_seq = event.seq;
            last_progress = Instant::now();
        }
        let running = view["run_state"]["running"].as_bool().expect("Solve running status");
        let terminal = events.iter().rev().find(|event| matches!(
            event.kind.as_str(), "session.end" | "session.abort" | "solve.done" | "solve.paused"
        ));
        if !running && (saw_running || terminal.is_some()) {
            eprintln!("Solve fixture {sid} reached idle in {:?}", start.elapsed());
            return (view, events);
        }
        saw_running |= running;
        assert!(
            last_progress.elapsed() < Duration::from_secs(150)
                && start.elapsed() < Duration::from_secs(300),
            "Solve fixture {sid} stalled after {:?}; last event={:?}; run state={}",
            start.elapsed(),
            events.last().map(|event| (&event.kind, event.seq)),
            view["run_state"],
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn wait_solve_finished(port: u16, tok: &str, sid: &str, ledger: &Ledger) -> Value {
    let (view, events) = wait_solve_leg(port, tok, sid, ledger);
    let has_review = view["steps"].as_array().is_some_and(|steps| {
        steps.iter().any(|s| matches!(s["badge"]["own"].as_str(), Some("model_agreed" | "model_agreed_same_model")))
    });
    assert!(view["done"].is_object() && has_review, "Solve fixture {sid} ended without a reviewed result; events={events:?}; view={view}");
    view
}

pub fn assert_parity_with_baseline(label: &str, view: &Value, baseline: &Value, expected_tier: &str, expected_badge: &str) {
    assert_eq!(view["result_sheet"]["done"], true, "{label}: {view}");
    assert_eq!(view["result_sheet"]["status"], "finished", "{label}: {view}");
    assert_eq!(view["result_sheet"]["status_line"], baseline["result_sheet"]["status_line"], "{label}");
    assert_eq!(view["result_sheet"]["own_tier"], expected_tier, "{label}");
    assert_eq!(view["result_sheet"]["effective_tier"], expected_tier, "{label}");
    assert_eq!(view["result_sheet"]["badge_label"], expected_badge, "{label}");
    assert_eq!(view["done"]["status"], "finished", "{label}");
    assert_eq!(view["run_state"]["state"], "done", "{label}");
    assert_eq!(view["run_state"]["label"], baseline["run_state"]["label"], "{label}");

    let crits = view["done"]["criteria"].as_array().expect("done.criteria array");
    assert!(!crits.is_empty(), "{label}");
    assert!(crits.iter().all(|c| c["met"] == true), "{label} open criteria: {crits:?}");

    let steps = view["steps"].as_array().expect("steps");
    assert!(
        steps.iter().any(|s| s["entry_type"] == "symbolic_computation" && s["badge"]["own"] == "verified"),
        "{label}: expected verified symbolic step: {steps:?}"
    );
    assert!(
        steps.iter().any(|s| s["entry_type"] == "final_answer" && s["badge"]["own"] == expected_tier),
        "{label}: expected {expected_tier} final_answer step: {steps:?}"
    );
}
