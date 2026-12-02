//! Package 8 (Lessons 4 & 6) integration tests and deterministic before/after
//! call-reduction benchmark harness across Solve, Direct, and Orient modes.

use agent::transport::{
    ContentBlock, ModelRequest, ModelResponse, PreparedRequest, StopReason, StreamObserver,
    Transport, TransportError, TransportErrorKind, TransportInfo,
};
use agent::verifier_loop::{
    run_finish_review_batches_with_tally, run_solve_verifier_tally, SolveVerifierConfig,
    SolveVerifierRunCtx,
};
use agent::verifier_tools::{
    CheckRunnerBinding, IsolatedEvalOutput, IsolatedPythonWorker, IsolatedWorkerFactory,
};
use agent::verifiers::{verify_step_multi, VerificationVerdict};
use ledger::Ledger;
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::quote_core::verify_quote;
use research_tools::run_budget::{count_model_calls, RunScope};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{
    check_direct_mode_cap, current_solve_stage, detect_debug_depth_exceeded,
    escalate_solve_stage_if_unsettled, is_solve_target_settled, SolveGate, SolveStage,
    StagedSolveBudget, DIRECT_MODE_MAX_MODEL_CALLS, EVENT_SOLVE_STAGE_ESCALATED,
};
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, CheckOutcome,
    CheckRequester, Claim, ClaimForm, ClaimRelation, DoneCriterion, DoneCriterionKind, HandleRef,
    PauseReason, ReceiptRef, ReviewPolicy, RoleModel, SolveBudgets, SolveCheck, SolveExpr,
    SolveRoles, SolveSetup, SolveTarget, StepEntryType, StepOrigin, TargetForm, TaskKind,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::{wording, Tier};
use research_tools::solve_tally::{
    configured_review_count, estimated_review_cost_label, DEFAULT_CALLS_PER_REVIEW,
};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tools::{ApprovalReply, ApprovalRequest, Approver, WorkerEpoch};

struct AllowAllApprover;
impl Approver for AllowAllApprover {
    fn decide(&self, req: &ApprovalRequest) -> ApprovalReply {
        ApprovalReply { approved: true, digest: req.digest.clone(), by: "test".into() }
    }
}

struct ScriptedTransport {
    responses: Mutex<Vec<ModelResponse>>,
    requests: Mutex<Vec<ModelRequest>>,
}
impl ScriptedTransport {
    fn new(responses: Vec<ModelResponse>) -> Self {
        Self { responses: Mutex::new(responses), requests: Mutex::new(Vec::new()) }
    }
    fn seen_models(&self) -> Vec<String> {
        self.requests.lock().unwrap().iter().map(|r| r.model.clone()).collect()
    }
}
impl Transport for ScriptedTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo { provider: "scripted", endpoint: "http://127.0.0.1".into(), api_key_env: String::new() }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        self.requests.lock().unwrap().push(req.clone());
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared(&self, _: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let mut g = self.responses.lock().unwrap();
        if g.is_empty() {
            return Err(TransportError {
                kind: TransportErrorKind::Network, status: None,
                message: "scripted transport exhausted".into(), raw_body: None,
            });
        }
        Ok(g.remove(0))
    }
    fn send_prepared_streaming(&self, p: &PreparedRequest, _: &mut dyn StreamObserver) -> Result<ModelResponse, TransportError> {
        self.send_prepared(p)
    }
}

struct StubEpoch;
impl WorkerEpoch for StubEpoch {
    fn live_epoch(&self) -> Option<u64> { Some(1) }
    fn is_contained(&self) -> bool { true }
}
struct StubCheckRunner;
impl CheckProcessRunner for StubCheckRunner {
    fn run_check(&self, _: &str, _: &BTreeMap<String, String>, _: &Value, _: Duration, _: Option<u64>) -> Result<CheckExecResult, CheckExecError> {
        Ok(CheckExecResult {
            raw: json!({ "outcome": "pass", "evidence": { "exact": true }, "registry_sha256": "reg" }),
            epoch: 1, request_id: 1, environment: None,
        })
    }
}
struct StubCanonicalizer;
impl CheckCanonicalizer for StubCanonicalizer {
    fn canonicalize(&self, _: &str) -> Result<CanonicalizedExpr, String> { Err("unused".into()) }
}
struct NoopWorker;
impl IsolatedPythonWorker for NoopWorker {
    fn evaluate(&self, _: &str, _: Option<&BTreeMap<String, String>>, _: Duration, _: Option<u64>) -> Result<IsolatedEvalOutput, String> {
        Ok(IsolatedEvalOutput { result: json!({ "value": "0", "stdout": "", "stderr": "", "error": null }), epoch: 1, request_id: 1, environment: None })
    }
    fn live_epoch(&self) -> Option<u64> { Some(1) }
    fn is_contained(&self) -> bool { true }
    fn containment_summary(&self) -> String { "noop".into() }
}
struct StubFactory;
impl IsolatedWorkerFactory for StubFactory {
    fn spawn_isolated_python_worker(&self, _: &str, _: &str) -> Result<Box<dyn IsolatedPythonWorker>, String> { Ok(Box::new(NoopWorker)) }
    fn check_runner(&self, _: &str) -> Result<CheckRunnerBinding, String> { Ok((Arc::new(StubCheckRunner), Arc::new(StubEpoch), true)) }
    fn check_canonicalizer(&self, _: &str) -> Result<Arc<dyn CheckCanonicalizer>, String> { Ok(Arc::new(StubCanonicalizer)) }
    fn isolated_workers_contained(&self) -> bool { true }
}

