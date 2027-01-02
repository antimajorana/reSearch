use super::*;
use crate::transport::{ModelResponse, PreparedRequest, TransportError, TransportInfo};
use crate::verifier_tools::{CheckRunnerBinding, IsolatedEvalOutput, IsolatedPythonWorker};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;
use std::time::Duration;
use tools::WorkerEpoch;

struct StubWorker(Arc<AtomicUsize>, Arc<AtomicUsize>);
impl IsolatedPythonWorker for StubWorker {
    fn evaluate(
        &self,
        code: &str,
        exprs_in: Option<&BTreeMap<String, String>>,
        _: Duration,
        _: Option<u64>,
    ) -> Result<IsolatedEvalOutput, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let result = if code.contains("SWARM_VERIFY_IDENTITY") {
            let holds = !code.contains("_parse(\"x + 1\")");
            json!({ "ok": true, "stdout": json!({ "ok": true, "holds": holds }).to_string() })
        } else {
            json!({ "ok": true, "code": code, "exprs": exprs_in.map(|m| m.len()).unwrap_or(0) })
        };
        Ok(IsolatedEvalOutput { result, epoch: 1, request_id: 1, environment: None })
    }
    fn live_epoch(&self) -> Option<u64> { Some(1) }
    fn is_contained(&self) -> bool { true }
    fn containment_summary(&self) -> String { "stub".into() }
}
impl Drop for StubWorker { fn drop(&mut self) { self.1.fetch_add(1, Ordering::SeqCst); } }

struct StubFactory(Arc<AtomicUsize>, Arc<AtomicUsize>);
struct StubCheck;
impl CheckProcessRunner for StubCheck {
    fn run_check(&self, _: &str, _: &BTreeMap<String, String>, _: &Value, _: Duration, _: Option<u64>) -> Result<CheckExecResult, CheckExecError> { unreachable!() }
}
impl WorkerEpoch for StubCheck {
    fn live_epoch(&self) -> Option<u64> { Some(1) }
    fn is_contained(&self) -> bool { true }
}
impl CheckCanonicalizer for StubCheck {
    fn canonicalize(&self, _: &str) -> Result<CanonicalizedExpr, String> { unreachable!() }
}
impl IsolatedWorkerFactory for StubFactory {
    fn spawn_isolated_python_worker(&self, _: &str, _: &str) -> Result<Box<dyn IsolatedPythonWorker>, String> {
        Ok(Box::new(StubWorker(Arc::clone(&self.0), Arc::clone(&self.1))))
    }
    fn check_runner(&self, _: &str) -> Result<CheckRunnerBinding, String> {
        Ok((Arc::new(StubCheck), Arc::new(StubCheck), true))
    }
    fn check_canonicalizer(&self, _: &str) -> Result<Arc<dyn CheckCanonicalizer>, String> {
        Ok(Arc::new(StubCheck))
    }
}

struct SwarmMockTransport(Barrier, Barrier);
impl Transport for SwarmMockTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1".into(), api_key_env: "T".into() }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let body: Value = serde_json::from_slice(&prepared.body).unwrap();
        let (txt, n) = (body["messages"].to_string(), body["messages"].as_array().unwrap().len());
        let is_b1 = txt.contains("Assigned Approach (1/2)");
        let (stop, content) = match (is_b1, n) {
            (_, 1) => { self.0.wait(); (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "s1".into(), name: "sympy_eval".into(), input: json!({ "code": "1+1" }) }]) }
            (true, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "p1".into(), name: "board_post".into(), input: json!({ "kind": "lemma", "summary": "Parity invariant holds", "equation_or_witness": "P^2 = 1" }) }]),
            (false, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "p2".into(), name: "board_post".into(), input: json!({ "kind": "counterexample", "summary": "Fails at k=0", "equation_or_witness": "k=0" }) }]),
            (_, 5) => { self.1.wait(); (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "r1".into(), name: "board_read".into(), input: json!({ "after_id": 0 }) }]) }
            (true, _) => { assert!(txt.contains("Fails at k=0")); (StopReason::EndTurn, vec![ContentBlock::Text { text: "B1 saw counterexample".into() }]) }
            (false, _) => { assert!(txt.contains("Parity invariant holds")); (StopReason::EndTurn, vec![ContentBlock::Text { text: "B2 saw lemma".into() }]) }
        };
        Ok(ModelResponse { raw_body: b"{}".to_vec(), id: Some("sw".into()), model: "m".into(), stop_reason: stop, content, usage: json!({ "input_tokens": 10, "output_tokens": 5 }) })
    }
}

