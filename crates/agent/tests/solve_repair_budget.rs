//! F3 (v0.3.1 audit): the in-core automatic repair round (D6) starts only when the remaining
//! leg and run budget can finish it, a cap reached inside the round stops the run as
//! "Done with open items" instead of writing `solve.paused`, and Continue never starts a
//! second repair round.

use agent::{
    resume_solve_loop, run_solve_loop, ContentBlock, ModelRequest, ModelResponse, NoopSink,
    PreparedRequest, SessionOutcome, SolveLoopConfig, StopReason, StreamObserver, Transport,
    TransportError, TransportErrorKind, TransportInfo,
};
use ledger::{Event, Ledger};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{solve_check_host_v1, solve_gate_chain, SolveGate};
use research_tools::solve_model::{
    compute_math_sha256, event_kinds, SolveDoneStatus, SolveRunStatus,
};
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::{register_profile, solve_v1, ProfileHostTools, PROFILE_SOLVE_V1};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tools::{
    ApprovalReply, ApprovalRequest, Approver, CallCtx, Registry, Router, ToolHandler, WorkerEpoch,
};

struct ApproveAll;
impl Approver for ApproveAll {
    fn decide(&self, req: &ApprovalRequest) -> ApprovalReply {
        ApprovalReply { approved: true, digest: req.digest.clone(), by: "f3-test".into() }
    }
}

struct StubEpoch(AtomicU64);
impl WorkerEpoch for StubEpoch {
    fn live_epoch(&self) -> Option<u64> {
        Some(self.0.load(Ordering::Acquire))
    }
    fn is_contained(&self) -> bool {
        true
    }
}

struct StubCanonicalizer;
impl CheckCanonicalizer for StubCanonicalizer {
    fn canonicalize(&self, raw_srepr: &str) -> Result<CanonicalizedExpr, String> {
        Ok(CanonicalizedExpr {
            portable: true,
            srepr: raw_srepr.into(),
            srepr_sha256: ledger::sha256_hex(raw_srepr.as_bytes()),
            latex: raw_srepr.into(),
            str_preview: raw_srepr.into(),
            free_symbols: Vec::new(),
            error: None,
            rejected_constructor: None,
        })
    }
}

struct PassRunner;
impl CheckProcessRunner for PassRunner {
    fn run_check(
        &self,
        _name: &str,
        _handles: &BTreeMap<String, String>,
        _params: &Value,
        _timeout: Duration,
        _required_epoch: Option<u64>,
    ) -> Result<CheckExecResult, CheckExecError> {
        Ok(CheckExecResult {
            raw: json!({ "outcome": "pass", "residual": "0" }),
            epoch: 1,
            request_id: 1,
            environment: None,
        })
    }
}

struct QueueTransport {
    seen: Mutex<Vec<ModelRequest>>,
    replies: Mutex<VecDeque<ModelResponse>>,
}

impl QueueTransport {
    fn new(replies: Vec<ModelResponse>) -> Self {
        Self { seen: Mutex::new(Vec::new()), replies: Mutex::new(replies.into()) }
    }
}

impl Transport for QueueTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo {
            provider: "anthropic-messages",
            endpoint: "http://127.0.0.1:0/v1/messages".into(),
            api_key_env: "MOCK_KEY".into(),
        }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        self.seen.lock().unwrap().push(req.clone());
        Ok(PreparedRequest { body: serde_json::to_vec(&json!({ "messages": req.messages.len() })).unwrap() })
    }
    fn send_prepared(&self, _req: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        self.replies.lock().unwrap().pop_front().ok_or_else(|| TransportError {
            kind: TransportErrorKind::HttpStatus,
            status: None,
            message: "queue transport exhausted".into(),
            raw_body: None,
        })
    }
    fn send_prepared_streaming(
        &self,
        req: &PreparedRequest,
        _observer: &mut dyn StreamObserver,
    ) -> Result<ModelResponse, TransportError> {
        self.send_prepared(req)
    }
}

