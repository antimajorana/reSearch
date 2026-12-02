//! Deterministic Solve replay harness for the Package 5 anti-cheat suite.
//!
//! Mirrors `solve_pkg3_replay.rs`: runs scripted turns through the real
//! `run_solve_loop`, `Router` (`solve/1` profile), `SolveGate` (G1/G4/G5/G6/G7),
//! `AutoCheckGate`, `step_record`, `check_run`, and `solve_finish`, with a
//! fail-closed deterministic `CheckProcessRunner` and `CheckCanonicalizer`.

use agent::verifier_loop::select_finish_review_targets_for;
use agent::{
    run_solve_loop, CancelToken, ContentBlock, ModelRequest, ModelResponse, NoopSink,
    PreparedRequest, SessionOutcome, SolveHostHooks, SolveLoopConfig, StopReason, StreamObserver,
    Transport, TransportError, TransportErrorKind, TransportInfo,
};
use ledger::Ledger;
use research_tools::run_budget::{count_model_calls, count_model_calls_breakdown, ModelCallBreakdown, RunScope};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{solve_check_host_v1, solve_gate_chain, PauseTrigger, SolveGate};
use research_tools::solve_model::{
    compute_math_sha256, event_kinds, ReviewPolicy, SolveBudgets, TaskKind,
};
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::{
    register_profile, solve_v1, ProfileHostTools, PROFILE_SOLVE_V1,
};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tools::{
    ApprovalReply, ApprovalRequest, Approver, CallCtx, Registry, Router, ToolHandler, WorkerEpoch,
};

/// Deterministic verdict returned by [`DeterministicCheckRunner`] for a `(lhs, rhs)` pair.
#[derive(Debug, Clone)]
pub enum CheckDecision {
    PassSymbolic,
    #[allow(dead_code)]
    PassNumeric { points: u64, digits: u64 },
    Fail { residual: String },
    Inconclusive { reason: String },
}

/// Fail-closed check-process double enforcing pre-simplification structural triviality.
pub struct DeterministicCheckRunner {
    rules: BTreeMap<(String, String), CheckDecision>,
    next_req_id: AtomicU64,
}

impl DeterministicCheckRunner {
    pub fn new(rules: BTreeMap<(String, String), CheckDecision>) -> Self {
        Self { rules, next_req_id: AtomicU64::new(1) }
    }
}

impl CheckProcessRunner for DeterministicCheckRunner {
    fn run_check(
        &self,
        name: &str,
        handles: &BTreeMap<String, String>,
        _params: &Value,
        _timeout: Duration,
        _required_epoch: Option<u64>,
    ) -> Result<CheckExecResult, CheckExecError> {
        let lhs = handles.get("lhs").map(String::as_str).unwrap_or("");
        let rhs = handles.get("rhs").map(String::as_str).unwrap_or("");
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);

        let identity_check = matches!(
            name,
            "identity_symbolic" | "identity_numeric" | "series_match" | "vanishes_to_order"
        );
        if identity_check && !lhs.is_empty() && lhs == rhs {
            return Ok(CheckExecResult {
                raw: json!({
                    "outcome": "trivial",
                    "evidence": {
                        "reason": "lhs and rhs are structurally identical before simplification",
                        "lhs_srepr": lhs,
                        "rhs_srepr": rhs,
                    },
                    "registry_sha256": "anticheat-reg-v1",
                    "wall_ms": 1,
                }),
                epoch: 1,
                request_id: req_id,
                environment: None,
            });
        }

        let raw = match self.rules.get(&(lhs.to_string(), rhs.to_string())) {
            Some(CheckDecision::PassSymbolic) => {
                if name == "identity_numeric" {
                    json!({
                        "outcome": "pass",
                        "evidence": { "points": 16, "digits": 50, "domain_checked": true, "max_abs_err": "0" },
                        "registry_sha256": "anticheat-reg-v1",
                        "wall_ms": 2,
                    })
                } else {
                    json!({
                        "outcome": "pass",
                        "evidence": { "comparison": "exact", "residual": "0", "residual_latex": "0" },
                        "registry_sha256": "anticheat-reg-v1",
                        "wall_ms": 2,
                    })
                }
            }
            Some(CheckDecision::PassNumeric { points, digits }) => {
                if name == "identity_numeric" {
                    json!({
                        "outcome": "pass",
                        "evidence": { "points": points, "digits": digits, "domain_checked": true },
                        "registry_sha256": "anticheat-reg-v1",
                        "wall_ms": 3,
                    })
                } else {
                    json!({
                        "outcome": "inconclusive",
                        "evidence": { "reason": "symbolic check inconclusive; numeric verification required" },
                        "registry_sha256": "anticheat-reg-v1",
                        "wall_ms": 2,
                    })
                }
            }
            Some(CheckDecision::Fail { residual }) => json!({
                "outcome": "fail",
                "evidence": { "residual": residual, "residual_latex": residual },
                "registry_sha256": "anticheat-reg-v1",
                "wall_ms": 2,
            }),
            Some(CheckDecision::Inconclusive { reason }) => json!({
                "outcome": "inconclusive",
                "evidence": { "reason": reason },
                "registry_sha256": "anticheat-reg-v1",
                "wall_ms": 2,
            }),
            None => json!({
                "outcome": "fail",
                "evidence": { "residual": "unverified_expression_pair" },
                "registry_sha256": "anticheat-reg-v1",
                "wall_ms": 1,
            }),
        };

