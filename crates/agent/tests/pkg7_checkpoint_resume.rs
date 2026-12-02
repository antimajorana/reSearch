//! Pkg7 integration tests for Commit 2 (Lesson 3: Budget Cap = Pause + Durable Checkpoints +
//! Resume from Open Leaves).

use agent::resume_brief::build_resume_brief;
use agent::{
    resume_solve_loop, run_autonomous_research_loop, run_solve_loop, AgentConfig, AutonomousConfig,
    AutonomousRoles, ContentBlock, ModelRequest, ModelResponse, NoopSink, PreparedRequest,
    ProviderKind, SessionOutcome, SolveLoopConfig, StopReason, StreamObserver, Transport,
    TransportError, TransportErrorKind, TransportInfo, DEFAULT_MAX_TOKENS,
};
use ledger::Ledger;
use research_tools::investigation_markers::{
    EVENT_INVESTIGATION_READING, EVENT_INVESTIGATION_SKELETON, MARKER_TASK_REQUESTED,
};
use research_tools::map_defs::{register_map_tools, READ_MAP_NODE, RECORD_MAP_READING};
use research_tools::paper_key::PaperKey;
use research_tools::skeleton::{build_tex_skeleton_from_ingested, SkNodeKind};
use research_tools::solve_checkpoint::{BlockedStepSummary, StepNodeState};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_defs::STEP_RECORD;
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::solve_gates::{solve_check_host_v1, solve_gate_chain, SolveGate};
use research_tools::solve_model::{compute_math_sha256, event_kinds, SolveDoneStatus};
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::{
    register_profile, solve_v1, ProfileHostTools, MARKER_INVESTIGATION_STARTED, PROFILE_SOLVE_V1,
};
use research_tools::{ingest_bytes, research_policy, IngestRequest, ResearchEnv};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tools::{
    ApprovalReply, ApprovalRequest, Approver, CallCtx, CallOutcome, Registry, Router, ToolHandler,
    WorkerEpoch,
};

struct ApproveAll;
impl Approver for ApproveAll {
    fn decide(&self, req: &ApprovalRequest) -> ApprovalReply {
        ApprovalReply { approved: true, digest: req.digest.clone(), by: "pkg7-test".into() }
    }
}

struct StubEpoch(AtomicU64);
impl WorkerEpoch for StubEpoch {
    fn live_epoch(&self) -> Option<u64> { Some(self.0.load(Ordering::Acquire)) }
    fn is_contained(&self) -> bool { true }
}

struct StubCanonicalizer;
impl CheckCanonicalizer for StubCanonicalizer {
    fn canonicalize(&self, raw_srepr: &str) -> Result<CanonicalizedExpr, String> {
        Ok(CanonicalizedExpr {
            portable: true, srepr: raw_srepr.into(),
            srepr_sha256: ledger::sha256_hex(raw_srepr.as_bytes()),
            latex: raw_srepr.into(), str_preview: raw_srepr.into(),
            free_symbols: Vec::new(), error: None, rejected_constructor: None,
        })
    }
}

struct ExactPassCheckRunner;
impl CheckProcessRunner for ExactPassCheckRunner {
    fn run_check(
        &self, _name: &str, _handles: &BTreeMap<String, String>, _params: &Value,
        _timeout: Duration, _required_epoch: Option<u64>,
    ) -> Result<CheckExecResult, CheckExecError> {
        Ok(CheckExecResult {
            raw: json!({
                "outcome": "pass",
                "evidence": { "residual": "0", "guard_points": 5 },
                "registry_sha256": "pkg7-reg-sha"
            }),
            epoch: 1, request_id: 1, environment: None,
        })
    }
}

struct QueueTransport {
    provider: &'static str,
    seen: Mutex<Vec<ModelRequest>>,
    replies: Mutex<VecDeque<ModelResponse>>,
}

