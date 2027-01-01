//! Integration tests for H2: single provider-agnostic pre-step admission gate,
//! pre-admission cancellation (0 ledger events), durable `model.attempt` telemetry,
//! transport retry reporting, mid-flight cancel attempts, and resume exclusion.

#[allow(dead_code)]
mod support;

use agent::usage::RoleUsageRollup;
use agent::vision::build_image_block;
use agent::{
    admit_and_prepare, admit_model_request, resume_agent_loop, resume_autonomous_research_loop,
    resume_solve_loop, run_agent_loop, run_autonomous_research_loop, run_research_loop,
    run_solve_loop, AttemptOutcome, AutonomousConfig, AutonomousRoles, BearerSource, CancelToken,
    ChatGptConfig, ChatGptTransport, ContentBlock, GeminiConfig, GeminiTransport, GuardrailConfig,
    Message, ModelRequest, ModelResponse, NoopSink, OpenAiConfig, OpenAiTransport,
    PreparedRequest, ResumeConfig, Role, SecretKey, SessionOutcome, SolveLoopConfig,
    SolveWorkerRuntime, StreamObserver, Transport, TransportAttempt, TransportError,
    TransportErrorKind, TransportInfo, DEFAULT_MAX_TOKENS, RESEARCH_SYSTEM_PROMPT,
};
use ledger::Ledger;
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{solve_check_host_v1, solve_gate_chain, SolveGate};
use research_tools::solve_model::{compute_math_sha256, event_kinds};
use research_tools::tool_profile::{
    register_profile, solve_v1, ProfileHostTools, PROFILE_SOLVE_V1,
};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use support::{
    default_cfg, make_router, make_transport, ok_msg, MockApprover, MockEpoch, MockServer, TempDir,
};
use tools::{CallCtx, Registry, Router, WorkerEpoch};