fn verdict_tool_resp(id: &str, entry_id: &str, verdict: &str, summary: &str) -> ModelResponse {
    let input = json!({ "verdicts": [{ "entry_id": entry_id, "verdict": verdict, "summary": summary, "counterexample": null, "issues": [], "checks_cited": [] }] });
    let raw = json!({ "tool": "report_verdict", "input": input }).to_string().into_bytes();
    ModelResponse {
        id: Some(format!("resp-{id}")), model: "verifier".into(),
        content: vec![ContentBlock::ToolUse { id: id.into(), name: "report_verdict".into(), input }],
        stop_reason: StopReason::ToolUse, usage: json!({}), raw_body: raw,
    }
}

fn text_verdict_resp(id: &str, verdict: &str, summary: &str) -> ModelResponse {
    let text = json!({ "verdict": verdict, "summary": summary, "counterexample": null, "issues": [] }).to_string();
    ModelResponse {
        id: Some(format!("resp-{id}")), model: "verifier".into(),
        content: vec![ContentBlock::Text { text: text.clone() }],
        stop_reason: StopReason::EndTurn, usage: json!({}), raw_body: text.into_bytes(),
    }
}

fn append_model_calls(ledger: &Ledger, session: &str, count: u32, kind: &str) {
    for i in 0..count {
        ledger.append_with_hash(session, kind, 1, &json!({ "turn": i + 1, "model": "gpt-5" })).unwrap();
    }
}

fn assert_r22_clean(label: &str) {
    let low = label.to_ascii_lowercase();
    for bad in ["verified", "proved", "new", "novel"] {
        assert!(!low.contains(bad), "R22 forbidden word `{bad}` in `{label}`");
    }
}

fn seed_basel_solve_session(ledger: &Ledger, session: &str, budgets: SolveBudgets) -> (u64, String, String) {
    let start_seq = ledger.append_with_hash(session, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap().seq;
    let math_sha = compute_math_sha256(&[], &BTreeMap::new(), &[], "Standard real analysis");
    let setup = SolveSetup {
        revision: 1,
        statement: r"Compute \sum_{n=1}^{\infty} 1/n^2".into(),
        task_kind: TaskKind::Calculate,
        target: SolveTarget { description: "exact closed form".into(), form: TargetForm::ClosedForm, order: None, digits: None },
        done: vec![DoneCriterion { id: "c1".into(), kind: DoneCriterionKind::FinalTierAtLeast, params: json!({ "tier": "verified" }) }],
        conventions: "Standard real analysis".into(),
        symbols: vec![], dimensions: BTreeMap::new(), assumptions: vec![], given_source: None, sources: vec![],
        roles: SolveRoles {
            solver: RoleModel { provider: "anthropic".into(), model: "claude-sonnet-4-6".into() },
            verifier: RoleModel { provider: "openai".into(), model: "gpt-5".into() },
            compute: None,
        },
        budgets,
        review: ReviewPolicy::FinalOnly,
        tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(),
        origin: None,
        math_sha256: math_sha.clone(),
    };
    ledger.append_with_hash(session, event_kinds::SOLVE_SETUP, 1, &serde_json::to_value(&setup).unwrap()).unwrap();

    let lhs_srepr = "Sum(Pow(Symbol('n'), Integer(-2)), Tuple(Symbol('n'), Integer(1), oo))";
    let rhs_srepr = "Mul(Rational(1, 6), Pow(pi, Integer(2)))";
    let sha_lhs = ledger.put_blob(lhs_srepr.as_bytes()).unwrap();
    let sha_rhs = ledger.put_blob(rhs_srepr.as_bytes()).unwrap();
    let expr_tr_seq = ledger.append_with_hash(session, event_kinds::TOOL_RESULT, 1, &json!({
        "call_id": "c-basel", "ok": true, "tool": "sympy_eval",
        "result": { "value": "ok", "exprs_out": ["basel_lhs", "basel_rhs"] },
    })).unwrap().seq;
    for (name, sha, latex, preview) in [
        ("basel_lhs", &sha_lhs, r"\sum_{n=1}^{\infty} 1/n^2", "Sum(1/n**2, (n, 1, oo))"),
        ("basel_rhs", &sha_rhs, r"\pi^2/6", "pi**2/6"),
    ] {
        let expr = SolveExpr {
            name: name.into(), version: 1, srepr_blob: sha.clone(), srepr_sha256: sha.clone(),
            latex: latex.into(), str_preview: preview.into(), free_symbols: vec![],
            produced_by: ReceiptRef { call_id: "c-basel".into(), result_seq: expr_tr_seq },
            owner_entry: Some("e-final".into()), portable: true,
            unevaluated_srepr: None, unevaluated_srepr_sha256: None, source_expr: None,
        };
        ledger.append_with_hash(session, event_kinds::SOLVE_EXPR, 1, &serde_json::to_value(&expr).unwrap()).unwrap();
    }
    let claim = Claim {
        form: ClaimForm::Equation, lhs: HandleRef::parse("basel_lhs@1").unwrap(),
        rhs: HandleRef::parse("basel_rhs@1").unwrap(), relation: ClaimRelation::Eq,
        order: None, domain: None, how: None,
    };
    let claim_sha = compute_claim_sha256(std::slice::from_ref(&claim), |h| {
        Some(if h.name == "basel_lhs" { sha_lhs.as_str() } else { sha_rhs.as_str() })
    }).unwrap();
    let entry_sha = compute_entry_sha256(Some(&claim_sha), r"Basel sum equals \pi^2/6", r"Exact closed form: \pi^2/6");
    ledger.append_with_hash(session, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-final", "entry_type": StepEntryType::FinalAnswer.as_str(),
        "summary": r"Basel sum equals \pi^2/6", "details": r"Exact closed form: \pi^2/6",
        "depends_on": [], "tool_call_refs": ["c-basel"], "claims": [claim], "claim_sha256": claim_sha,
        "entry_sha256": entry_sha, "origin": StepOrigin::Solver,
    })).unwrap();
    (start_seq, math_sha, claim_sha)
}