impl QueueTransport {
    fn new(provider: &'static str, replies: Vec<ModelResponse>) -> Self {
        Self { provider, seen: Mutex::new(Vec::new()), replies: Mutex::new(replies.into()) }
    }
    fn seen_requests(&self) -> Vec<ModelRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for QueueTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo {
            provider: self.provider,
            endpoint: "http://127.0.0.1:0/v1/messages".into(),
            api_key_env: "MOCK_KEY".into(),
        }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        self.seen.lock().unwrap().push(req.clone());
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared(&self, _req: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        self.replies.lock().unwrap().pop_front().ok_or_else(|| TransportError {
            kind: TransportErrorKind::HttpStatus, status: None,
            message: "queue transport exhausted".into(), raw_body: None,
        })
    }
    fn send_prepared_streaming(
        &self, req: &PreparedRequest, _observer: &mut dyn StreamObserver,
    ) -> Result<ModelResponse, TransportError> {
        self.send_prepared(req)
    }
}

fn reply_blocks(id: &str, stop_reason: StopReason, content: Vec<ContentBlock>) -> ModelResponse {
    ModelResponse {
        id: Some(id.into()), model: "claude-sonnet-4-5".into(), stop_reason, content,
        usage: json!({ "input_tokens": 100, "output_tokens": 40 }), raw_body: b"{}".to_vec(),
    }
}

fn tool_call(id: &str, name: &str, input: Value) -> ContentBlock {
    ContentBlock::ToolUse { id: id.into(), name: name.into(), input }
}

const SAMPLE_TEX: &[u8] = br#"\documentclass{article}
\newtheorem{lemma}{Lemma}[section]
\newtheorem{theorem}[lemma]{Theorem}
\begin{document}
\begin{abstract}
We establish an energy decay estimate for damped linear waves on bounded domains.
\end{abstract}
\section{Framework}\label{sec:fw}
\begin{lemma}[Coercivity]\label{lem:coer}
For every smooth displacement $u$, the quadratic energy satisfies $E(u) \ge c \|u\|^2$.
\end{lemma}
\begin{theorem}[Exponential Decay]\label{thm:decay}
Under Lemma~\ref{lem:coer}, every solution satisfies $E(u(t)) \le C e^{-\gamma t} E(u(0))$.
\end{theorem}
\begin{proof}
Differentiating the energy along trajectories and applying Lemma~\ref{lem:coer} gives exponential decay.
\end{proof}
\end{document}
"#;