struct ZeroTrafficServer {
    base_url: String,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl ZeroTrafficServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let h_hits = Arc::clone(&hits);
        let h_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !h_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        h_hits.fetch_add(1, Ordering::SeqCst);
                        let _ = s.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n");
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self { base_url: format!("http://{addr}"), hits, stop, handle: Some(handle) }
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for ZeroTrafficServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct StubBearer(Mutex<VecDeque<&'static str>>);
impl BearerSource for StubBearer {
    fn bearer(&self) -> Result<SecretKey, TransportError> {
        let tok = self.0.lock().unwrap().front().copied().unwrap_or("tok-default");
        SecretKey::new(tok.to_string())
    }
    fn force_refresh(&self, _failed: &str) -> Result<SecretKey, TransportError> {
        let mut q = self.0.lock().unwrap();
        if q.len() > 1 {
            q.pop_front();
        }
        SecretKey::new(q.front().copied().unwrap_or("tok-fresh").to_string())
    }
}

struct MockEpochOne;
impl WorkerEpoch for MockEpochOne {
    fn live_epoch(&self) -> Option<u64> { Some(1) }
    fn is_contained(&self) -> bool { false }
}

struct MockCanonicalizer;
impl CheckCanonicalizer for MockCanonicalizer {
    fn canonicalize(&self, raw: &str) -> Result<CanonicalizedExpr, String> {
        Ok(CanonicalizedExpr {
            portable: true, srepr: raw.into(), srepr_sha256: ledger::sha256_hex(raw.as_bytes()),
            latex: raw.into(), str_preview: raw.into(), free_symbols: vec![], error: None,
            rejected_constructor: None,
        })
    }
}

struct MockCheckRunner;
impl CheckProcessRunner for MockCheckRunner {
    fn run_check(&self, _n: &str, _h: &BTreeMap<String, String>, _p: &Value, _t: Duration, _e: Option<u64>)
        -> Result<CheckExecResult, CheckExecError>
    {
        Ok(CheckExecResult { raw: json!({ "outcome": "pass", "residual": "0" }), epoch: 1, request_id: 1, environment: None })
    }
}

fn seed_solve(ledger: &Ledger, session: &str) {
    ledger.append_with_hash(session, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    let msha = compute_math_sha256(&[], &Default::default(), &[], "");
    ledger.append_with_hash(session, event_kinds::SOLVE_SETUP, 1, &json!({
        "revision": 1, "statement": "Prove 1+1 = 2", "task_kind": "calculate",
        "target": { "description": "2", "form": "closed_form" },
        "done": [{ "id": "d1", "kind": "no_open_flags", "params": {} }],
        "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
        "roles": { "solver": { "provider": "anthropic", "model": "claude-haiku-4-5" }, "verifier": { "provider": "openai", "model": "gpt-4.1" } },
        "budgets": { "max_model_calls": 10, "max_wall_minutes": 10, "max_model_calls_per_leg": 4, "max_review_loops": 2, "max_gate_bounces": 2 },
        "review": "prose_only", "tool_profile": PROFILE_SOLVE_V1, "math_sha256": msha
    })).unwrap();
}

fn solve_router(dir: &std::path::Path, session: &str) -> (Arc<ResearchEnv>, Router, Arc<SolveGate>) {
    let env = Arc::new(ResearchEnv::new(dir));
    let runner: Arc<dyn CheckProcessRunner> = Arc::new(MockCheckRunner);
    let ledger = Ledger::open(dir).unwrap();
    let seq0 = ledger.read_session(session).unwrap().last().map_or(0, |e| e.seq);
    let ep: Arc<dyn WorkerEpoch> = Arc::new(MockEpochOne);
    let sympy = Arc::new(|_: &CallCtx<'_>, _: &Value| Ok(json!({ "value": "2" })));
    let host = ProfileHostTools::new(ep.clone(), sympy)
        .with_solve_check(solve_check_host_v1(ep, Arc::clone(&env), Arc::clone(&runner)));
    let mut reg = Registry::new();
    let policy = register_profile(&solve_v1(), &mut reg, Arc::clone(&env), host).unwrap();
    let (gate, chain) = solve_gate_chain(Arc::clone(&env), runner, seq0, seq0);
    let router = Router::new(reg, policy, ledger, session, Arc::new(MockApprover::new(true)))
        .with_tool_profile(PROFILE_SOLVE_V1)
        .with_gate(chain);
    (env, router, gate)
}

fn minimal_png() -> ContentBlock {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    build_image_block("image/png", &png).unwrap()
}

#[test]
fn empty_and_invalid_inputs_fail_closed_before_http_or_ledger_across_all_providers() {
    let srv = ZeroTrafficServer::start();
    let key = || SecretKey::new("sk-test-admission-key-123".into()).unwrap();
    let ant = make_transport(srv.base_url.clone(), "sk-test-admission-key-123");
    let oai = OpenAiTransport::new(OpenAiConfig { base_url: srv.base_url.clone(), ..Default::default() }, Some(key()), "TEST").unwrap();
    let chatgpt = ChatGptTransport::new(
        ChatGptConfig { base_url: srv.base_url.clone(), ..Default::default() },
        Arc::new(StubBearer(Mutex::new(VecDeque::from(["tok-1"])))),
    ).unwrap();
    let gem = GeminiTransport::new(GeminiConfig { base_url: srv.base_url.clone(), ..Default::default() }, key(), "TEST").unwrap();

    let transports: Vec<(&str, &dyn Transport, &str)> = vec![
        ("anthropic", &ant, "claude-haiku-4-5"),
        ("openai", &oai, "gpt-4.1"),
        ("chatgpt", &chatgpt, "gpt-6.2-sol"),
        ("gemini", &gem, "gemini-2.5-flash"),
    ];

    for (idx, (tag, tr, model)) in transports.iter().enumerate() {
        let tmp = TempDir::new(&format!("empty-loop-{tag}"));
        let sid = format!("s-empty-{idx}");
        let router = make_router(&tmp.path, &sid, Arc::new(MockApprover::new(true)), Arc::new(MockEpoch::new(1, false)), Arc::new(AtomicUsize::new(0)));
        let ledger = Ledger::open(&tmp.path).unwrap();
        let env = ResearchEnv::new(&tmp.path);

        for bad_prompt in ["", "   \n\t "] {
            let mut cfg = default_cfg(bad_prompt, false);
            cfg.model = (*model).to_string();
            assert!(run_agent_loop(*tr, &router, &ledger, &cfg, &mut NoopSink).is_err());
            assert!(run_research_loop(*tr, &router, &ledger, &cfg, &GuardrailConfig::default(), &mut NoopSink).is_err());
            assert!(run_autonomous_research_loop(*tr, &AutonomousRoles::default(), &router, &ledger, &env, &cfg, &AutonomousConfig::default(), None, &mut NoopSink).is_err());
        }
        for (bad_model, mt, tok) in [("   ", 4, 100), (*model, 0, 100), (*model, 4, 0)] {
            let mut cfg = default_cfg("valid prompt", false);
            cfg.model = bad_model.into();
            cfg.max_turns = mt;
            cfg.max_tokens = tok;
            assert!(run_agent_loop(*tr, &router, &ledger, &cfg, &mut NoopSink).is_err());
        }
        assert!(ledger.read_session(&sid).unwrap().is_empty(), "{tag}: 0 ledger events on rejected admission");
    }

    // Direct request admission rejects empty message lists, blank messages, and malformed tool pairing,
    // while accepting image-only (F14c) user turns across every API transport!
    let bad_requests = [
        ModelRequest { model: "gpt-4.1".into(), system: None, messages: vec![], tools: vec![], max_tokens: 128, reasoning_effort: None },
        ModelRequest { model: "gpt-4.1".into(), system: None, messages: vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: " \t\n".into() }] }], tools: vec![], max_tokens: 128, reasoning_effort: None },
        ModelRequest { model: "gpt-4.1".into(), system: None, messages: vec![Message { role: Role::Assistant, content: vec![ContentBlock::Text { text: "no user turn".into() }] }], tools: vec![], max_tokens: 128, reasoning_effort: None },
        ModelRequest { model: "gpt-4.1".into(), system: None, messages: vec![Message { role: Role::User, content: vec![ContentBlock::ToolResult { tool_use_id: "ghost".into(), is_error: false, content: "x".into() }] }], tools: vec![], max_tokens: 128, reasoning_effort: None },
        ModelRequest {
            model: "gpt-4.1".into(), system: None,
            messages: vec![
                Message { role: Role::User, content: vec![ContentBlock::Text { text: "go".into() }] },
                Message { role: Role::Assistant, content: vec![ContentBlock::ToolUse { id: "tu_1".into(), name: "ledger_note".into(), input: json!({}) }] },
                Message { role: Role::User, content: vec![ContentBlock::ToolResult { tool_use_id: "tu_wrong".into(), is_error: false, content: "x".into() }] },
            ],
            tools: vec![], max_tokens: 128, reasoning_effort: None,
        },
        ModelRequest {
            model: "gpt-4.1".into(), system: None,
            messages: vec![
                Message { role: Role::User, content: vec![ContentBlock::Text { text: "go".into() }] },
                Message { role: Role::Assistant, content: vec![ContentBlock::ToolUse { id: "tu_1".into(), name: "ledger_note".into(), input: json!({}) }] },
            ],
            tools: vec![], max_tokens: 128, reasoning_effort: None,
        },
    ];
    for req in &bad_requests {
        let err = admit_model_request(req).expect_err("invalid request must fail closed locally");
        assert_eq!(err.kind, TransportErrorKind::Config);
    }