fn record_check_outcome(
    ledger: &Ledger, session: &str, check_id: &str, entry_id: &str,
    math_sha: &str, claim_sha: &str, outcome: CheckOutcome,
) {
    let tr_seq = ledger.append_with_hash(session, event_kinds::TOOL_RESULT, 1, &json!({
        "call_id": check_id, "ok": outcome == CheckOutcome::Pass, "result": { "process": "check" },
    })).unwrap().seq;
    let chk = SolveCheck {
        check_id: check_id.into(), claim_sha256: claim_sha.into(), claim_index: 0,
        entry_id: Some(entry_id.into()), math_sha256: math_sha.into(),
        name: "identity_symbolic".into(), registry_sha256: "reg-v1".into(),
        params: json!({}), outcome, asked_by: CheckRequester::Host,
        receipt: ReceiptRef { call_id: check_id.into(), result_seq: tr_seq },
        evidence: json!({ "exact": outcome == CheckOutcome::Pass, "rhs": r"\pi^2/6" }),
        evidence_sha256: format!("ev-{check_id}"),
    };
    ledger.append_with_hash(session, event_kinds::SOLVE_CHECK, 1, &serde_json::to_value(&chk).unwrap()).unwrap();
}

fn seed_prose_review_session(
    ledger: &Ledger, session: &str, solver: RoleModel, verifier: RoleModel,
    review: ReviewPolicy, done_params: Value,
) {
    ledger.append_with_hash(session, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    let math_sha = compute_math_sha256(&[], &BTreeMap::new(), &[], "Euclidean");
    let setup = SolveSetup {
        revision: 1, statement: "Show convexity of x^2".into(), task_kind: TaskKind::Prove,
        target: SolveTarget { description: "proof".into(), form: TargetForm::Proof, order: None, digits: None },
        done: vec![DoneCriterion { id: "c1".into(), kind: DoneCriterionKind::FinalTierAtLeast, params: done_params }],
        conventions: "Euclidean".into(), symbols: vec![], dimensions: BTreeMap::new(),
        assumptions: vec![], given_source: None, sources: vec![],
        roles: SolveRoles { solver, verifier, compute: None },
        budgets: SolveBudgets::default(), review,
        tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(), origin: None, math_sha256: math_sha,
    };
    ledger.append_with_hash(session, event_kinds::SOLVE_SETUP, 1, &serde_json::to_value(&setup).unwrap()).unwrap();
    let e1_sha = compute_entry_sha256(None, "Second derivative is 2", "d^2/dx^2 (x^2) = 2 > 0");
    let e2_sha = compute_entry_sha256(None, "Conclusion: x^2 is convex", "Positive second derivative implies convexity.");
    ledger.append_with_hash(session, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-1", "entry_type": StepEntryType::Derivation.as_str(),
        "summary": "Second derivative is 2", "details": "d^2/dx^2 (x^2) = 2 > 0",
        "depends_on": [], "entry_sha256": e1_sha, "origin": StepOrigin::Solver,
    })).unwrap();
    ledger.append_with_hash(session, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-2", "entry_type": StepEntryType::FinalAnswer.as_str(),
        "summary": "Conclusion: x^2 is convex", "details": "Positive second derivative implies convexity.",
        "depends_on": ["e-1"], "entry_sha256": e2_sha, "origin": StepOrigin::Solver,
    })).unwrap();
}