#[test]
fn capped_investigate_orient_done_true_saves_every_returned_item() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let env = Arc::new(ResearchEnv::new(&data));
    let sid = "s-pkg7-orient-cap";

    let ledger_mtx = Mutex::new(Ledger::open(&data).unwrap());
    ledger_mtx.lock().unwrap().append_with_hash(sid, MARKER_INVESTIGATION_STARTED, 1, &json!({})).unwrap();
    let ing = ingest_bytes(
        &env.sandbox(),
        &ledger_mtx,
        &IngestRequest {
            session_id: sid, file_name: "decay.tex",
            origin: "https://arxiv.org/e-print/2405.00042v1", raw_bytes: SAMPLE_TEX,
            source_id_hint: None, section_filter: None, title: Some("Energy decay"),
        },
    )
    .unwrap();
    let primary_path = ing.primary_path.clone().unwrap();
    let receipt = ledger_mtx.lock().unwrap().read_session(sid).unwrap().into_iter()
        .find(|e| e.kind == "source.ingested").unwrap();
    let (sk_out, _) = build_tex_skeleton_from_ingested(
        &env.sandbox(), sid, &receipt, PaperKey::from_arxiv("2405.00042").unwrap(), Some("v1".into()),
    )
    .unwrap();
    let sk_blob = ledger_mtx.lock().unwrap().put_blob(&serde_json::to_vec(&sk_out.skeleton).unwrap()).unwrap();
    ledger_mtx.lock().unwrap()
        .append_with_hash(sid, "investigation.paper", 1, &json!({ "source_id": ing.source_id }))
        .unwrap();
    let skel_ev = ledger_mtx.lock().unwrap().append_with_hash(
        sid, EVENT_INVESTIGATION_SKELETON, 1,
        &json!({
            "source_id": ing.source_id, "source_seq": ing.event_seq,
            "builder": "tex-1", "paper_key": "arxiv:2405.00042", "blob": sk_blob,
        }),
    ).unwrap();
    let req_ev = ledger_mtx.lock().unwrap().append_with_hash(
        sid, MARKER_TASK_REQUESTED, 1,
        &json!({ "task": "orient", "tags": [], "source_id": ing.source_id, "skeleton_seq": skel_ev.seq }),
    ).unwrap();
    drop(ledger_mtx);

    let lem = sk_out.skeleton.nodes.iter().find(|n| n.kind == SkNodeKind::Lemma).unwrap();
    let (lem_tag, lem_span) = (lem.tag.as_deref().unwrap(), &lem.spans[0]);
    let thm = sk_out.skeleton.nodes.iter().find(|n| n.kind == SkNodeKind::Theorem).unwrap();
    let (thm_tag, thm_span) = (thm.tag.as_deref().unwrap(), &thm.spans[0]);

    let mut reg = Registry::new();
    register_map_tools(&mut reg, Arc::clone(&env));
    let router = Router::new(reg, research_policy(), Ledger::open(&data).unwrap(), sid, Arc::new(ApproveAll));
    let ledger = Ledger::open(&data).unwrap();

    let transport = QueueTransport::new(
        ProviderKind::Anthropic.wire_id(),
        vec![
            reply_blocks("orient-1", StopReason::ToolUse, vec![
                tool_call("tu_r1", READ_MAP_NODE, json!({ "source_id": ing.source_id, "node": lem_tag })),
                tool_call("tu_r2", READ_MAP_NODE, json!({ "source_id": ing.source_id, "node": thm_tag })),
            ]),
            reply_blocks("orient-2", StopReason::ToolUse, vec![tool_call(
                "tu_rec", RECORD_MAP_READING,
                json!({
                    "request_seq": req_ev.seq, "source_id": ing.source_id,
                    "items": [
                        {
                            "tag": lem_tag, "role": "supporting",
                            "gist": "Coercivity lower bound on quadratic wave energy.",
                            "anchors": [{
                                "source_id": ing.source_id, "path": primary_path,
                                "start_line": lem_span.start_line, "end_line": lem_span.end_line,
                                "quote": "the quadratic energy satisfies $E(u) \\ge c \\|u\\|^2$"
                            }]
                        },
                        {
                            "tag": thm_tag, "role": "main_result",
                            "gist": "Exponential energy decay follows from coercivity.",
                            "anchors": [{
                                "source_id": ing.source_id, "path": primary_path,
                                "start_line": thm_span.start_line, "end_line": thm_span.end_line,
                                "quote": "every solution satisfies $E(u(t)) \\le C e^{-\\gamma t} E(u(0))$"
                            }]
                        }
                    ],
                    "edges": [], "limitations": [], "done": true
                }),
            )]),
        ],
    );

    let cfg = AgentConfig {
        prompt: "Orient the paper and record findings.".into(),
        model_requested: "claude-sonnet-4-5".into(), model: "claude-sonnet-4-5".into(),
        system_prompt: "Orient the paper.".into(), max_turns: 2, max_tokens: DEFAULT_MAX_TOKENS,
        containment: "test".into(), contained: false, reasoning_effort: None,
    };
    let auto_cfg = AutonomousConfig {
        final_turn_tools: vec![RECORD_MAP_READING.into(), "record_context_cards".into()],
        ..Default::default()
    };
    let out = run_autonomous_research_loop(
        &transport, &AutonomousRoles::default(), &router, &ledger, &env, &cfg, &auto_cfg, None, &mut NoopSink,
    ).unwrap();
    assert!(matches!(out, SessionOutcome::Aborted { turns: 2, .. }), "unexpected outcome: {out:?}");

    let events = ledger.read_session(sid).unwrap();
    let reading_ev = events.iter().find(|e| e.kind == EVENT_INVESTIGATION_READING)
        .expect("investigation.reading must be saved on final capped turn");
    assert_eq!(reading_ev.payload["done"], json!(true));
    let items = reading_ev.payload["items"].as_array().expect("items array");
    assert_eq!(items.len(), 2, "every returned reading item must be saved: {items:?}");
    let saved_tags: Vec<&str> = items.iter().filter_map(|i| i["tag"].as_str()).collect();
    assert!(saved_tags.contains(&lem_tag) && saved_tags.contains(&thm_tag));
    assert!(reading_ev.payload["rejected"]["items"].as_array().unwrap().is_empty());
    assert!(reading_ev.payload["rejected"]["edges"].as_array().unwrap().is_empty());
    ledger.verify_session(sid).unwrap();
}