struct ScoringMockTransport;
impl Transport for ScoringMockTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1".into(), api_key_env: "T".into() }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let body: Value = serde_json::from_slice(&prepared.body).unwrap();
        let (txt, n) = (body["messages"].to_string(), body["messages"].as_array().unwrap().len());
        let is_b2 = txt.contains("Assigned Approach (2/2)");
        let (stop, content) = match (is_b2, n) {
            (false, 1) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "v1".into(), name: "verify_identity".into(), input: json!({ "lhs": "x", "rhs": "x + 1" }) }]),
            (true, 1) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "v2".into(), name: "verify_identity".into(), input: json!({ "lhs": "(x+1)^2", "rhs": "x^2 + 2*x + 1" }) }]),
            (true, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "l2".into(), name: "lean_goal_check".into(), input: json!({ "code": "theorem t : True := trivial" }) }]),
            _ => (StopReason::EndTurn, vec![ContentBlock::Text { text: "done".into() }]),
        };
        Ok(ModelResponse { raw_body: b"{}".to_vec(), id: Some("sc".into()), model: "m".into(), stop_reason: stop, content, usage: json!({ "input_tokens": 5, "output_tokens": 5 }) })
    }
}

#[test]
fn distinct_approaches_rejects_duplicates_and_bad_counts() {
    for bad in [vec!["only one"], vec!["a1", "b2", "c3", "d4", "e5"], vec!["Jordan-Wigner", "  "], vec!["Use contour integration in the upper half plane", "Contour integration in the upper half plane"]] {
        assert!(check_distinct_approaches(&bad.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
    }
    assert!(check_distinct_approaches(&["Jordan-Wigner transformation".into(), "Majorana pairing ansatz".into()]).is_ok());
}

#[test]
fn verify_identity_validation_and_mechanical_score() {
    assert!(validate_identity_side("x^2 + 2*x + 1").is_ok());
    assert!(validate_identity_side("sin(x)^2 + cos(x)^2").is_ok());
    for bad in ["", "__import__('os')", "open(1)", "x = 1", "foo; bar", "x[0]", "eval(x)"] {
        assert!(validate_identity_side(bad).is_err(), "expected reject for {bad}");
    }
    let m = BranchMetrics {
        sympy_ok_calls: 5,
        witnessed_lemmas_posted: 4,
        verified_checks_passed: 2,
        verified_checks_failed: 1,
        lean_verified_count: 1,
        target_lean_verified: false,
    };
    // 100*1 + 30*2 + min(50,30) + min(20,15) - 25*1 - 0 = 180
    assert_eq!(compute_mechanical_score(true, &m), 180);
    assert_eq!(compute_mechanical_score(false, &m), 155);
}

#[test]
fn parallel_swarm_shares_board_drops_workers_and_emits_ledger_event() {
    let tmp = tempfile::TempDir::new().unwrap();
    let (ledger, session, env) = (Ledger::open(tmp.path()).unwrap(), "s-swarm-test", Arc::new(ResearchEnv::new(tmp.path())));
    let (evals, drops) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory(Arc::clone(&evals), Arc::clone(&drops)));
    let transport = SwarmMockTransport(Barrier::new(2), Barrier::new(2));
    let ctx = SolveSwarmRunCtx { transport: &transport, model: "m".into(), max_tokens: 1024, ledger: &ledger, env, session, factory: &factory, cancel: None, conventions: Some("hbar=1") };
    let res = run_solve_swarm(&ctx, &json!({ "problem": "Check gap", "approaches": ["Jordan-Wigner transformation", "Majorana pairing ansatz"] })).unwrap();
    assert_eq!((res["ok"].clone(), res["branch_count"].clone(), res["board"].as_array().unwrap().len(), res["total_input_tokens"].clone(), res["total_output_tokens"].clone()), (json!(true), json!(2), 2, json!(80), json!(40)));
    assert_eq!(res["recommended_branch"], json!(0));
    assert_eq!(res["branches"][0]["witnessed_lemmas_posted"], json!(1));
    assert_eq!(res["branches"][0]["mechanical_score"], json!(15));
    assert_eq!(res["branches"][1]["mechanical_score"], json!(10));
    assert_eq!((evals.load(Ordering::SeqCst), drops.load(Ordering::SeqCst)), (2, 2));
    let evs = ledger.read_session(session).unwrap();
    let sw: Vec<_> = evs.iter().filter(|e| e.kind == SWARM_EVENT_KIND).collect();
    assert_eq!((sw.len(), sw[0].schema_version, sw[0].payload["recommended_branch"].clone()), (1, 1, json!(0)));
    for b in sw[0].payload["branches"].as_array().unwrap() { assert!(!ledger.get_blob(b["raw_blob"].as_str().unwrap()).unwrap().is_empty()); }
    ledger.verify_session(session).unwrap();
}

#[test]
fn swarm_scores_verify_identity_and_lean_goal_check_and_picks_winner() {
    let tmp = tempfile::TempDir::new().unwrap();
    let mut env_raw = ResearchEnv::new(tmp.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let lean_bin = tmp.path().join("mock-lean.sh");
        std::fs::write(&lean_bin, "#!/bin/sh\necho \"'t' depends on axioms: [propext]\"\nexit 0\n").unwrap();
        std::fs::set_permissions(&lean_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        env_raw = env_raw.with_lean_override(&lean_bin);
    }
    let (ledger, session, env) = (Ledger::open(tmp.path()).unwrap(), "s-swarm-score", Arc::new(env_raw));
    let (evals, drops) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory(Arc::clone(&evals), Arc::clone(&drops)));
    let transport = ScoringMockTransport;
    let ctx = SolveSwarmRunCtx { transport: &transport, model: "m".into(), max_tokens: 1024, ledger: &ledger, env, session, factory: &factory, cancel: None, conventions: None };
    let res = run_solve_swarm(&ctx, &json!({ "problem": "Check identity", "approaches": ["Naive expansion", "Binomial factorization"] })).unwrap();
    assert_eq!(res["recommended_branch"], json!(1));
    assert_eq!(res["branches"][0]["verified_checks_failed"], json!(1));
    assert_eq!(res["branches"][0]["mechanical_score"], json!(-25));
    assert_eq!(res["branches"][1]["verified_checks_passed"], json!(1));
    #[cfg(unix)]
    {
        assert_eq!(res["branches"][1]["lean_verified_count"], json!(1));
        assert_eq!(res["branches"][1]["mechanical_score"], json!(130));
    }
    #[cfg(not(unix))]
    assert_eq!(res["branches"][1]["mechanical_score"], json!(30));
}

struct EarlyStopTransport(Arc<AtomicUsize>, Barrier);
impl Transport for EarlyStopTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1".into(), api_key_env: "T".into() }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared_streaming(&self, prepared: &PreparedRequest, observer: &mut dyn crate::transport::StreamObserver) -> Result<ModelResponse, TransportError> {
        let body: Value = serde_json::from_slice(&prepared.body).unwrap();
        let txt = body["messages"].to_string();
        let n = body["messages"].as_array().unwrap().len();
        let is_b1 = txt.contains("Assigned Approach (1/2)");
        let (stop, content) = match (is_b1, n) {
            (true, 1) => {
                self.1.wait();
                (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "lg1".into(), name: "lean_goal_check".into(), input: json!({ "code": "theorem t : True := trivial" }) }])
            }
            (false, 1) => {
                self.1.wait();
                for _ in 0..80 {
                    if observer.is_cancelled() { return Err(TransportError::cancelled()); }
                    std::thread::sleep(Duration::from_millis(10));
                }
                (StopReason::EndTurn, vec![ContentBlock::Text { text: "late sibling".into() }])
            }
            _ => {
                self.0.fetch_add(1, Ordering::SeqCst);
                (StopReason::EndTurn, vec![ContentBlock::Text { text: "winner proved target".into() }])
            }
        };
        Ok(ModelResponse { raw_body: b"{}".to_vec(), id: Some("es".into()), model: "m".into(), stop_reason: stop, content, usage: json!({ "input_tokens": 3, "output_tokens": 2 }) })
    }
    fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let mut obs = crate::delegate::CancelOnlyObserver(None);
        self.send_prepared_streaming(prepared, &mut obs)
    }
}