fn reply(id: &str, stop_reason: StopReason, content: Vec<ContentBlock>) -> ModelResponse {
    ModelResponse {
        id: Some(id.into()),
        model: "claude-sonnet-4-5".into(),
        stop_reason,
        content,
        usage: json!({ "input_tokens": 100, "output_tokens": 20 }),
        raw_body: b"{}".to_vec(),
    }
}

fn tool(id: &str, name: &str, input: Value) -> ContentBlock {
    ContentBlock::ToolUse { id: id.into(), name: name.into(), input }
}

fn end(id: &str) -> ModelResponse {
    reply(id, StopReason::EndTurn, vec![ContentBlock::Text { text: "Stopping.".into() }])
}

/// Turn 1 records an assumption and a claim-less (Unchecked) `result` as the final entry; turn 2
/// calls `solve_finish`, which reports `finished_open_items` against `final_tier_at_least
/// verified`. F25 refuses a claim-less `final_answer` under `calculate`, and `solve_finish`
/// accepts a `result` as the final entry there.
fn open_items_turns() -> Vec<ModelResponse> {
    vec![
        reply("t1", StopReason::ToolUse, vec![
            tool("a1", "step_record", json!({ "entry_type": "assumption", "summary": "given", "details": "d", "depends_on": [] })),
            tool("a2", "step_record", json!({ "entry_type": "result", "summary": "x = 2", "details": "no claims", "depends_on": ["e-1"] })),
        ]),
        finish("t2"),
    ]
}

fn finish(id: &str) -> ModelResponse {
    reply(id, StopReason::ToolUse, vec![tool(
        &format!("{id}-f"),
        "solve_finish",
        json!({ "final_entry_id": "e-2", "summary_markdown": "x = 2", "outcome": "finished" }),
    )])
}

fn note(i: usize) -> ModelResponse {
    reply(&format!("n{i}"), StopReason::ToolUse, vec![tool(&format!("n{i}-t"), "ledger_note", json!({ "text": format!("repair note {i}") }))])
}

fn seed(ledger: &Ledger, sid: &str, per_leg: u32) {
    seed_with_run_cap(ledger, sid, per_leg, 24);
}