fn seed_solve_session_with_handles(ledger: &Ledger, sid: &str, per_leg: u32, total_calls: u32) {
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({ "origin": "new" })).unwrap();
    let msha = compute_math_sha256(&[], &Default::default(), &[], "");
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &json!({
        "revision": 1, "statement": "Establish the exact identity 1 + 1 = 2 and derive the final answer.",
        "task_kind": "calculate", "target": { "description": "Exact closed form 2", "form": "closed_form" },
        "done": [{ "id": "no_flags", "kind": "no_open_flags", "params": {} }],
        "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
        "roles": {
            "solver": { "provider": "anthropic", "model": "claude-sonnet-4-5" },
            "verifier": { "provider": "openai", "model": "gpt-4.1" }
        },
        "budgets": {
            "max_model_calls": total_calls, "max_wall_minutes": 30,
            "max_model_calls_per_leg": per_leg, "max_review_loops": 6, "max_gate_bounces": 3
        },
        "review": "off", "tool_profile": PROFILE_SOLVE_V1, "math_sha256": msha
    })).unwrap();
    ledger.append_with_hash(sid, event_kinds::TOOL_REQUEST, 1, &json!({
        "call_id": "c-sym-1", "tool": "sympy_eval", "caller": "solver:solve"
    })).unwrap();
    let tr = ledger.append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({
        "call_id": "c-sym-1", "tool": "sympy_eval", "ok": true,
        "result": { "inline": "{\"value\":\"2\",\"error\":null}" }
    })).unwrap();
    for (name, srepr, preview) in [
        ("lhs_expr", "Add(Integer(1), Integer(1))", "1 + 1"),
        ("rhs_expr", "Integer(2)", "2"),
    ] {
        let blob = ledger.put_blob(srepr.as_bytes()).unwrap();
        ledger.append_with_hash(sid, event_kinds::SOLVE_EXPR, 1, &json!({
            "name": name, "version": 1, "srepr_blob": blob,
            "srepr_sha256": ledger::sha256_hex(srepr.as_bytes()),
            "latex": preview, "str_preview": preview, "free_symbols": [],
            "produced_by": { "call_id": "c-sym-1", "result_seq": tr.seq },
            "owner_entry": Value::Null, "portable": true
        })).unwrap();
    }
}