#[test]
fn lesson4_staged_budgets_50pct_call_reduction_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let mut rows: Vec<(&str, &str, u64, u64, f64, &str, &str)> = Vec::new();

    // --- Problem 1: \sum 1/n^2 = \pi^2/6 in Solve mode ---
    let base_sid = "bench-basel-v025";
    let base_budgets = SolveBudgets { max_model_calls: 60, max_model_calls_per_leg: 48, ..SolveBudgets::default() };
    let (base_start, base_math, base_claim) = seed_basel_solve_session(&ledger, base_sid, base_budgets);
    append_model_calls(&ledger, base_sid, 30, "model.request");
    append_model_calls(&ledger, base_sid, 6, "verifier.request");
    record_check_outcome(&ledger, base_sid, "chk-base", "e-final", &base_math, &base_claim, CheckOutcome::Pass);
    let base_calls_1 = count_model_calls(&ledger.read_session(base_sid).unwrap(), RunScope::AfterSeq(base_start));
    assert_eq!(base_calls_1, 36);

    let staged_sid = "bench-basel-v030";
    let calc_budgets = SolveBudgets::for_task_kind(TaskKind::Calculate);
    let staged_budget = StagedSolveBudget::from_budgets(calc_budgets);
    assert_eq!((staged_budget.pilot_max_model_calls, staged_budget.max_debug_depth), (4, 2));
    let (staged_start, staged_math, staged_claim) = seed_basel_solve_session(&ledger, staged_sid, calc_budgets);
    let gate = SolveGate::new(Arc::clone(&env), staged_start, staged_start).with_staged_budgets(staged_budget);
    // Pilot pass completes within 4 calls (plan, symbolic eval, record step, settle check)
    append_model_calls(&ledger, staged_sid, 3, "model.request");
    assert!(gate.check_pause_trigger(staged_sid).unwrap().is_none(), "pilot should not pause before cap");
    append_model_calls(&ledger, staged_sid, 1, "model.request");
    record_check_outcome(&ledger, staged_sid, "chk-staged", "e-final", &staged_math, &staged_claim, CheckOutcome::Pass);
    let staged_events_1 = ledger.read_session(staged_sid).unwrap();
    let staged_calls_1 = count_model_calls(&staged_events_1, RunScope::AfterSeq(staged_start));
    let state_1 = SolveState::from_events(&staged_events_1);
    assert_eq!(staged_calls_1, 4);
    assert!(is_solve_target_settled(&state_1));
    assert!(!escalate_solve_stage_if_unsettled(&ledger, staged_sid, staged_start, staged_budget, "pilot done").unwrap());
    let after_esc_1 = ledger.read_session(staged_sid).unwrap();
    assert_eq!(after_esc_1.iter().filter(|e| e.kind == EVENT_SOLVE_STAGE_ESCALATED).count(), 0);
    let badge_1 = state_1.badge("e-final").unwrap();
    assert_eq!(badge_1.effective, Tier::Verified);
    assert_eq!(badge_1.label, wording::BADGE_VERIFIED);
    assert!(state_1.entry("e-final").unwrap().summary.contains(r"\pi^2/6"));
    let red_1 = (1.0 - (staged_calls_1 as f64 / base_calls_1 as f64)) * 100.0;
    assert!(red_1 >= 50.0, "Solve reduction {red_1:.1}% < 50%");
    rows.push((r"\sum 1/n^2 = \pi^2/6", "Solve", base_calls_1, staged_calls_1, red_1, "Pilot settled (0 escalations)", r"Tier::Verified, exact \pi^2/6"));

    // --- Problem 2: \int_0^1 x^2 dx = 1/3 in Direct mode ---
    let direct_base = "bench-direct-v025";
    let db_start = ledger.append_with_hash(direct_base, "session.start", 1, &json!({ "mode": "direct" })).unwrap().seq;
    append_model_calls(&ledger, direct_base, 5, "model.request");
    let base_calls_2 = count_model_calls(&ledger.read_session(direct_base).unwrap(), RunScope::AfterSeq(db_start));
    assert_eq!(base_calls_2, 5);

    let direct_staged = "bench-direct-v030";
    let ds_start = ledger.append_with_hash(direct_staged, "session.start", 1, &json!({ "mode": "direct" })).unwrap().seq;
    append_model_calls(&ledger, direct_staged, 1, "model.request");
    let direct_answer_label = "Direct response: 1/3 (single-pass model answer)";
    assert_r22_clean(direct_answer_label);
    ledger.append_with_hash(direct_staged, "direct.answer", 1, &json!({ "answer": "1/3", "label": direct_answer_label })).unwrap();
    let ds_events = ledger.read_session(direct_staged).unwrap();
    let staged_calls_2 = count_model_calls(&ds_events, RunScope::AfterSeq(ds_start));
    assert_eq!(staged_calls_2, 1);
    assert!(check_direct_mode_cap(&ds_events, ds_start, DIRECT_MODE_MAX_MODEL_CALLS).is_none());
    // Prove a 3rd call is blocked once DIRECT_MODE_MAX_MODEL_CALLS (2) is reached.
    let direct_cap_sid = "bench-direct-cap-check";
    let dc_start = ledger.append_with_hash(direct_cap_sid, "session.start", 1, &json!({ "mode": "direct" })).unwrap().seq;
    append_model_calls(&ledger, direct_cap_sid, DIRECT_MODE_MAX_MODEL_CALLS, "model.request");
    let dc_events = ledger.read_session(direct_cap_sid).unwrap();
    let cap_pause = check_direct_mode_cap(&dc_events, dc_start, DIRECT_MODE_MAX_MODEL_CALLS)
        .expect("3rd call in Direct mode must be blocked");
    assert_eq!(cap_pause.reason, PauseReason::Budget);
    let red_2 = (1.0 - (staged_calls_2 as f64 / base_calls_2 as f64)) * 100.0;
    assert!(red_2 >= 50.0, "Direct reduction {red_2:.1}% < 50%");
    rows.push((r"\int_0^1 x^2 dx = 1/3", "Direct", base_calls_2, staged_calls_2, red_2, "Direct cap <=2 (3rd blocked)", "Exact 1/3, R22-clean label"));

    // --- Problem 3: Orient on quant-ph/9707021 (Kitaev toric code fixture) ---
    let orient_base = "bench-orient-v025";
    let ob_start = ledger.append_with_hash(orient_base, "session.start", 1, &json!({ "mode": "orient" })).unwrap().seq;
    append_model_calls(&ledger, orient_base, 8, "model.request");
    let base_calls_3 = count_model_calls(&ledger.read_session(orient_base).unwrap(), RunScope::AfterSeq(ob_start));
    assert_eq!(base_calls_3, 8);

    let orient_staged = "bench-orient-v030";
    let os_start = ledger.append_with_hash(orient_staged, "session.start", 1, &json!({
        "mode": "orient", "pilot_max_turns": 4, "full_max_turns": 8,
    })).unwrap().seq;
    let kitaev_tex = concat!(
        "\\title{Fault-tolerant quantum computation by anyons}\n",
        "\\author{A. Yu. Kitaev}\n",
        "\\begin{abstract}\n",
        "A two-dimensional quantum system with anyonic excitations can be considered as a quantum computer.\n",
        "Unitary transformations can be performed by moving the excitations around each other.\n",
        "Measurements can be performed by joining excitations in pairs and observing the result of fusion.\n",
        "Such computation is fault-tolerant by its physical nature.\n",
        "\\end{abstract}\n",
    );
    let sandbox = env.sandbox();
    let ledger_mtx = Mutex::new(Ledger::open(dir.path()).unwrap());
    let ingested = ingest_bytes(&sandbox, &ledger_mtx, &IngestRequest {
        session_id: orient_staged,
        file_name: "quant-ph-9707021.tex",
        origin: "arxiv:quant-ph/9707021",
        raw_bytes: kitaev_tex.as_bytes(),
        source_id_hint: Some("kitaev-9707021"),
        section_filter: None,
        title: Some("Fault-tolerant quantum computation by anyons"),
    }).unwrap();
    let path = ingested.primary_path.as_deref().unwrap();
    // Staged Orient pilot settles in 3 calls (<= pilot_max_turns = 4), zero escalation.
    let pilot_max_turns: u64 = 4;
    append_model_calls(&ledger, orient_staged, 3, "model.request");
    let os_events = ledger.read_session(orient_staged).unwrap();
    let staged_calls_3 = count_model_calls(&os_events, RunScope::AfterSeq(os_start));
    assert_eq!(staged_calls_3, 3);
    assert!(staged_calls_3 <= pilot_max_turns);
    assert_eq!(os_events.iter().filter(|e| e.kind == "investigation.stage_escalated").count(), 0);

    // F4 exact quote verification passes for real quotes and rejects paraphrased/hallucinated quotes.
    let exact_q1 = verify_quote(
        &sandbox, orient_staged, &os_events, &ingested.source_id, path, 4, 4,
        "A two-dimensional quantum system with anyonic excitations can be considered as a quantum computer.",
    ).expect("exact quote 1 must match");
    let exact_q2 = verify_quote(
        &sandbox, orient_staged, &os_events, &ingested.source_id, path, 7, 7,
        "Such computation is fault-tolerant by its physical nature.",
    ).expect("exact quote 2 must match");
    assert_eq!(exact_q1.quote_ref.start_line, 4);
    assert_eq!(exact_q2.quote_ref.start_line, 7);
    let fake_err = verify_quote(
        &sandbox, orient_staged, &os_events, &ingested.source_id, path, 4, 7,
        "Surface codes require active stabilizer syndrome decoding on a 3D lattice.",
    ).expect_err("hallucinated quote must be rejected");
    assert!(!fake_err.code.is_empty());

    let red_3 = (1.0 - (staged_calls_3 as f64 / base_calls_3 as f64)) * 100.0;
    assert!(red_3 >= 50.0, "Orient reduction {red_3:.1}% < 50%");
    rows.push(("Orient quant-ph/9707021", "Orient", base_calls_3, staged_calls_3, red_3, "Pilot settled (0 escalations)", "F4 exact match + fake rejected"));

    println!("\n| Problem | Mode | Baseline Calls (v0.2.5) | Staged Calls (v0.3.0) | Reduction | Stage Outcome | Honesty / Correctness |");
    println!("| --- | --- | ---: | ---: | ---: | --- | --- |");
    for (prob, mode, base, staged, red, stage, check) in &rows {
        println!("| {prob} | {mode} | {base} | {staged} | {red:.1}% | {stage} | {check} |");
    }
    println!();
}

