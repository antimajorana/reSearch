//! Integration replay and measurement tests for #30:
//! 1. Scripted `\sum_{n=1}^\infty 1/n^2` Solve (`Calculate`) replay
//!    (`sympy_eval -> step_record -> check_run -> solve_finish`) completing in `<= 8` calls.
//! 2. Finish-review impact of `Calculate` defaults (`FinalOnly`, cap 6, 24/16 budgets) vs
//!    legacy `ProseOnly` (cap 12, 60/48 budgets), plus Direct-mode `\int_0^1 x^2 dx` single pass.

use agent::verifier_loop::{
    run_finish_review_batches, select_finish_review_targets_for, SolveVerifierConfig,
    SolveVerifierRunCtx,
};
use agent::verifier_tools::{CheckRunnerBinding, IsolatedPythonWorker, IsolatedWorkerFactory};
use agent::{
    run_autonomous_research_loop, run_solve_loop, AgentConfig, AutonomousConfig, AutonomousRoles,
    CancelToken, ContentBlock, GuardrailConfig, ModelRequest, ModelResponse, NoopSink,
    PreparedRequest, SessionOutcome, SolveHostHooks, SolveLoopConfig, StopReason,
    StreamObserver, Transport, TransportError, TransportErrorKind, TransportInfo,
    DEFAULT_MAX_TOKENS, DEFAULT_MAX_TURNS, RESEARCH_SYSTEM_PROMPT,
};
use ledger::Ledger;
use research_tools::run_budget::{count_model_calls, count_model_calls_breakdown, RunScope};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{solve_check_host_v1, solve_gate_chain, PauseTrigger, SolveGate};
use research_tools::solve_model::{
    compute_math_sha256, event_kinds, ReviewPolicy, SolveBudgets, SolveDoneStatus, TaskKind,
};
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::{
    register_profile, solve_v1, ProfileHostTools, PROFILE_SOLVE_V1,
};
use research_tools::{register_research_tools, research_policy, ResearchEnv};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tools::{
    ApprovalReply, ApprovalRequest, Approver, CallCtx, Registry, Router, ToolHandler, WorkerEpoch,
};

struct ScriptedTransport {
    replies: Mutex<VecDeque<Result<ModelResponse, TransportError>>>,
    last_sympy_ref: Mutex<Option<String>>,
}

impl ScriptedTransport {
    fn new(replies: Vec<ModelResponse>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().map(Ok).collect()),
            last_sympy_ref: Mutex::new(None),
        }
    }
}

fn replace_sympy_ref(val: &mut Value, call_ref: &str) {
    match val {
        Value::String(s) if s == "__SYMPY_REF__" => *s = call_ref.to_string(),
        Value::Array(arr) => arr.iter_mut().for_each(|v| replace_sympy_ref(v, call_ref)),
        Value::Object(map) => map.values_mut().for_each(|v| replace_sympy_ref(v, call_ref)),
        _ => {}
    }
}

impl Transport for ScriptedTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo {
            provider: "anthropic-messages",
            endpoint: "http://127.0.0.1:0/v1/messages".into(),
            api_key_env: "MOCK_KEY".into(),
        }
    }

    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        for msg in &req.messages {
            for blk in &msg.content {
                if let ContentBlock::ToolResult { content, .. } = blk {
                    if let Ok(parsed) = serde_json::from_str::<Value>(content) {
                        if let Some(cref) = parsed.get("tool_call_ref").and_then(Value::as_str) {
                            *self.last_sympy_ref.lock().unwrap() = Some(cref.to_string());
                        }
                    }
                }
            }
        }
        Ok(PreparedRequest {
            body: serde_json::to_vec(&json!({ "model": req.model, "messages": req.messages.len() }))
                .unwrap(),
        })
    }

    fn send_prepared(&self, _req: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let next = self.replies.lock().unwrap().pop_front().unwrap_or_else(|| {
            Err(TransportError {
                kind: TransportErrorKind::HttpStatus,
                status: None,
                message: "scripted transport exhausted".into(),
                raw_body: None,
            })
        });
        let cref = self.last_sympy_ref.lock().unwrap().clone();
        next.map(|mut resp| {
            if let Some(ref cr) = cref {
                for blk in &mut resp.content {
                    if let ContentBlock::ToolUse { input, .. } = blk {
                        replace_sympy_ref(input, cr);
                    }
                }
            }
            resp
        })
    }

    fn send_prepared_streaming(
        &self,
        req: &PreparedRequest,
        _obs: &mut dyn StreamObserver,
    ) -> Result<ModelResponse, TransportError> {
        self.send_prepared(req)
    }
}