    // Image-only user turn (+ trimmed model normalization) remains valid on all API transports incl. F14c Responses!
    let img = minimal_png();
    for (tr, model_raw) in [(&ant as &dyn Transport, " claude-sonnet-4-5 "), (&oai, " gpt-4.1 "), (&chatgpt, " gpt-6.2-sol "), (&gem, " gemini-2.5-flash ")] {
        let img_req = ModelRequest {
            model: model_raw.into(), system: None,
            messages: vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: "  \n ".into() }, img.clone()] }],
            tools: vec![], max_tokens: 256, reasoning_effort: None,
        };
        let norm = admit_model_request(&img_req).expect("image-only turn with blank text must pass admission");
        assert_eq!(norm.model, model_raw.trim());
        assert_eq!(norm.messages[0].content.len(), 1);
        let prepared = admit_and_prepare(tr, &img_req).expect("vision prepare must succeed");
        if tr.info().provider == "chatgpt-responses" {
            let wire: Value = serde_json::from_slice(&prepared.body).unwrap();
            assert_eq!(wire["input"][0]["content"][0]["type"], "input_image");
        }
    }
    assert_eq!(srv.hits(), 0, "zero HTTP requests may ever touch the network during admission rejections");
}

#[test]
fn cancellation_before_admission_writes_zero_ledger_events_across_loops() {
    let srv = ZeroTrafficServer::start();
    let tr = make_transport(srv.base_url.clone(), "sk-cancel-pre");
    let cancel = CancelToken::new();
    cancel.cancel();

    // 1. Autonomous run + autonomous resume
    let tmp = TempDir::new("cancel-preadmit-auto");
    let env = Arc::new(ResearchEnv::new(&tmp.path));
    let sid = "s-cancel-auto";
    let router = make_router(&tmp.path, sid, Arc::new(MockApprover::new(true)), Arc::new(MockEpoch::new(1, false)), Arc::new(AtomicUsize::new(0)));
    let ledger = Ledger::open(&tmp.path).unwrap();
    let cfg = default_cfg("Check pre-admission cancel", false);
    let out = run_autonomous_research_loop(
        &tr, &AutonomousRoles::default(), &router, &ledger, &env, &cfg, &AutonomousConfig::default(), Some(&cancel), &mut NoopSink,
    ).unwrap();
    assert!(matches!(out, SessionOutcome::Aborted { turns: 0, .. }), "{out:?}");
    assert!(ledger.read_session(sid).unwrap().is_empty(), "pre-admission cancel must write 0 events");

    // Seed leg 1 normally, then pre-cancelled resume_autonomous_research_loop must add 0 new events.
    let s1 = MockServer::start(vec![ok_msg("m1", "end_turn", json!([{ "type": "text", "text": "leg1" }]))]);
    let tr_ok = make_transport(s1.base_url.clone(), "sk-leg1");
    run_autonomous_research_loop(&tr_ok, &AutonomousRoles::default(), &router, &ledger, &env, &cfg, &AutonomousConfig::default(), None, &mut NoopSink).unwrap();
    s1.finish();
    let after_leg1 = ledger.read_session(sid).unwrap().len();

    let rcfg = ResumeConfig {
        prompt: "follow-up".into(), model_requested: cfg.model_requested.clone(), model: cfg.model.clone(),
        system_prompt: None, max_turns: 4, max_tokens: DEFAULT_MAX_TOKENS, containment: "none".into(),
        contained: false, reasoning_effort: None,
    };
    let out_res = resume_autonomous_research_loop(
        &tr, &AutonomousRoles::default(), &router, &ledger, &env, &rcfg, &AutonomousConfig::default(), Some(&cancel), &mut NoopSink,
    ).unwrap();
    assert!(matches!(out_res, SessionOutcome::Aborted { turns: 0, .. }), "{out_res:?}");
    assert_eq!(ledger.read_session(sid).unwrap().len(), after_leg1, "cancelled resume before admission must write 0 new events");

    // 2. Solve fresh run + solve resume
    let tmp_solve = TempDir::new("cancel-preadmit-solve");
    let ledger_s = Ledger::open(&tmp_solve.path).unwrap();
    let sid_s = "s-cancel-solve";
    seed_solve(&ledger_s, sid_s);
    let (senv, srouter, gate) = solve_router(&tmp_solve.path, sid_s);
    let setup_count = ledger_s.read_session(sid_s).unwrap().len();
    let scfg = SolveLoopConfig {
        model_requested: "haiku".into(), model: "claude-haiku-4-5".into(), max_tokens: 1024,
        reasoning_effort: None, containment: "test".into(), contained: false, prompt: "Solve".into(),
        run_id: Some("r-cancel".into()), context_window_chars: 400_000, brief_budget_chars: 16_000,
        extra_prompt_sections: vec![], env: senv.clone(), solve_gate: Some(gate.clone()),
        canonicalizer: Some(&MockCanonicalizer), worker_runtime: None::<&dyn SolveWorkerRuntime>,
        hooks: None, human: None, cancel: Some(&cancel),
    };
    let s_out = run_solve_loop(&tr, &srouter, &ledger_s, &scfg, &mut NoopSink).unwrap();
    assert_eq!(s_out, SessionOutcome::Paused { turns: 0, reason: "user".into() });
    assert_eq!(ledger_s.read_session(sid_s).unwrap().len(), setup_count, "solve pre-cancel must write 0 new events");

    // Start solve normally (0 turns? Run 1 turn to open session.start), then resume_solve_loop with cancel.
    let s2 = MockServer::start(vec![ok_msg("s1", "end_turn", json!([{ "type": "text", "text": "partial" }]))]);
    let tr_s_ok = make_transport(s2.base_url.clone(), "sk-s1");
    let mut scfg_ok = SolveLoopConfig { cancel: None, ..scfg };
    let _ = run_solve_loop(&tr_s_ok, &srouter, &ledger_s, &scfg_ok, &mut NoopSink).unwrap();
    s2.finish();
    let before_res = ledger_s.read_session(sid_s).unwrap().len();
    scfg_ok.cancel = Some(&cancel);
    let sr_out = resume_solve_loop(&tr, &srouter, &ledger_s, &scfg_ok, &mut NoopSink).unwrap();
    assert_eq!(sr_out, SessionOutcome::Paused { turns: 0, reason: "user".into() });
    assert_eq!(ledger_s.read_session(sid_s).unwrap().len(), before_res, "solve resume pre-cancel must write 0 new events");
    assert_eq!(srv.hits(), 0);
}