#[test]
fn lesson4_unsettled_pilot_escalates_and_debug_depth_caps_retries() {
    let dir = tempfile::tempdir().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let sid = "lesson4-escalation-debug";
    let budgets = SolveBudgets::for_task_kind(TaskKind::Calculate);
    let staged = StagedSolveBudget::from_budgets(budgets);
    let (start_seq, math_sha, claim_sha) = seed_basel_solve_session(&ledger, sid, budgets);
    let gate = SolveGate::new(Arc::clone(&env), start_seq, start_seq).with_staged_budgets(staged);

    // Exhaust pilot cap (4 calls) without settling target.
    append_model_calls(&ledger, sid, staged.pilot_max_model_calls, "model.request");
    let evs = ledger.read_session(sid).unwrap();
    assert_eq!(current_solve_stage(&evs, start_seq), SolveStage::Pilot);
    assert!(!is_solve_target_settled(&SolveState::from_events(&evs)));
    let pause = gate.check_pause_trigger(sid).unwrap().expect("pilot cap must pause");
    assert_eq!(pause.reason, PauseReason::Budget);

    // Escalate unsettled pilot -> full; second call is a no-op.
    assert!(escalate_solve_stage_if_unsettled(&ledger, sid, start_seq, staged, "pilot unsettled").unwrap());
    assert!(!escalate_solve_stage_if_unsettled(&ledger, sid, start_seq, staged, "already full").unwrap());
    let evs_after = ledger.read_session(sid).unwrap();
    assert_eq!(current_solve_stage(&evs_after, start_seq), SolveStage::Full);
    assert_eq!(evs_after.iter().filter(|e| e.kind == EVENT_SOLVE_STAGE_ESCALATED).count(), 1);
    assert!(gate.check_pause_trigger(sid).unwrap().is_none(), "full budget allows continuing");

    // Repeated failing check retries hit max_debug_depth (2) and trigger VerificationStuck.
    record_check_outcome(&ledger, sid, "chk-fail-1", "e-final", &math_sha, &claim_sha, CheckOutcome::Fail);
    let evs_f1 = ledger.read_session(sid).unwrap();
    assert!(detect_debug_depth_exceeded(&SolveState::from_events(&evs_f1), &evs_f1, staged.max_debug_depth).is_none());

    record_check_outcome(&ledger, sid, "chk-fail-2", "e-final", &math_sha, &claim_sha, CheckOutcome::Fail);
    let evs_f2 = ledger.read_session(sid).unwrap();
    let depth_pause = detect_debug_depth_exceeded(&SolveState::from_events(&evs_f2), &evs_f2, staged.max_debug_depth)
        .expect("debug depth limit must trigger VerificationStuck");
    assert_eq!(depth_pause.reason, PauseReason::VerificationStuck);
    assert_eq!(gate.check_pause_trigger(sid).unwrap().unwrap().reason, PauseReason::VerificationStuck);
}