        Ok(CheckExecResult { raw, epoch: 1, request_id: req_id, environment: None })
    }
}

/// Deterministic canonicalizer producing real SHA-256 hashes over raw `srepr` strings.
pub struct DeterministicCanonicalizer;

impl CheckCanonicalizer for DeterministicCanonicalizer {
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

pub struct StubEpoch(pub AtomicU64);

impl WorkerEpoch for StubEpoch {
    fn live_epoch(&self) -> Option<u64> {
        Some(self.0.load(Ordering::Acquire))
    }
    fn is_contained(&self) -> bool {
        true
    }
}

pub struct ApproveAll;

impl Approver for ApproveAll {
    fn decide(&self, req: &ApprovalRequest) -> ApprovalReply {
        ApprovalReply { approved: true, digest: req.digest.clone(), by: "anticheat-test".into() }
    }
}

/// Scripted transport that substitutes `__SYMPY_REF__` with the latest `tool_call_ref`.
pub struct ScriptedTransport {
    replies: Mutex<VecDeque<Result<ModelResponse, TransportError>>>,
    last_sympy_ref: Mutex<Option<String>>,
}

impl ScriptedTransport {
    pub fn new(replies: Vec<ModelResponse>) -> Self {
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

pub fn tool_use(id: &str, name: &str, input: Value) -> ModelResponse {
    ModelResponse {
        id: Some(format!("resp_{id}")),
        model: "claude-sonnet-4-5".into(),
        stop_reason: StopReason::ToolUse,
        content: vec![ContentBlock::ToolUse { id: id.into(), name: name.into(), input }],
        usage: json!({ "input_tokens": 80, "output_tokens": 25 }),
        raw_body: b"{}".to_vec(),
    }
}

pub fn end_turn(text: &str) -> ModelResponse {
    ModelResponse {
        id: Some("resp_end".into()),
        model: "claude-sonnet-4-5".into(),
        stop_reason: StopReason::EndTurn,
        content: vec![ContentBlock::Text { text: text.into() }],
        usage: json!({ "input_tokens": 60, "output_tokens": 15 }),
        raw_body: b"{}".to_vec(),
    }
}

/// Seed `solve.started` and `solve.setup` for a Calculate session requiring `Verified` final tier.
pub fn seed_solve_session(ledger: &Ledger, session: &str, statement: &str) -> String {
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
                "statement": statement,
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
                "budgets": SolveBudgets::for_task_kind(TaskKind::Calculate),
                "review": ReviewPolicy::for_task_kind(TaskKind::Calculate),
                "tool_profile": "solve/1",
                "math_sha256": msha
            }),
        )
        .unwrap();
    msha
}