fn seed_with_run_cap(ledger: &Ledger, sid: &str, per_leg: u32, run_cap: u32) {
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    let msha = compute_math_sha256(&[], &Default::default(), &[], "");
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &json!({
        "revision": 1, "statement": "Solve x + 1 = 3", "task_kind": "calculate",
        "target": { "description": "x = 2", "form": "closed_form" },
        "done": [{ "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } }],
        "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
        "roles": { "solver": { "provider": "anthropic", "model": "claude-sonnet-4-5" }, "verifier": { "provider": "openai", "model": "gpt-4.1" } },
        "budgets": { "max_model_calls": run_cap, "max_wall_minutes": 30, "max_model_calls_per_leg": per_leg, "max_review_loops": 2, "max_gate_bounces": 3 },
        "review": "final_only", "tool_profile": "solve/1", "math_sha256": msha
    })).unwrap();
}

fn router(dir: &std::path::Path, sid: &str) -> (Arc<ResearchEnv>, Router, Arc<SolveGate>) {
    let env = Arc::new(ResearchEnv::new(dir));
    let epoch = Arc::new(StubEpoch(AtomicU64::new(1)));
    let sympy: Arc<dyn ToolHandler> = Arc::new(|_: &CallCtx<'_>, _: &Value| Ok(json!({ "ok": true })));
    let runner: Arc<dyn CheckProcessRunner> = Arc::new(PassRunner);
    let host = ProfileHostTools::new(epoch.clone(), sympy)
        .with_solve_check(solve_check_host_v1(epoch, Arc::clone(&env), Arc::clone(&runner)));
    let mut reg = Registry::new();
    let policy = register_profile(&solve_v1(), &mut reg, Arc::clone(&env), host).unwrap();
    let ledger = Ledger::open(dir).unwrap();
    let seq0 = ledger.read_session(sid).unwrap().last().map_or(0, |e| e.seq);
    let (gate, chain) = solve_gate_chain(Arc::clone(&env), runner, seq0, seq0);
    let router = Router::new(reg, policy, ledger, sid, Arc::new(ApproveAll))
        .with_tool_profile(PROFILE_SOLVE_V1)
        .with_gate(chain);
    (env, router, gate)
}

fn cfg<'a>(env: Arc<ResearchEnv>, gate: Arc<SolveGate>) -> SolveLoopConfig<'a> {
    SolveLoopConfig {
        model_requested: "claude-sonnet-4-5".into(),
        model: "claude-sonnet-4-5".into(),
        max_tokens: 4096,
        reasoning_effort: None,
        containment: "test".into(),
        contained: true,
        prompt: "Solve it.".into(),
        run_id: Some("run-f3".into()),
        context_window_chars: 400_000,
        brief_budget_chars: 16_000,
        extra_prompt_sections: Vec::new(),
        env,
        solve_gate: Some(gate),
        canonicalizer: Some(&StubCanonicalizer),
        worker_runtime: None,
        hooks: None,
        human: None,
        cancel: None,
    }
}

/// `solve.done` (through the fold) agrees with the run bar's live count at session end.
fn assert_done_calls_final(events: &[Event]) {
    let done = SolveState::from_events(events).done.expect("solve.done");
    assert_eq!(done.model_calls, research_tools::solve_done_calls::model_calls_now(events));
}

fn count(events: &[Event], kind: &str) -> usize {
    events.iter().filter(|e| e.kind == kind).count()
}

#[test]
fn repair_round_is_skipped_when_budget_cannot_finish_it() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    // Leg cap 6: after 2 calls only 4 remain, below the 4 solver + 1 review minimum.
    seed(&ledger, "s-f3-skip", 6);
    let (env, router, gate) = router(tmp.path(), "s-f3-skip");
    let mut turns = open_items_turns();
    turns.push(end("t3"));
    let tr = QueueTransport::new(turns);
    let out = run_solve_loop(&tr, &router, &ledger, &cfg(env, gate), &mut NoopSink).unwrap();
    assert_eq!(out, SessionOutcome::Completed { turns: 3, stop_reason: "end_turn".into() });
    let events = ledger.read_session("s-f3-skip").unwrap();
    assert_eq!(count(&events, event_kinds::SOLVE_DONE), 1);
    assert_eq!(count(&events, event_kinds::SOLVE_REPAIR_ROUND), 0, "no repair round without headroom");
    assert_done_calls_final(&events);
    assert_eq!(count(&events, event_kinds::SOLVE_PAUSED), 0);
    assert_eq!(
        SolveState::from_events(&events).run_status,
        SolveRunStatus::Done(SolveDoneStatus::FinishedOpenItems)
    );
}

#[test]
fn cap_inside_repair_round_completes_as_done_with_open_items_and_continue_does_not_repeat_it() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    // Leg cap 9: the repair starts at 2/9 (7 left) and the solver never calls `solve_finish` again.
    seed(&ledger, "s-f3-cap", 9);
    let (env, router_1, gate) = router(tmp.path(), "s-f3-cap");
    let mut turns = open_items_turns();
    turns.extend((3..=9).map(note));
    let tr = QueueTransport::new(turns);
    let out = run_solve_loop(&tr, &router_1, &ledger, &cfg(env, gate), &mut NoopSink).unwrap();
    assert_eq!(out, SessionOutcome::Completed { turns: 9, stop_reason: "repair_budget_exhausted".into() });
    let events = ledger.read_session("s-f3-cap").unwrap();
    assert_eq!(count(&events, event_kinds::SOLVE_REPAIR_ROUND), 1);
    assert_eq!(count(&events, event_kinds::SOLVE_PAUSED), 0, "a cap inside the repair must not pause");
    assert_done_calls_final(&events);
    assert_eq!(
        SolveState::from_events(&events).run_status,
        SolveRunStatus::Done(SolveDoneStatus::FinishedOpenItems)
    );
    let seen = tr.seen.lock().unwrap();
    let repair_msg = format!("{:?}", seen[2].messages);
    assert!(repair_msg.contains("solve_repair_round") && repair_msg.contains("model calls remain"), "repair prompt missing");
    drop(seen);

    // Continue: a second `finished_open_items` must not start a second repair round.
    let (_, router_2, gate_2) = router(tmp.path(), "s-f3-cap");
    let tr2 = QueueTransport::new(vec![finish("r1"), end("r2")]);
    let mut cfg2 = cfg(Arc::new(ResearchEnv::new(tmp.path())), gate_2);
    cfg2.prompt = "Continue.".into();
    let out2 = resume_solve_loop(&tr2, &router_2, &ledger, &cfg2, &mut NoopSink).unwrap();
    assert_eq!(out2, SessionOutcome::Completed { turns: 2, stop_reason: "end_turn".into() });
    let events2 = ledger.read_session("s-f3-cap").unwrap();
    assert_eq!(count(&events2, event_kinds::SOLVE_DONE), 2);
    assert_eq!(count(&events2, event_kinds::SOLVE_REPAIR_ROUND), 1, "one repair round per run");
}