fn tool_use(id: &str, name: &str, input: Value) -> ModelResponse {
    ModelResponse {
        id: Some(format!("resp_{id}")),
        model: "claude-sonnet-4-5".into(),
        stop_reason: StopReason::ToolUse,
        content: vec![ContentBlock::ToolUse {
            id: id.into(),
            name: name.into(),
            input,
        }],
        usage: json!({ "input_tokens": 80, "output_tokens": 25 }),
        raw_body: b"{}".to_vec(),
    }
}

fn end_turn(text: &str) -> ModelResponse {
    ModelResponse {
        id: Some("resp_end".into()),
        model: "claude-sonnet-4-5".into(),
        stop_reason: StopReason::EndTurn,
        content: vec![ContentBlock::Text { text: text.into() }],
        usage: json!({ "input_tokens": 60, "output_tokens": 15 }),
        raw_body: b"{}".to_vec(),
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

struct StubCheckRunner;
impl CheckProcessRunner for StubCheckRunner {
    fn run_check(
        &self,
        _name: &str,
        _handles: &BTreeMap<String, String>,
        _params: &Value,
        _timeout: Duration,
        _required_epoch: Option<u64>,
    ) -> Result<CheckExecResult, CheckExecError> {
        Ok(CheckExecResult {
            raw: json!({ "outcome": "pass", "residual": "0", "residual_latex": "0", "guard_points": 5 }),
            epoch: 1,
            request_id: 1,
            environment: None,
        })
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

struct ApproveAll;
impl Approver for ApproveAll {
    fn decide(&self, req: &ApprovalRequest) -> ApprovalReply {
        ApprovalReply {
            approved: true,
            digest: req.digest.clone(),
            by: "test".into(),
        }
    }
}

struct NoWorkerFactory;
impl IsolatedWorkerFactory for NoWorkerFactory {
    fn spawn_isolated_python_worker(
        &self,
        _session: &str,
        _purpose: &str,
    ) -> Result<Box<dyn IsolatedPythonWorker>, String> {
        Err("no python worker needed in scripted replay".into())
    }

    fn check_runner(&self, _session: &str) -> Result<CheckRunnerBinding, String> {
        Ok((
            Arc::new(StubCheckRunner),
            Arc::new(StubEpoch(AtomicU64::new(1))),
            true,
        ))
    }

    fn check_canonicalizer(&self, _session: &str) -> Result<Arc<dyn CheckCanonicalizer>, String> {
        Ok(Arc::new(StubCanonicalizer))
    }
}

struct ReplayFinishHooks {
    verifier_transport: Arc<dyn Transport>,
    env: Arc<ResearchEnv>,
    max_verifier_calls: u32,
}

impl SolveHostHooks for ReplayFinishHooks {
    fn before_solve_finish(
        &self,
        ledger: &Ledger,
        session: &str,
        input: &Value,
        _cancel: Option<&CancelToken>,
    ) -> Result<Option<PauseTrigger>, String> {
        let final_id = input
            .get("final_entry_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let events = ledger.read_session(session).map_err(|e| e.to_string())?;
        let state = SolveState::from_events(&events);
        let Some(ref setup) = state.setup else {
            return Ok(None);
        };
        if setup.review == ReviewPolicy::Off
            || select_finish_review_targets_for(&state, final_id, Some(&setup.roles.verifier))
                .is_empty()
        {
            return Ok(None);
        }
        let mut cfg = SolveVerifierConfig::new(setup.roles.verifier.clone());
        cfg.max_model_calls = self.max_verifier_calls;
        let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(NoWorkerFactory);
        let approver: Arc<dyn Approver> = Arc::new(ApproveAll);
        let ctx = SolveVerifierRunCtx {
            transport: self.verifier_transport.as_ref(),
            ledger,
            env: Arc::clone(&self.env),
            session,
            config: &cfg,
            approver,
            factory: &factory,
            cancel: None,
        };
        let _summary = run_finish_review_batches(&ctx, final_id)?;
        Ok(None)
    }
}

fn seed_solve_session(
    ledger: &Ledger,
    session: &str,
    budgets: SolveBudgets,
    review: ReviewPolicy,
) {
    ledger
        .append_with_hash(session, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" }))
        .unwrap();
    let msha = compute_math_sha256(&[], &Default::default(), &[], "");
    ledger
        .append_with_hash(
            session,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Compute $\\sum_{n=1}^{\\infty} 1/n^2$.",
                "task_kind": "calculate",
                "target": { "description": "Exact closed form", "form": "closed_form" },
                "done": [
                    { "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } },
                    { "id": "no_open_flags", "kind": "no_open_flags", "params": {} }
                ],
                "conventions": "",
                "symbols": [],
                "dimensions": {},
                "assumptions": [],
                "sources": [],
                "roles": {
                    "solver": { "provider": "anthropic", "model": "claude-sonnet-4-5" },
                    "verifier": { "provider": "openai", "model": "gpt-5" }
                },
                "budgets": budgets,
                "review": review,
                "tool_profile": "solve/1",
                "math_sha256": msha
            }),
        )
        .unwrap();
}

fn setup_solve_router(
    dir: &std::path::Path,
    session: &str,
) -> (Arc<ResearchEnv>, Router, Arc<SolveGate>) {
    let env = Arc::new(ResearchEnv::new(dir));
    let epoch = Arc::new(StubEpoch(AtomicU64::new(1)));
    let sympy: Arc<dyn ToolHandler> = Arc::new(|_: &CallCtx<'_>, _: &Value| {
        Ok(json!({
            "ok": true,
            "value": "pi**2/6",
            "error": Value::Null,
            "exprs_out": {
                "partial_lhs": "Sum(1/k**2, (k, 1, n))",
                "partial_rhs": "harmonic(n, 2)",
                "basel_lhs": "Sum(1/n**2, (n, 1, oo))",
                "basel_rhs": "pi**2/6"
            }
        }))
    });
    let runner: Arc<dyn CheckProcessRunner> = Arc::new(StubCheckRunner);
    let host = ProfileHostTools::new(epoch.clone(), sympy)
        .with_solve_check(solve_check_host_v1(epoch, Arc::clone(&env), Arc::clone(&runner)));
    let mut reg = Registry::new();
    let policy = register_profile(&solve_v1(), &mut reg, Arc::clone(&env), host).unwrap();
    let ledger = Ledger::open(dir).unwrap();
    let seq0 = ledger.read_session(session).unwrap().last().map_or(0, |e| e.seq);
    let (gate, chain) = solve_gate_chain(Arc::clone(&env), runner, seq0, seq0);
    let router = Router::new(reg, policy, ledger, session, Arc::new(ApproveAll))
        .with_tool_profile(PROFILE_SOLVE_V1)
        .with_gate(chain);
    (env, router, gate)
}

fn make_cfg<'a>(env: Arc<ResearchEnv>, gate: Arc<SolveGate>, hooks: &'a ReplayFinishHooks, run_id: String) -> SolveLoopConfig<'a> {
    SolveLoopConfig {
        model_requested: "claude-sonnet-4-5".into(), model: "claude-sonnet-4-5".into(),
        max_tokens: 4096, reasoning_effort: None, containment: "test".into(), contained: true,
        prompt: "Compute \\sum_{n=1}^\\infty 1/n^2.".into(), run_id: Some(run_id),
        context_window_chars: 400_000, brief_budget_chars: 16_000, extra_prompt_sections: Vec::new(),
        env, solve_gate: Some(gate), canonicalizer: Some(&StubCanonicalizer),
        worker_runtime: None, hooks: Some(hooks), human: None, cancel: None,
    }
}

#[test]
fn sum_1_over_n2_solve_calculate_completes_under_8_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-basel-calc";
    seed_solve_session(&ledger, sid, SolveBudgets::for_task_kind(TaskKind::Calculate), ReviewPolicy::for_task_kind(TaskKind::Calculate));
    let (env, router, gate) = setup_solve_router(tmp.path(), sid);

    let solver = ScriptedTransport::new(vec![
        tool_use("t1", "sympy_eval", json!({ "code": "sum_series = Sum(1/n**2, (n, 1, oo)); rhs = pi**2/6" })),
        tool_use("t2", "step_record", json!({
            "entry_type": "symbolic_computation", "summary": "Express partial sum identity in SymPy",
            "details": "Constructed Sum(1/k**2, (k, 1, n)) = harmonic(n, 2).",
            "depends_on": [], "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "partial_lhs@1", "relation": "eq", "rhs": "partial_rhs@1" }]
        })),
        tool_use("t3", "step_record", json!({
            "entry_type": "final_answer", "summary": "Basel sum equals pi^2/6",
            "details": "Conclude the Basel sum from verified symbolic identity.",
            "depends_on": ["e-1"], "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "basel_lhs@1", "relation": "eq", "rhs": "basel_rhs@1" }]
        })),
        tool_use("t4", "check_run", json!({ "entry_id": "e-2", "claim_index": 0, "check": "identity_symbolic" })),
        tool_use("t5", "solve_finish", json!({
            "outcome": "finished", "final_entry_id": "e-2",
            "summary_markdown": "Exact sum: $\\sum_{n=1}^{\\infty} 1/n^2 = \\pi^2/6$."
        })),
        end_turn("The sum $\\sum_{n=1}^{\\infty} 1/n^2$ evaluates to $\\pi^2/6$."),
    ]);

    let hooks = ReplayFinishHooks {
        verifier_transport: Arc::new(ScriptedTransport::new(vec![])),
        env: Arc::clone(&env),
        max_verifier_calls: research_tools::solve_verifier_core::SOLVE_VERIFIER_MAX_MODEL_CALLS,
    };
    let cfg = make_cfg(env, gate, &hooks, "run-basel".into());
    let outcome = run_solve_loop(&solver, &router, &ledger, &cfg, &mut NoopSink).unwrap();
    assert!(matches!(outcome, SessionOutcome::Completed { .. }), "got {outcome:?}");

    let events = ledger.read_session(sid).unwrap();
    let total_calls = count_model_calls(&events, RunScope::All);
    let bd = count_model_calls_breakdown(&events, RunScope::All);
    println!("#30 measurement solve_calculate_replay: total={total_calls} main_loop={} verifier={} delegated={}", bd.main_loop, bd.verifier, bd.delegated);
    assert!(total_calls <= 8, "expected <= 8 model calls, got {total_calls} ({bd:?})");
    assert_eq!(bd.verifier, 0, "Calculate FinalOnly skips verifier on verified final");
    let st = SolveState::from_events(&events);
    let done = st.done.as_ref().unwrap_or_else(|| {
        let trace: Vec<_> = events.iter().map(|e| format!("{}: {}", e.kind, e.payload)).collect();
        panic!("solve.done must be recorded; outcome={outcome:?}; events:\n{}", trace.join("\n"));
    });
    assert_eq!(done.status, SolveDoneStatus::Finished);
}

#[test]
fn sum_1_over_n2_prose_step_before_vs_after_and_direct_integral_replay() {
    let run_with_prose = |sid: &str, budgets: SolveBudgets, review: ReviewPolicy, v_cap: u32, v_turns: usize| {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap();
        seed_solve_session(&ledger, sid, budgets, review);
        let (env, router, gate) = setup_solve_router(tmp.path(), sid);

        let solver = ScriptedTransport::new(vec![
            tool_use("t1", "sympy_eval", json!({ "code": "basel_lhs = Sum(1/n**2, (n, 1, oo)); basel_rhs = pi**2/6" })),
            tool_use("t2", "step_record", json!({
                "entry_type": "symbolic_computation", "summary": "Express partial sum identity in SymPy",
                "details": "Partial sums agree with harmonic(n, 2).",
                "depends_on": [], "tool_call_refs": ["__SYMPY_REF__"],
                "claims": [{ "form": "equation", "lhs": "partial_lhs@1", "relation": "eq", "rhs": "partial_rhs@1" }]
            })),
            tool_use("t3", "step_record", json!({
                "entry_type": "derivation", "summary": "Justify Basel series convergence via integral test",
                "details": "Terms scale as 1/n^2, so the series converges absolutely.", "depends_on": ["e-1"]
            })),
            tool_use("t4", "step_record", json!({
                "entry_type": "final_answer", "summary": "Basel sum equals pi^2/6",
                "details": "Evaluated via SymPy.", "depends_on": ["e-2"], "tool_call_refs": ["__SYMPY_REF__"],
                "claims": [{ "form": "equation", "lhs": "basel_lhs@1", "relation": "eq", "rhs": "basel_rhs@1" }]
            })),
            tool_use("t5", "solve_finish", json!({
                "outcome": "finished", "final_entry_id": "e-3", "summary_markdown": "Sum is $\\pi^2/6$."
            })),
            end_turn("Final answer: $\\pi^2/6$."),
        ]);
        let v_resps: Vec<ModelResponse> = (0..v_turns)
            .map(|i| tool_use(&format!("v{i}"), "report_verdict",
                json!({ "verdicts": [{ "entry_id": "e-2", "verdict": "accepted", "summary": "Series convergence check holds." }] })))
            .collect();
        let hooks = ReplayFinishHooks {
            verifier_transport: Arc::new(ScriptedTransport::new(v_resps)),
            env: Arc::clone(&env), max_verifier_calls: v_cap,
        };
        let cfg = make_cfg(env, gate, &hooks, format!("run-{sid}"));
        let outcome = run_solve_loop(&solver, &router, &ledger, &cfg, &mut NoopSink).unwrap();
        let events = ledger.read_session(sid).unwrap();
        let st = SolveState::from_events(&events);
        assert!(st.done.is_some(), "{sid}: solve.done missing; outcome={outcome:?}");
        count_model_calls_breakdown(&events, RunScope::All)
    };

    let before_bd = run_with_prose("before", SolveBudgets::default(), ReviewPolicy::ProseOnly, 12, 1);
    let after_bd = run_with_prose("after", SolveBudgets::for_task_kind(TaskKind::Calculate),
        ReviewPolicy::for_task_kind(TaskKind::Calculate), research_tools::solve_verifier_core::SOLVE_VERIFIER_MAX_MODEL_CALLS, 0);
    println!("#30 measurement prose_replay: before_total={} (main_loop={}, verifier={}) after_total={} (main_loop={}, verifier={})",
        before_bd.total(), before_bd.main_loop, before_bd.verifier, after_bd.total(), after_bd.main_loop, after_bd.verifier);
    assert_eq!(before_bd.verifier, 1);
    assert_eq!(after_bd.verifier, 0);
    assert!(after_bd.total() < before_bd.total());
    assert!(after_bd.total() <= 8, "after total {}", after_bd.total());

    let dir = tempfile::tempdir().unwrap();
    let env_d = Arc::new(ResearchEnv::new(dir.path()));
    let mut reg_d = Registry::new();
    register_research_tools(&mut reg_d, Arc::clone(&env_d));
    let ledger_d = Ledger::open(dir.path()).unwrap();
    let sid_d = "s-direct-integral";
    let router_d = Router::new(reg_d, research_policy(), Ledger::open(dir.path()).unwrap(), sid_d, Arc::new(ApproveAll));
    let transport_d = ScriptedTransport::new(vec![
        tool_use("d1", "sympy_eval", json!({ "code": "integrate(x**2, (x, 0, 1))" })),
        end_turn("Direct answer: $\\int_0^1 x^2\\,dx = 1/3$."),
    ]);
    let cfg_d = AgentConfig {
        prompt: "Compute \\int_0^1 x^2 dx.".into(), model_requested: "claude-sonnet-4-5".into(),
        model: "claude-sonnet-4-5".into(), system_prompt: RESEARCH_SYSTEM_PROMPT.into(),
        max_turns: DEFAULT_MAX_TURNS, max_tokens: DEFAULT_MAX_TOKENS,
        containment: "test".into(), contained: false, reasoning_effort: None,
    };
    let auto_d = AutonomousConfig {
        guardrails: GuardrailConfig { verification_mode: false, calculation_mode: false, ..Default::default() },
        use_strategist: false, max_verification_rounds: 0, ..Default::default()
    };
    let out_d = run_autonomous_research_loop(&transport_d, &AutonomousRoles::default(), &router_d, &ledger_d, &env_d, &cfg_d, &auto_d, None, &mut NoopSink).unwrap();
    assert!(matches!(out_d, SessionOutcome::Completed { turns: 2, .. }), "got {out_d:?}");
    let ev_d = ledger_d.read_session(sid_d).unwrap();
    let bd_d = count_model_calls_breakdown(&ev_d, RunScope::All);
    println!("#30 measurement direct_integral: total={} main_loop={} verifier={} strategist={}", bd_d.total(), bd_d.main_loop, bd_d.verifier, bd_d.strategist);
    assert_eq!(bd_d.main_loop, 2);
    assert_eq!(bd_d.verifier, 0);
    assert_eq!(bd_d.strategist, 0);
}