#[test]
fn retry_failure_and_midflight_cancel_emit_model_attempts_excluded_from_resume() {
    // Part A: Transport retry (simulated 503 retry -> 200 success) + loop failure (500) + resume excludes model.attempt
    struct Retrying503Transport {
        base_url: String,
        inner: agent::AnthropicTransport,
        calls: AtomicUsize,
    }
    impl Transport for Retrying503Transport {
        fn info(&self) -> TransportInfo { self.inner.info() }
        fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
            self.inner.prepare_request(req)
        }
        fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
            self.inner.send_prepared(prepared)
        }
        fn send_prepared_streaming(&self, prepared: &PreparedRequest, observer: &mut dyn StreamObserver) -> Result<ModelResponse, TransportError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                // Attempt 1 hits 503 then transport retries once -> 200 succeeds!
                observer.on_attempt(&TransportAttempt {
                    attempt: 1,
                    outcome: AttemptOutcome::Retried,
                    error_kind: Some(TransportErrorKind::HttpStatus),
                    status: Some(503),
                    duration_ms: 14,
                    usage: None,
                });
            }
            self.inner.send_prepared(prepared)
        }
    }

    let tmp = TempDir::new("attempts-retry-fail-resume");
    let sid = "s-att-1";
    let router = make_router(&tmp.path, sid, Arc::new(MockApprover::new(true)), Arc::new(MockEpoch::new(1, false)), Arc::new(AtomicUsize::new(0)));
    let ledger = Ledger::open(&tmp.path).unwrap();
    let server = MockServer::start(vec![
        ok_msg("m1", "tool_use", json!([{ "type": "tool_use", "id": "tu_1", "name": "ledger_note", "input": { "text": "saved note" } }])),
        ("500 Internal Server Error", br#"{"type":"error","error":{"message":"boom"}}"#.to_vec()),
        ok_msg("m3", "end_turn", json!([{ "type": "text", "text": "Resumed cleanly." }])),
    ]);
    let retrying = Retrying503Transport {
        base_url: server.base_url.clone(),
        inner: make_transport(server.base_url.clone(), "sk-retry-503"),
        calls: AtomicUsize::new(0),
    };

    let out = run_agent_loop(&retrying, &router, &ledger, &default_cfg("Take note then hit 500", false), &mut NoopSink).unwrap();
    assert!(matches!(out, SessionOutcome::Aborted { turns: 2, .. }), "{out:?}");

    let evs = ledger.read_session(sid).unwrap();
    let attempts: Vec<_> = evs.iter().filter(|e| e.kind == "model.attempt").collect();
    assert_eq!(attempts.len(), 2, "expected 1 retried + 1 failed attempt: {evs:?}");
    assert_eq!(attempts[0].payload["turn"], 1);
    assert_eq!(attempts[0].payload["attempt"], 1);
    assert_eq!(attempts[0].payload["outcome"], "retried");
    assert_eq!(attempts[0].payload["error_kind"], "http_status");
    assert_eq!(attempts[0].payload["status"], 503);
    assert_eq!(attempts[0].payload["duration_ms"], 14);
    assert_eq!(attempts[1].payload["turn"], 2);
    assert_eq!(attempts[1].payload["attempt"], 1);
    assert_eq!(attempts[1].payload["outcome"], "failed");
    assert_eq!(attempts[1].payload["error_kind"], "http_status");
    assert_eq!(attempts[1].payload["status"], 500);

    let rollup = RoleUsageRollup::from_events(&evs).to_json();
    assert_eq!(rollup["totals"]["calls"], 3, "1 retried + 1 ok + 1 failed = 3 calls");

    // Resume on same session -> history sent to model must exclude model.attempt events cleanly!
    let rcfg = ResumeConfig {
        prompt: "Continue after failure".into(), model_requested: "haiku".into(), model: "claude-haiku-4-5".into(),
        system_prompt: None, max_turns: 4, max_tokens: DEFAULT_MAX_TOKENS, containment: "none".into(),
        contained: false, reasoning_effort: None,
    };
    let plain_tr = make_transport(retrying.base_url.clone(), "sk-retry-503");
    let out2 = resume_agent_loop(&plain_tr, &router, &ledger, &rcfg, &mut NoopSink).unwrap();
    assert_eq!(out2, SessionOutcome::Completed { turns: 1, stop_reason: "end_turn".into() });
    let wire_reqs = server.requests_received();
    server.finish();
    let resumed_wire = String::from_utf8_lossy(&wire_reqs[2]);
    assert!(!resumed_wire.contains("model.attempt") && !resumed_wire.contains("503"), "unsettled attempts must never leak into resumed history: {resumed_wire}");
    ledger.verify_session(sid).unwrap();

    // Part B: Real HTTP ChatGptTransport 401 refresh -> 200 SSE emits retried model.attempt, and mid-flight cancel emits cancelled model.attempt
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_handle = thread::spawn(move || {
        for i in 0..2 {
            let (mut s, _) = listener.accept().unwrap();
            let _ = read_simple_http(&mut s);
            if i == 0 {
                let b = br#"{"error":{"code":"subscription_sharing_invalid_user"}}"#;
                let head = format!("HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(b);
            } else {
                let sse = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"r1\",\"status\":\"completed\",\"model\":\"gpt-6.2-sol\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"refreshed ok\"}]}],\"usage\":{\"input_tokens\":50,\"output_tokens\":10}}}\n\n";
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", sse.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(sse.as_bytes());
            }
        }
    });
    let bearer = Arc::new(StubBearer(Mutex::new(VecDeque::from(["tok-old", "tok-fresh"]))));
    let chatgpt = ChatGptTransport::new(ChatGptConfig { base_url: format!("http://{addr}"), ..Default::default() }, bearer).unwrap();
    let tmp2 = TempDir::new("attempts-401-refresh");
    let sid2 = "s-401-refresh";
    let router2 = make_router(&tmp2.path, sid2, Arc::new(MockApprover::new(true)), Arc::new(MockEpoch::new(1, false)), Arc::new(AtomicUsize::new(0)));
    let ledger2 = Ledger::open(&tmp2.path).unwrap();
    let mut cfg2 = default_cfg("Refresh check", false);
    cfg2.model = "gpt-6.2-sol".into();
    let out_ref = run_agent_loop(&chatgpt, &router2, &ledger2, &cfg2, &mut NoopSink).unwrap();
    srv_handle.join().unwrap();
    assert_eq!(out_ref, SessionOutcome::Completed { turns: 1, stop_reason: "end_turn".into() });
    let evs2 = ledger2.read_session(sid2).unwrap();
    let att2: Vec<_> = evs2.iter().filter(|e| e.kind == "model.attempt").collect();
    assert_eq!(att2.len(), 1);
    assert_eq!(att2[0].payload["outcome"], "retried");
    assert_eq!(att2[0].payload["error_kind"], "auth");
    assert_eq!(att2[0].payload["status"], 401);

    // Mid-flight cancel after model.request emits cancelled model.attempt (and no error_kind)
    let cancel_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let caddr = cancel_listener.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut s, _)) = cancel_listener.accept() {
            let _ = read_simple_http(&mut s);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n");
            thread::sleep(Duration::from_secs(5));
        }
    });
    let slow = ChatGptTransport::new(
        ChatGptConfig { base_url: format!("http://{caddr}"), ..Default::default() },
        Arc::new(StubBearer(Mutex::new(VecDeque::from(["tok-slow"])))),
    ).unwrap();
    let tmp3 = TempDir::new("attempts-midflight-cancel");
    let sid3 = "s-mid-cancel";
    let router3 = make_router(&tmp3.path, sid3, Arc::new(MockApprover::new(true)), Arc::new(MockEpoch::new(1, false)), Arc::new(AtomicUsize::new(0)));
    let ledger3 = Ledger::open(&tmp3.path).unwrap();
    let env3 = ResearchEnv::new(&tmp3.path);
    let cancel3 = CancelToken::new();
    let cancel3_bg = cancel3.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        cancel3_bg.cancel();
    });
    let mut cfg3 = default_cfg("Slow stream", false);
    cfg3.model = "gpt-6.2-sol".into();
    cfg3.system_prompt = RESEARCH_SYSTEM_PROMPT.into();
    let out3 = run_autonomous_research_loop(
        &slow, &AutonomousRoles::default(), &router3, &ledger3, &env3, &cfg3, &AutonomousConfig::default(), Some(&cancel3), &mut NoopSink,
    ).unwrap();
    assert_eq!(out3, SessionOutcome::Aborted { turns: 1, reason: "stopped by user".into() });
    let evs3 = ledger3.read_session(sid3).unwrap();
    let att3: Vec<_> = evs3.iter().filter(|e| e.kind == "model.attempt").collect();
    assert_eq!(att3.len(), 1);
    assert_eq!(att3[0].payload["outcome"], "cancelled");
    assert!(att3[0].payload.get("error_kind").is_none());
    assert!(att3[0].payload["duration_ms"].as_u64().is_some());
    assert_eq!(evs3.last().unwrap().kind, "session.abort");

    // Part C: Solve loop mid-flight cancel & prepare_request failure emit model.attempt before solve.paused
    struct FailingPrepareSolveTransport;
    impl Transport for FailingPrepareSolveTransport {
        fn info(&self) -> TransportInfo {
            TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1:0".into(), api_key_env: "M".into() }
        }
        fn prepare_request(&self, _req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
            Err(TransportError { kind: TransportErrorKind::Config, status: None, message: "prepare failed".into(), raw_body: None })
        }
        fn send_prepared(&self, _p: &PreparedRequest) -> Result<ModelResponse, TransportError> {
            unreachable!()
        }
    }
    let tmp4 = TempDir::new("solve-attempt-prep-fail");
    let sid4 = "s-solve-prep-err";
    let ledger4 = Ledger::open(&tmp4.path).unwrap();
    seed_solve(&ledger4, sid4);
    let (env4, router4, gate4) = solve_router(&tmp4.path, sid4);
    let scfg4 = SolveLoopConfig {
        model_requested: "haiku".into(), model: "claude-haiku-4-5".into(), max_tokens: 1024,
        reasoning_effort: None, containment: "test".into(), contained: false, prompt: "Solve".into(),
        run_id: Some("r-prep-err".into()), context_window_chars: 400_000, brief_budget_chars: 16_000,
        extra_prompt_sections: vec![], env: env4, solve_gate: Some(gate4),
        canonicalizer: Some(&MockCanonicalizer), worker_runtime: None::<&dyn SolveWorkerRuntime>,
        hooks: None, human: None, cancel: None,
    };
    let out4 = run_solve_loop(&FailingPrepareSolveTransport, &router4, &ledger4, &scfg4, &mut NoopSink).unwrap();
    assert_eq!(out4, SessionOutcome::Paused { turns: 0, reason: "transport_error".into() });
    let evs4 = ledger4.read_session(sid4).unwrap();
    let att4: Vec<_> = evs4.iter().filter(|e| e.kind == "model.attempt").collect();
    assert_eq!(att4.len(), 1);
    assert_eq!(att4[0].payload["outcome"], "failed");
    assert_eq!(att4[0].payload["error_kind"], "config");
    assert_eq!(evs4.last().unwrap().kind, "solve.paused");
}

fn read_simple_http(stream: &mut TcpStream) -> Vec<u8> {
    use std::io::{BufRead, BufReader, Read};
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut r = BufReader::new(stream);
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        if line == "\r\n" || line == "\n" || line.is_empty() { break; }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut buf = vec![0u8; len];
    let _ = r.read_exact(&mut buf);
    buf
}