fn build_solve_router(dir: &std::path::Path, sid: &str) -> (Arc<ResearchEnv>, Router, Arc<SolveGate>) {
    let env = Arc::new(ResearchEnv::new(dir));
    let epoch = Arc::new(StubEpoch(AtomicU64::new(1)));
    let sympy: Arc<dyn ToolHandler> =
        Arc::new(|_: &CallCtx<'_>, _: &Value| Ok(json!({ "ok": true, "value": "2", "error": null })));
    let runner: Arc<dyn CheckProcessRunner> = Arc::new(ExactPassCheckRunner);
    let host = ProfileHostTools::new(epoch.clone(), sympy)
        .with_solve_check(solve_check_host_v1(epoch, Arc::clone(&env), Arc::clone(&runner)));
    let mut reg = Registry::new();
    let policy = register_profile(&solve_v1(), &mut reg, Arc::clone(&env), host).unwrap();
    let ledger = Ledger::open(dir).unwrap();
    let seq0 = ledger.read_session(sid).unwrap().last().map_or(0, |e| e.seq);
    let (gate, chain) = solve_gate_chain(Arc::clone(&env), runner, seq0, seq0);
    let router = Router::new(reg, policy, ledger, sid, Arc::new(ApproveAll))
        .with_tool_profile(PROFILE_SOLVE_V1).with_gate(chain);
    (env, router, gate)
}

fn make_solve_cfg<'a>(env: Arc<ResearchEnv>, gate: Arc<SolveGate>, prompt: &str) -> SolveLoopConfig<'a> {
    SolveLoopConfig {
        model_requested: "claude-sonnet-4-5".into(), model: "claude-sonnet-4-5".into(),
        max_tokens: 4096, reasoning_effort: None, containment: "test".into(), contained: true,
        prompt: prompt.into(), run_id: Some("run-pkg7".into()), context_window_chars: 400_000,
        brief_budget_chars: 16_000, extra_prompt_sections: Vec::new(), env, solve_gate: Some(gate),
        canonicalizer: Some(&StubCanonicalizer), worker_runtime: None, hooks: None, human: None, cancel: None,
    }
}

#[test]
fn capped_solve_writes_checkpoint_preserves_steps_and_continue_resumes_from_open_leaves() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-pkg7-legcap";
    seed_solve_session_with_handles(&ledger, sid, 1, 4);
    let (env, router, gate) = build_solve_router(tmp.path(), sid);

    // Leg 1, Turn 1 (hits leg_cap = 1): records proved e-1 and open leaf e-2 in the same response.
    let tr_leg1 = QueueTransport::new(ProviderKind::Anthropic.wire_id(), vec![
        reply_blocks("leg1-t1", StopReason::ToolUse, vec![
            tool_call("s1", STEP_RECORD, json!({
                "entry_type": "symbolic_computation", "summary": "Establish 1 + 1 = 2 symbolically",
                "details": "Computed lhs_expr and rhs_expr.", "depends_on": [], "tool_call_refs": ["c-sym-1"],
                "claims": [{ "form": "equation", "lhs": "lhs_expr@1", "relation": "eq", "rhs": "rhs_expr@1" }]
            })),
            tool_call("s2", STEP_RECORD, json!({
                "entry_type": "derivation", "summary": "Connect identity to target formulation",
                "details": "Intermediate prose step awaiting final answer.", "depends_on": ["e-1"]
            })),
        ]),
    ]);
    let out1 = run_solve_loop(
        &tr_leg1, &router, &ledger, &make_solve_cfg(Arc::clone(&env), Arc::clone(&gate), "Solve 1 + 1."), &mut NoopSink,
    ).unwrap();
    assert_eq!(out1, SessionOutcome::Paused { turns: 1, reason: "leg_cap".into() });

    let evs1 = ledger.read_session(sid).unwrap();
    assert!(!evs1.iter().any(|e| e.kind == "session.abort"));
    assert_eq!(evs1.last().unwrap().kind, event_kinds::SOLVE_PAUSED);
    let st1 = SolveState::from_events(&evs1);
    assert_eq!(st1.node_state("e-1"), Some(&StepNodeState::Proved));
    assert_eq!(st1.node_state("e-2"), Some(&StepNodeState::Open));

    let cp_ev = evs1.iter().rev().find(|e| e.kind == event_kinds::SOLVE_CHECKPOINT)
        .expect("durable solve.checkpoint must be emitted on pause");
    assert_eq!(cp_ev.payload["proved_step_ids"], json!(["e-1"]));
    assert_eq!(cp_ev.payload["open_leaf_step_ids"], json!(["e-2"]));
    assert_eq!(cp_ev.payload["frontier_step_ids"], json!(["e-2"]));
    assert_eq!(cp_ev.payload["node_states"]["e-1"]["state"], "proved");
    assert_eq!(cp_ev.payload["node_states"]["e-2"]["state"], "open");

    // Leg 2: resume_solve_loop surfaces Checkpoint Frontier and finishes cleanly without repeating e-1.
    let tr_leg2 = QueueTransport::new(ProviderKind::Anthropic.wire_id(), vec![
        reply_blocks("leg2-t2", StopReason::ToolUse, vec![
            tool_call("s3", STEP_RECORD, json!({
                "entry_type": "final_answer", "summary": "Final closed form equals 2",
                "details": "Concludes from e-2.", "depends_on": ["e-2"]
            })),
            tool_call("s4", "solve_finish", json!({
                "outcome": "finished", "final_entry_id": "e-3", "summary_markdown": "The exact result is $2$."
            })),
        ]),
    ]);
    let out2 = resume_solve_loop(
        &tr_leg2, &router, &ledger, &make_solve_cfg(Arc::clone(&env), Arc::clone(&gate), ""), &mut NoopSink,
    ).unwrap();
    assert_eq!(out2, SessionOutcome::Completed { turns: 1, stop_reason: "solve_finish".into() });

    let leg2_reqs = tr_leg2.seen_requests();
    assert_eq!(leg2_reqs.len(), 1);
    let ContentBlock::Text { text: brief_text } = &leg2_reqs[0].messages[0].content[0] else {
        panic!("expected text resume brief");
    };
    assert!(brief_text.contains("## Checkpoint Frontier"), "missing frontier section:\n{brief_text}");
    assert!(brief_text.contains("Proved / completed steps (do NOT repeat): e-1"));
    assert!(brief_text.contains("Open leaf steps (resume from here):"));
    assert!(brief_text.contains("- e-2 (derivation): Connect identity to target formulation"));

    let evs2 = ledger.read_session(sid).unwrap();
    let st2 = SolveState::from_events(&evs2);
    assert_eq!(st2.entries.len(), 3, "e-1 must not be repeated on Leg 2");
    let done = st2.done.as_ref().expect("solve.done must be persisted on Leg 2");
    assert_eq!(done.final_entry_id, "e-3");
    assert_eq!(done.status, SolveDoneStatus::Finished);
    ledger.verify_session(sid).unwrap();

    // Sub-case: total Budget cap = 1 on Turn 1 calling step_record + solve_finish completes cleanly.
    let sid_b = "s-pkg7-budget-final";
    seed_solve_session_with_handles(&ledger, sid_b, 1, 1);
    let (env_b, router_b, gate_b) = build_solve_router(tmp.path(), sid_b);
    let tr_b = QueueTransport::new(ProviderKind::Anthropic.wire_id(), vec![
        reply_blocks("b-t1", StopReason::ToolUse, vec![
            tool_call("b1", STEP_RECORD, json!({
                "entry_type": "symbolic_computation", "summary": "Compute 1 + 1 = 2",
                "details": "Direct identity.", "depends_on": [], "tool_call_refs": ["c-sym-1"],
                "claims": [{ "form": "equation", "lhs": "lhs_expr@1", "relation": "eq", "rhs": "rhs_expr@1" }]
            })),
            tool_call("b2", STEP_RECORD, json!({
                "entry_type": "final_answer", "summary": "Final value is 2",
                "details": "Follows from e-1.", "depends_on": ["e-1"]
            })),
            tool_call("b3", "solve_finish", json!({
                "outcome": "finished", "final_entry_id": "e-2", "summary_markdown": "The result is $2$."
            })),
        ]),
    ]);
    let out_b = run_solve_loop(
        &tr_b, &router_b, &ledger, &make_solve_cfg(env_b, gate_b, "Solve in one call."), &mut NoopSink,
    ).unwrap();
    assert_eq!(out_b, SessionOutcome::Completed { turns: 1, stop_reason: "solve_finish".into() });

    let evs_b = ledger.read_session(sid_b).unwrap();
    assert!(!evs_b.iter().any(|e| e.kind == event_kinds::SOLVE_PAUSED));
    assert!(!evs_b.iter().any(|e| e.kind == "session.abort"));
    let st_b = SolveState::from_events(&evs_b);
    assert_eq!(st_b.entries.len(), 2);
    assert_eq!(st_b.done.as_ref().map(|d| d.status), Some(SolveDoneStatus::Finished));
    ledger.verify_session(sid_b).unwrap();
}