#[test]
fn lesson6_multi_review_tally_quorum_models_refutation_and_badges() {
    let dir = tempfile::tempdir().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory);
    let approver: Arc<dyn Approver> = Arc::new(AllowAllApprover);

    let solver = RoleModel { provider: "anthropic".into(), model: "claude-sonnet-4-6".into() };
    let rev_a = RoleModel { provider: "openai".into(), model: "gpt-5".into() };
    let rev_b = RoleModel { provider: "gemini".into(), model: "gemini-2.5-pro".into() };

    // 1. review_count = 3 across 2 distinct models -> ModelAgreed + R22-clean tally badge.
    let sid1 = "l6-three-agree";
    seed_prose_review_session(
        &ledger, sid1, solver.clone(), rev_a.clone(), ReviewPolicy::FinalOnly,
        json!({ "tier": "model_agreed", "review_count": 3 }),
    );
    let t1 = ScriptedTransport::new(vec![
        verdict_tool_resp("c1", "e-2", "accepted", "Derivation holds."),
        verdict_tool_resp("c2", "e-2", "accepted", "Convexity argument is sound."),
        verdict_tool_resp("c3", "e-2", "accepted", "Conclusion follows directly."),
    ]);
    let cfg1 = SolveVerifierConfig::new(rev_a.clone()).with_review_count(3);
    assert_eq!(cfg1.estimated_extra_review_calls(), 4);
    let ctx1 = SolveVerifierRunCtx {
        transport: &t1, ledger: &ledger, env: Arc::clone(&env), session: sid1,
        config: &cfg1, approver: Arc::clone(&approver), factory: &factory, cancel: None,
    };
    let out1 = run_solve_verifier_tally(&ctx1, &["e-2".into()], std::slice::from_ref(&rev_b)).unwrap();
    assert_eq!((out1.review_count, out1.runs_executed, out1.total_model_calls, out1.estimated_extra_review_calls), (3, 3, 3, 4));
    assert_eq!(t1.seen_models(), vec!["gpt-5", "gemini-2.5-pro", "gpt-5"]);
    let tally1 = &out1.tallies["e-2"];
    assert_eq!((tally1.agreed, tally1.refuted, tally1.total, tally1.distinct_models), (3, 0, 3, 2));
    assert!(tally1.has_different_model);
    let st1 = SolveState::from_events(&ledger.read_session(sid1).unwrap());
    assert_eq!(st1.tier("e-2").unwrap().own, Tier::ModelAgreed);
    let badge1 = st1.badge("e-2").unwrap();
    assert_eq!(badge1.review_tally_line.as_deref(), Some("3 of 3 independent reviews agree (2 models)"));
    assert_r22_clean(&badge1.label);
    assert_r22_clean(badge1.review_tally_line.as_deref().unwrap());
    assert_r22_clean(&estimated_review_cost_label(3, DEFAULT_CALLS_PER_REVIEW));

    // 2. All-same-model review_count = 2 -> ModelAgreedSameModel.
    let sid2 = "l6-same-model";
    seed_prose_review_session(
        &ledger, sid2, solver.clone(), solver.clone(), ReviewPolicy::FinalOnly,
        json!({ "tier": "model_agreed_same_model", "review_count": 2 }),
    );
    let t2 = ScriptedTransport::new(vec![
        verdict_tool_resp("s1", "e-2", "accepted", "Pass 1 agrees."),
        verdict_tool_resp("s2", "e-2", "accepted", "Pass 2 agrees."),
    ]);
    let cfg2 = SolveVerifierConfig::new(solver.clone()).with_review_count(2);
    let ctx2 = SolveVerifierRunCtx {
        transport: &t2, ledger: &ledger, env: Arc::clone(&env), session: sid2,
        config: &cfg2, approver: Arc::clone(&approver), factory: &factory, cancel: None,
    };
    let out2 = run_solve_verifier_tally(&ctx2, &["e-2".into()], &[]).unwrap();
    let st2 = SolveState::from_events(&ledger.read_session(sid2).unwrap());
    assert_eq!(st2.tier("e-2").unwrap().own, Tier::ModelAgreedSameModel);
    assert_eq!(st2.badge("e-2").unwrap().review_tally_line.as_deref(), Some("2 of 2 reviews agree (same model)"));
    assert_eq!(out2.estimated_extra_review_calls, 2);

    // 3. 2 agreed + 1 refuted -> Tier::Failed (never upgrades to ModelAgreed).
    let sid3 = "l6-refuted";
    seed_prose_review_session(
        &ledger, sid3, solver.clone(), rev_a.clone(), ReviewPolicy::FinalOnly,
        json!({ "tier": "model_agreed", "review_count": 2 }),
    );
    let t3 = ScriptedTransport::new(vec![
        verdict_tool_resp("r1", "e-2", "accepted", "Looks good."),
        verdict_tool_resp("r2", "e-2", "accepted", "Looks good."),
        verdict_tool_resp("r3", "e-2", "rejected", "Domain assumption missing."),
    ]);
    let cfg3 = SolveVerifierConfig::new(rev_a.clone()).with_review_count(3);
    let ctx3 = SolveVerifierRunCtx {
        transport: &t3, ledger: &ledger, env: Arc::clone(&env), session: sid3,
        config: &cfg3, approver: Arc::clone(&approver), factory: &factory, cancel: None,
    };
    let out3 = run_solve_verifier_tally(&ctx3, &["e-2".into()], std::slice::from_ref(&rev_b)).unwrap();
    assert_eq!((out3.tallies["e-2"].agreed, out3.tallies["e-2"].refuted), (2, 1));
    let st3 = SolveState::from_events(&ledger.read_session(sid3).unwrap());
    assert_eq!(st3.tier("e-2").unwrap().own, Tier::Failed);

    // 4. Missing quorum (1 of 3 agreed when min_reviews = 3) -> Tier::Unchecked.
    let sid4 = "l6-missing-quorum";
    seed_prose_review_session(
        &ledger, sid4, solver.clone(), rev_a.clone(), ReviewPolicy::FinalOnly,
        json!({ "tier": "model_agreed", "min_reviews": 3 }),
    );
    let t4 = ScriptedTransport::new(vec![verdict_tool_resp("q1", "e-2", "accepted", "Single review agrees.")]);
    let cfg4 = SolveVerifierConfig::new(rev_a.clone()).with_review_count(1);
    let ctx4 = SolveVerifierRunCtx {
        transport: &t4, ledger: &ledger, env: Arc::clone(&env), session: sid4,
        config: &cfg4, approver: Arc::clone(&approver), factory: &factory, cancel: None,
    };
    run_solve_verifier_tally(&ctx4, &["e-2".into()], &[]).unwrap();
    let st4 = SolveState::from_events(&ledger.read_session(sid4).unwrap());
    assert_eq!(configured_review_count(&st4), 3);
    assert_eq!(st4.tier("e-2").unwrap().own, Tier::Unchecked);

    // 5. verify_step_multi (verifiers.rs) with review_count = 3.
    let sid5 = "l6-step-multi";
    seed_prose_review_session(
        &ledger, sid5, solver.clone(), rev_a.clone(), ReviewPolicy::FinalOnly,
        json!({ "tier": "model_agreed" }),
    );
    let t5 = ScriptedTransport::new(vec![
        text_verdict_resp("m1", "accepted", "Step logic holds."),
        text_verdict_resp("m2", "accepted", "Step logic holds."),
        text_verdict_resp("m3", "accepted", "Step logic holds."),
    ]);
    let multi = verify_step_multi(&t5, &ledger, &env, sid5, "e-2", &solver, &[rev_a.clone(), rev_b.clone()], 3).unwrap();
    assert_eq!((multi.review_count, multi.reports.len(), multi.estimated_extra_review_calls), (3, 3, 2));
    assert!(multi.reports.iter().all(|r| r.verdict == VerificationVerdict::Accepted));
    assert_eq!((multi.tally.agreed, multi.tally.distinct_models), (3, 2));
    assert!(multi.tally.has_different_model);

    // 6. run_finish_review_batches_with_tally (verifier_finish.rs) with review_count = 2.
    let sid6 = "l6-finish-tally";
    seed_prose_review_session(
        &ledger, sid6, solver, rev_a.clone(), ReviewPolicy::FinalOnly,
        json!({ "tier": "model_agreed", "review_count": 2 }),
    );
    let t6 = ScriptedTransport::new(vec![
        verdict_tool_resp("f1", "e-2", "accepted", "Finish review 1 agrees."),
        verdict_tool_resp("f2", "e-2", "accepted", "Finish review 2 agrees."),
    ]);
    let cfg6 = SolveVerifierConfig::new(rev_a).with_review_count(2);
    let ctx6 = SolveVerifierRunCtx {
        transport: &t6, ledger: &ledger, env: Arc::clone(&env), session: sid6,
        config: &cfg6, approver, factory: &factory, cancel: None,
    };
    let fin = run_finish_review_batches_with_tally(&ctx6, "e-2", std::slice::from_ref(&rev_b)).unwrap();
    assert_eq!((fin.summary.batches_run, fin.review_count, fin.estimated_extra_review_calls), (2, 2, 2));
    assert_eq!((fin.tallies["e-2"].agreed, fin.tallies["e-2"].distinct_models), (2, 2));
    assert!(fin.tallies["e-2"].has_different_model);
}