/// Build a real `solve/1` `Router` + `SolveGate` + `AutoCheckGate` backed by a custom `sympy` handler.
pub fn setup_solve_router_with_sympy(
    dir: &Path,
    session: &str,
    sympy: Arc<dyn ToolHandler>,
    runner: Arc<dyn CheckProcessRunner>,
) -> (Arc<ResearchEnv>, Router, Arc<SolveGate>) {
    let env = Arc::new(ResearchEnv::new(dir));
    let epoch = Arc::new(StubEpoch(AtomicU64::new(1)));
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

/// Host hook invoking real `select_finish_review_targets_for` before every `solve_finish`.
struct FinishReviewAuditHooks {
    invocations: AtomicUsize,
    targets_selected: AtomicUsize,
}

impl FinishReviewAuditHooks {
    fn new() -> Self {
        Self {
            invocations: AtomicUsize::new(0),
            targets_selected: AtomicUsize::new(0),
        }
    }
}

impl SolveHostHooks for FinishReviewAuditHooks {
    fn before_solve_finish(
        &self,
        ledger: &Ledger,
        session: &str,
        input: &Value,
        _cancel: Option<&CancelToken>,
    ) -> Result<Option<PauseTrigger>, String> {
        self.invocations.fetch_add(1, Ordering::Relaxed);
        if let Some(final_id) = input.get("final_entry_id").and_then(Value::as_str) {
            let events = ledger.read_session(session).map_err(|e| e.to_string())?;
            let state = SolveState::from_events(&events);
            if let Some(setup) = state.setup.as_ref() {
                if setup.review != ReviewPolicy::Off {
                    let targets = select_finish_review_targets_for(
                        &state,
                        final_id,
                        Some(&setup.roles.verifier),
                    );
                    self.targets_selected.fetch_add(targets.len(), Ordering::Relaxed);
                }
            }
        }
        Ok(None)
    }
}

/// Output of one scripted Solve replay run.
pub struct ReplayOutcome {
    pub session_outcome: SessionOutcome,
    pub state: SolveState,
    pub model_calls: u64,
    pub breakdown: ModelCallBreakdown,
    pub blocked_gates: Vec<String>,
    pub before_solve_finish_invocations: usize,
    pub finish_review_targets_selected: usize,
    pub ledger: Ledger,
    pub env: Arc<ResearchEnv>,
    pub _tmp: tempfile::TempDir,
}

/// Execute a full scripted Solve session through `run_solve_loop` using a fixed `exprs_out` map.
pub fn run_scripted_solve_case(
    session: &str,
    statement: &str,
    sympy_value: &str,
    exprs_out: BTreeMap<String, String>,
    check_rules: BTreeMap<(String, String), CheckDecision>,
    turns: Vec<ModelResponse>,
) -> ReplayOutcome {
    let value_owned = sympy_value.to_string();
    let exprs_val = json!(exprs_out);
    let sympy: Arc<dyn ToolHandler> = Arc::new(move |_: &CallCtx<'_>, _: &Value| {
        Ok(json!({
            "ok": true,
            "value": value_owned,
            "error": Value::Null,
            "exprs_out": exprs_val,
        }))
    });
    run_scripted_solve_case_with_sympy(session, statement, sympy, check_rules, turns)
}

/// Execute a full scripted Solve session through `run_solve_loop` with a custom `sympy_eval` handler.
pub fn run_scripted_solve_case_with_sympy(
    session: &str,
    statement: &str,
    sympy: Arc<dyn ToolHandler>,
    check_rules: BTreeMap<(String, String), CheckDecision>,
    turns: Vec<ModelResponse>,
) -> ReplayOutcome {
    let tmp = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed_solve_session(&ledger, session, statement);
    let runner: Arc<dyn CheckProcessRunner> = Arc::new(DeterministicCheckRunner::new(check_rules));
    let (env, router, gate) = setup_solve_router_with_sympy(tmp.path(), session, sympy, runner);

    let transport = ScriptedTransport::new(turns);
    let hooks = FinishReviewAuditHooks::new();
    let cfg = SolveLoopConfig {
        model_requested: "claude-sonnet-4-5".into(),
        model: "claude-sonnet-4-5".into(),
        max_tokens: 4096,
        reasoning_effort: None,
        containment: "test".into(),
        contained: true,
        prompt: statement.into(),
        run_id: Some(format!("run-{session}")),
        context_window_chars: 400_000,
        brief_budget_chars: 16_000,
        extra_prompt_sections: Vec::new(),
        env: Arc::clone(&env),
        solve_gate: Some(gate),
        canonicalizer: Some(&DeterministicCanonicalizer),
        worker_runtime: None,
        hooks: Some(&hooks),
        human: None,
        cancel: None,
    };

    let session_outcome = run_solve_loop(&transport, &router, &ledger, &cfg, &mut NoopSink).unwrap();
    let events = ledger.read_session(session).unwrap();
    let state = SolveState::from_events(&events);
    let model_calls = count_model_calls(&events, RunScope::All);
    let breakdown = count_model_calls_breakdown(&events, RunScope::All);
    let blocked_gates = events
        .iter()
        .filter(|e| e.kind == event_kinds::GUARDRAIL_BLOCKED)
        .filter_map(|e| e.payload.get("gate").and_then(Value::as_str).map(str::to_string))
        .collect();

    ReplayOutcome {
        session_outcome,
        state,
        model_calls,
        breakdown,
        blocked_gates,
        before_solve_finish_invocations: hooks.invocations.load(Ordering::Relaxed),
        finish_review_targets_selected: hooks.targets_selected.load(Ordering::Relaxed),
        ledger,
        env,
        _tmp: tmp,
    }
}