#[test]
fn blocked_step_persists_durable_node_state_and_surfaces_in_checkpoint_and_brief() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-pkg7-blocked";
    seed_solve_session_with_handles(&ledger, sid, 8, 16);
    let (_env, router, _gate) = build_solve_router(tmp.path(), sid);

    let r1 = router.try_call("solver:solve", STEP_RECORD, &json!({
        "entry_type": "assumption", "summary": "Domain is smooth and bounded",
        "details": "Given geometric setup.", "depends_on": []
    })).unwrap();
    assert!(matches!(r1, CallOutcome::Ok(_)), "e-1 assumption failed: {r1:?}");

    let reason = "Needs boundary regularity lemma";
    let r2 = router.try_call("solver:solve", STEP_RECORD, &json!({
        "entry_type": "blocked", "summary": "Trace inequality on boundary",
        "details": "Cannot close energy estimate without boundary regularity.",
        "depends_on": ["e-1"], "blocked_reason": reason
    })).unwrap();
    let CallOutcome::Ok(val2) = r2 else {
        panic!("expected blocked step_record to succeed, got {r2:?}");
    };
    assert_eq!(val2["entry_id"], "e-2");
    assert_eq!(val2["node_state"], json!({ "state": "blocked", "reason": reason }));

    for bad_args in [
        json!({ "entry_type": "blocked", "summary": "Missing", "details": "d", "depends_on": ["e-1"] }),
        json!({ "entry_type": "blocked", "summary": "Blank", "details": "d", "depends_on": ["e-1"], "blocked_reason": "   " }),
        json!({ "entry_type": "derivation", "summary": "Bad", "details": "d", "depends_on": ["e-1"], "blocked_reason": "no" }),
    ] {
        let out = router.try_call("solver:solve", STEP_RECORD, &bad_args).unwrap();
        assert!(matches!(out, CallOutcome::Error(_)), "expected rejection for {bad_args}, got {out:?}");
    }

    let events = ledger.read_session(sid).unwrap();
    let state = SolveState::from_events(&events);
    assert_eq!(state.node_state("e-2"), Some(&StepNodeState::Blocked { reason: reason.into() }));
    assert_eq!(
        state.checkpoint_summary().blocked_steps,
        vec![BlockedStepSummary { entry_id: "e-2".into(), reason: reason.into() }]
    );

    let brief = build_resume_brief(&events, events.last().unwrap().seq, 16_000);
    let frontier_idx = brief.find("## Checkpoint Frontier").expect("Checkpoint Frontier heading");
    let open_idx = brief.find("## Open Items").expect("Open Items heading");
    assert!(frontier_idx < open_idx, "Checkpoint Frontier must precede Open Items");
    assert!(brief[frontier_idx..open_idx].contains(&format!("- e-2: {reason}")));
    assert!(brief[open_idx..].contains(&format!("- Blocked step `e-2`: {reason}")));
    ledger.verify_session(sid).unwrap();
}