/// Mirrors the loop's prompt-size estimate (system, message blocks, tool names and descriptions).
fn estimated_chars(req: &ModelRequest) -> usize {
    let mut chars = req.system.as_deref().map_or(0, |s| s.chars().count());
    for m in &req.messages {
        for b in &m.content {
            chars += match b {
                ContentBlock::Text { text } => text.chars().count(),
                ContentBlock::ToolUse { name, input, .. } => name.chars().count() + input.to_string().chars().count(),
                ContentBlock::ToolResult { content, .. } => content.chars().count(),
                _ => 0,
            };
        }
    }
    chars + req.tools.iter().map(|t| t.name.chars().count() + t.description.chars().count()).sum::<usize>()
}

/// Review finding (F3/D6): a context auto checkpoint inside the repair round tags its
/// `session.resume` with `repair_round`, so when the run cap later ends the round the run still
/// reads "Done with open items" and not Running.
#[test]
fn auto_checkpoint_inside_repair_round_keeps_done_with_open_items() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let script = || {
        let mut turns = open_items_turns();
        turns.extend((3..=7).map(note));
        turns
    };
    // Probe: the same script without auto checkpoints measures the prompt size of each turn.
    seed_with_run_cap(&ledger, "s-f3-probe", 20, 7);
    let (env_p, router_p, gate_p) = router(tmp.path(), "s-f3-probe");
    let probe = QueueTransport::new(script());
    let mut cfg_p = cfg(env_p, gate_p);
    cfg_p.context_window_chars = 0;
    run_solve_loop(&probe, &router_p, &ledger, &cfg_p, &mut NoopSink).unwrap();
    let sizes: Vec<usize> = probe.seen.lock().unwrap().iter().map(estimated_chars).collect();
    assert!(sizes.len() >= 4 && sizes[2] < sizes[3], "{sizes:?}");

    // Real run: the checkpoint fires at turn 4 (the repair round starts at turn 3); run cap 7
    // leaves 5 calls at the repair start, enough to start it, and then ends it.
    seed_with_run_cap(&ledger, "s-f3-ckpt", 20, 7);
    let (env, router_r, gate) = router(tmp.path(), "s-f3-ckpt");
    let tr = QueueTransport::new(script());
    let mut cfg_r = cfg(env, gate);
    cfg_r.context_window_chars = (sizes[3] * 100).div_ceil(60);
    let out = run_solve_loop(&tr, &router_r, &ledger, &cfg_r, &mut NoopSink).unwrap();
    assert_eq!(out, SessionOutcome::Completed { turns: 7, stop_reason: "repair_budget_exhausted".into() });
    let events = ledger.read_session("s-f3-ckpt").unwrap();
    let resumes: Vec<&Event> = events.iter().filter(|e| e.kind == "session.resume").collect();
    assert!(!resumes.is_empty(), "expected an auto checkpoint inside the repair round");
    assert!(resumes.iter().all(|e| e.payload["repair_round"] == json!(true)), "untagged in-round resume");
    assert_eq!(count(&events, event_kinds::SOLVE_PAUSED), 0);
    assert_eq!(
        SolveState::from_events(&events).run_status,
        SolveRunStatus::Done(SolveDoneStatus::FinishedOpenItems)
    );
}