struct MultiRoundTransport(Arc<Mutex<Vec<String>>>);
impl Transport for MultiRoundTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1".into(), api_key_env: "T".into() }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let body: Value = serde_json::from_slice(&prepared.body).unwrap();
        let sys = body["system"].as_str().unwrap_or("");
        let txt = body["messages"].to_string();
        self.0.lock().unwrap().push(format!("{sys}\n{txt}"));
        let reply = if sys.contains("coordinator") { "Synthesized best path." }
            else if txt.contains("Refinement Digest after Round 1") { "Refined round 2 answer." }
            else { "Initial round 1 answer." };
        Ok(ModelResponse { raw_body: b"{}".to_vec(), id: Some("mr".into()), model: "m".into(), stop_reason: StopReason::EndTurn, content: vec![ContentBlock::Text { text: reply.into() }], usage: json!({ "input_tokens": 4, "output_tokens": 3 }) })
    }
}

#[cfg(unix)]
#[test]
fn swarm_early_stops_sibling_on_target_locked_lean_proof() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::TempDir::new().unwrap();
    let lean_bin = tmp.path().join("mock-lean.sh");
    std::fs::write(&lean_bin, "#!/bin/sh\necho \"'t' depends on axioms: [propext]\"\nexit 0\n").unwrap();
    std::fs::set_permissions(&lean_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (ledger, session, env) = (Ledger::open(tmp.path()).unwrap(), "s-swarm-early", Arc::new(ResearchEnv::new(tmp.path()).with_lean_override(&lean_bin)));
    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory(Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))));
    let transport = EarlyStopTransport(Arc::new(AtomicUsize::new(0)), Barrier::new(2));
    let ctx = SolveSwarmRunCtx { transport: &transport, model: "m".into(), max_tokens: 512, ledger: &ledger, env, session, factory: &factory, cancel: None, conventions: None };
    let res = run_solve_swarm(&ctx, &json!({
        "problem": "Prove t",
        "approaches": ["Direct tactic proof", "Term mode construction"],
        "target_lean_statement": "theorem t : True",
        "stop_on_verified": true
    })).unwrap();
    assert_eq!((res["early_stopped"].clone(), res["target_lean_locked"].clone(), res["recommended_branch"].clone()), (json!(true), json!(true), json!(0)));
    assert_eq!(res["branches"][0]["target_lean_verified"], json!(true));
    assert_eq!(res["branches"][1]["early_stopped"], json!(true));
    assert!(res["branches"][0]["mechanical_score"].as_i64().unwrap() >= 300);
}

#[test]
fn swarm_runs_multi_round_refinement_and_coordinator_synthesis() {
    let tmp = tempfile::TempDir::new().unwrap();
    let (ledger, session, env) = (Ledger::open(tmp.path()).unwrap(), "s-swarm-mr", Arc::new(ResearchEnv::new(tmp.path())));
    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory(Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let transport = MultiRoundTransport(Arc::clone(&seen));
    let ctx = SolveSwarmRunCtx { transport: &transport, model: "m".into(), max_tokens: 512, ledger: &ledger, env, session, factory: &factory, cancel: None, conventions: None };
    let res = run_solve_swarm(&ctx, &json!({
        "problem": "Compare two methods",
        "approaches": ["Fourier transform", "Contour integration"],
        "rounds": 2,
        "synthesize": true
    })).unwrap();
    assert_eq!(res["rounds_executed"], json!(2));
    assert_eq!(res["coordinator_synthesis"], json!("Synthesized best path."));
    let calls = seen.lock().unwrap();
    assert!(calls.iter().any(|c| c.contains("Refinement Digest after Round 1")));
    assert_eq!(res["total_input_tokens"], json!(20));
    assert_eq!(res["total_output_tokens"], json!(15));
}