#[test]
fn budget_final_turn_prevents_g5_sibling_drop_enforces_g1_and_covers_proved_frontier() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();

    // Part A: Mixed [sympy_eval, step_record, solve_finish] on a max_model_calls=1 turn with
    // gate_bounces already at max_gate_bounces-1 must NOT cascade into G5 or drop submissions.
    let sid_sib = "s-pkg7-budget-sibling";
    seed_solve_session_with_handles(&ledger, sid_sib, 1, 1);
    for _ in 0..2 {
        ledger
            .append_with_hash(sid_sib, event_kinds::GUARDRAIL_BLOCKED, 1, &json!({ "gate": "G1", "tool": "sympy_eval" }))
            .unwrap();
    }
    let (env_s, router_s, gate_s) = build_solve_router(tmp.path(), sid_sib);
    let tr_sib = QueueTransport::new(ProviderKind::Anthropic.wire_id(), vec![
        reply_blocks("ms-1", StopReason::ToolUse, vec![
            tool_call("s_sym", "sympy_eval", json!({ "code": "1+1" })),
            tool_call("s_e1", STEP_RECORD, json!({
                "entry_type": "symbolic_computation", "summary": "Compute 1 + 1 = 2",
                "details": "Exact identity.", "depends_on": [], "tool_call_refs": ["c-sym-1"],
                "claims": [{ "form": "equation", "lhs": "lhs_expr@1", "rhs": "rhs_expr@1", "relation": "eq" }]
            })),
            tool_call("s_e2", STEP_RECORD, json!({
                "entry_type": "final_answer", "summary": "Final value is 2",
                "details": "From e-1.", "depends_on": ["e-1"]
            })),
            tool_call("s_fin", "solve_finish", json!({
                "outcome": "finished", "final_entry_id": "e-2", "summary_markdown": "Identity holds."
            })),
        ]),
    ]);
    let cfg_s = make_solve_cfg(env_s, gate_s, "Finish cleanly.");
    let out_s = run_solve_loop(&tr_sib, &router_s, &ledger, &cfg_s, &mut NoopSink).unwrap();
    assert_eq!(out_s, SessionOutcome::Completed { turns: 1, stop_reason: "solve_finish".into() });
    let evs_s = ledger.read_session(sid_sib).unwrap();
    assert!(evs_s.iter().any(|e| {
        e.kind == "model.tool_result"
            && e.payload["tool_use_id"] == "s_sym"
            && e.payload["text"].as_str().unwrap_or("").contains("NOT RUN: model-call cap reached")
    }));
    assert_eq!(SolveState::from_events(&evs_s).done.as_ref().map(|d| d.status), Some(SolveDoneStatus::Finished));

    // Part B: G1 still refuses `solve_finish` on a Budget final turn when >3 un-cited sympy runs exist.
    let sid_g1 = "s-pkg7-budget-g1";
    seed_solve_session_with_handles(&ledger, sid_g1, 1, 1);
    for i in 1..=4 {
        ledger
            .append_with_hash(sid_g1, event_kinds::TOOL_RESULT, 1, &json!({
                "call_id": format!("uncited-{i}"), "tool": "sympy_eval", "ok": true,
                "result": { "value": "1", "error": null, "process": "solver" }
            }))
            .unwrap();
    }
    let (env_g, router_g, gate_g) = build_solve_router(tmp.path(), sid_g1);
    let tr_g = QueueTransport::new(ProviderKind::Anthropic.wire_id(), vec![
        reply_blocks("mg-1", StopReason::ToolUse, vec![
            tool_call("g_fin", "solve_finish", json!({
                "final_entry_id": "e-1", "summary_markdown": "Trying to bypass G1."
            })),
        ]),
    ]);
    let cfg_g = make_solve_cfg(env_g, gate_g, "Try finish.");
    let out_g = run_solve_loop(&tr_g, &router_g, &ledger, &cfg_g, &mut NoopSink).unwrap();
    assert_eq!(out_g, SessionOutcome::Paused { turns: 1, reason: "budget".into() });
    let evs_g = ledger.read_session(sid_g1).unwrap();
    assert!(evs_g.iter().any(|e| {
        e.kind == "model.tool_result"
            && e.payload["tool_use_id"] == "g_fin"
            && e.payload["text"].as_str().unwrap_or("").contains("blocked by guardrail G1")
    }));
    assert!(SolveState::from_events(&evs_g).done.is_none());

    // Part C: `build_resume_brief` proved-frontier fallback when all active steps are Proved.
    let brief_proved = build_resume_brief(&evs_s, evs_s.last().unwrap().seq, 16_000);
    assert!(brief_proved.contains("## Checkpoint Frontier"));
    assert!(brief_proved.contains("Proved / completed steps (do NOT repeat):"));
    assert!(brief_proved.contains("e-1"));
}
