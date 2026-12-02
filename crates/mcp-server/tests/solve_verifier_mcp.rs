//! End-to-end Solve Verifier (`CORE_TOOL_PROFILE=solve/1` + `CORE_SOLVE_ROLE=verifier`) MCP parity
//! tests (`#22`) against the real compiled `core` binary over stdio JSON-RPC.

use cli_route::relay::{start_for_callers, RelayAsk, RelayDecider, RelayDecision};
use ledger::Ledger;
use research_tools::policy_preset::{SOLVE_CHECK_CALLER, SOLVE_VERIFIER_CALLER};
use research_tools::solve_model::{
    compute_claim_sha256, compute_math_sha256, event_kinds, CheckOutcome, Claim, ClaimForm,
    ClaimRelation, DoneCriterion, DoneCriterionKind, HandleRef, ReviewIndependence, ReviewPolicy,
    RoleModel, SetupAssumption, SolveBudgets, SolveExpr, SolveRoles, SolveSetup, SolveTarget,
    StepEntryType, SymbolSpec, TargetForm, TaskKind,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::Tier;
use research_tools::solve_verifier_core::VERIFIER_MCP_TOOL_IDS;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "re-search-{prefix}-{}-{}",
            std::process::id(),
            tools::canon::random_hex(6)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn_verifier(
        session: &str,
        data_dir: &Path,
        targets: &[&str],
        extra_env: &[(&str, &str)],
    ) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_core"));
        for key in [
            "CORE_ENABLE_RESEARCH_TOOLS",
            "CORE_WORKSPACE",
            "RE_SEARCH_WORKSPACE",
            "CORE_APPROVAL_ADDR",
            "CORE_SESSION_TOKEN",
            "CORE_PYTHON",
            "CORE_WORKER_SCRIPT",
            "CORE_SCRATCH",
            "CORE_PYCACHE",
            "CORE_CHECK_SCRATCH",
            "CORE_CHECK_PYCACHE",
            "CORE_VERIFIER_SCRATCH",
            "CORE_VERIFIER_PYCACHE",
        ] {
            cmd.env_remove(key);
        }
        cmd.env("CORE_SESSION", session)
            .env("CORE_DATA_DIR", data_dir)
            .env("CORE_TOOL_PROFILE", "solve/1")
            .env("CORE_SOLVE_ROLE", "verifier")
            .env("CORE_VERIFIER_TARGETS", json!(targets).to_string())
            .env("CORE_VERIFIER_BATCH_ID", "rv-mcp-e2e-1")
            .env("CORE_VERIFIER_PROVIDER", "antigravity")
            .env("CORE_VERIFIER_MODEL", "gemini-3.8-flash-medium")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn core MCP verifier binary");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self { child, stdin, stdout, next_id: 1 };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "solve-verifier-mcp-test", "version": "0.1.0" }
            }),
        );
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        client.notify("notifications/initialized", json!({}));
        client
    }

    fn send_json(&mut self, msg: &Value) {
        writeln!(self.stdin, "{msg}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send_json(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send_json(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "core exited before `{method}`"
            );
            if line.trim().is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(line.trim()).unwrap();
            if val.get("id").and_then(Value::as_u64) == Some(id) {
                return val;
            }
        }
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> (bool, String) {
        let resp = self.request("tools/call", json!({ "name": name, "arguments": arguments }));
        let result = &resp["result"];
        let is_error = result.get("isError").and_then(Value::as_bool).unwrap_or(false);
        let text = result["content"][0]["text"].as_str().unwrap_or("").to_string();
        (is_error, text)
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct AllowAllVerifierRelay(AtomicUsize);
impl RelayDecider for AllowAllVerifierRelay {
    fn decide(&self, _ask: &RelayAsk) -> RelayDecision {
        self.0.fetch_add(1, Ordering::SeqCst);
        RelayDecision::Answered {
            approved: true,
            by: "test-verifier-card".into(),
        }
    }
}

#[test]
fn core_binary_verifier_role_isolates_tools_sandbox_checks_and_persists_verdict() {
    let tmp = TempDir::new("vrf-mcp");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-vrf-stdio";

    let symbols = vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }];
    let assumptions = vec![SetupAssumption { id: "a-1".into(), text: "x real".into() }];
    let math_sha = compute_math_sha256(&symbols, &BTreeMap::new(), &assumptions, "standard");
    let setup = SolveSetup {
        revision: 1,
        statement: "Show (x + 1)^2 - (x^2 + 2x + 1) = 0".into(),
        task_kind: TaskKind::Calculate,
        target: SolveTarget { description: "0".into(), form: TargetForm::ClosedForm, order: None, digits: None },
        done: vec![DoneCriterion {
            id: "final".into(),
            kind: DoneCriterionKind::FinalTierAtLeast,
            params: json!({ "tier": "model_agreed" }),
        }],
        conventions: "standard".into(),
        symbols,
        dimensions: BTreeMap::new(),
        assumptions,
        given_source: None,
        sources: vec![],
        roles: SolveRoles {
            solver: RoleModel { provider: "claude-cli".into(), model: "claude-sonnet-4-6".into() },
            verifier: RoleModel { provider: "antigravity".into(), model: "gemini-3.8-flash-medium".into() },
            compute: None,
        },
        budgets: SolveBudgets::default(),
        review: ReviewPolicy::All,
        tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(),
        origin: None,
        math_sha256: math_sha.clone(),
    };
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &serde_json::to_value(&setup).unwrap()).unwrap();

    // Seed portable expression handle `lhs@1` and claim on `e-1`, plus unrelated step `e-2`.
    let req_seq = ledger
        .append_with_hash(sid, event_kinds::TOOL_REQUEST, 1, &json!({
            "call_id": "call-sol-1", "caller": format!("claude-code-cli:{sid}"),
            "tool": "sympy_eval", "args": { "inline": "{\"code\":\"result = (x+1)**2\"}" }
        }))
        .unwrap()
        .seq;
    let res_seq = ledger
        .append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({
            "call_id": "call-sol-1",
            "tool": "sympy_eval",
            "ok": true,
            "result": { "value": "(x + 1)**2", "error": null, "process": "solver" }
        }))
        .unwrap()
        .seq;
    let lhs_srepr = "Pow(Add(Symbol('x', real=True), Integer(1)), Integer(2))";
    let rhs_srepr = "Add(Pow(Symbol('x', real=True), Integer(2)), Mul(Integer(2), Symbol('x', real=True)), Integer(1))";
    let lhs_blob = ledger.put_blob(lhs_srepr.as_bytes()).unwrap();
    let rhs_blob = ledger.put_blob(rhs_srepr.as_bytes()).unwrap();
    let lhs_sha = ledger::sha256_hex(lhs_srepr.as_bytes());
    let rhs_sha = ledger::sha256_hex(rhs_srepr.as_bytes());
    let expr_lhs = SolveExpr {
        name: "lhs".into(), version: 1, srepr_sha256: lhs_sha.clone(), srepr_blob: lhs_blob,
        latex: "(x + 1)^{2}".into(), str_preview: "(x + 1)**2".into(),
        free_symbols: vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }],
        owner_entry: None,
        portable: true, unevaluated_srepr: None, unevaluated_srepr_sha256: None,
        source_expr: Some("(x+1)**2".into()),
        produced_by: research_tools::solve_model::ReceiptRef { call_id: "call-sol-1".into(), result_seq: res_seq },
    };
    let expr_rhs = SolveExpr {
        name: "rhs".into(), version: 1, srepr_sha256: rhs_sha.clone(), srepr_blob: rhs_blob,
        latex: "x^{2} + 2 x + 1".into(), str_preview: "x**2 + 2*x + 1".into(),
        free_symbols: vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }],
        owner_entry: None,
        portable: true, unevaluated_srepr: None, unevaluated_srepr_sha256: None,
        source_expr: Some("x**2 + 2*x + 1".into()),
        produced_by: research_tools::solve_model::ReceiptRef { call_id: "call-sol-1".into(), result_seq: res_seq },
    };
    ledger.append_with_hash(sid, event_kinds::SOLVE_EXPR, 1, &serde_json::to_value(&expr_lhs).unwrap()).unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_EXPR, 1, &serde_json::to_value(&expr_rhs).unwrap()).unwrap();
    let claims = vec![Claim {
        form: ClaimForm::Equation,
        lhs: HandleRef::parse("lhs@1").unwrap(),
        rhs: HandleRef::parse("rhs@1").unwrap(),
        relation: ClaimRelation::Eq,
        order: None,
        domain: None,
        how: None,
    }];
    let claim_sha = compute_claim_sha256(&claims, |href| match href.name.as_str() {
        "lhs" => Some(lhs_sha.as_str()),
        _ => Some(rhs_sha.as_str()),
    })
    .unwrap();
    let entry_sha = research_tools::solve_model::compute_entry_sha256(
        Some(&claim_sha),
        "Expand binomial",
        "Standard expansion.",
    );
    ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-1", "entry_type": StepEntryType::Derivation,
        "summary": "Expand binomial", "details": "Standard expansion.", "depends_on": [],
        "tool_call_refs": ["call-sol-1"],
        "claims": claims, "claim_sha256": claim_sha, "entry_sha256": entry_sha
    })).unwrap();
    ledger.append_with_hash(sid, event_kinds::PROOF_ENTRY, 1, &json!({
        "entry_id": "e-2", "entry_type": StepEntryType::Derivation,
        "summary": "Out-of-closure step", "details": "Secret", "depends_on": []
    })).unwrap();
    // Trivial check seeded on e-1: report_verdict MUST reject citing it!
    ledger.append_with_hash(sid, event_kinds::SOLVE_CHECK, 1, &json!({
        "check_id": "chk-triv", "entry_id": "e-1", "claim_index": 0,
        "claim_sha256": claim_sha, "math_sha256": math_sha, "name": "identity_symbolic",
        "registry_sha256": "abc", "params": {}, "outcome": CheckOutcome::Trivial,
        "asked_by": "host", "receipt": { "call_id": "c-triv", "result_seq": req_seq },
        "evidence": { "note": "trivial" }, "evidence_sha256": "0".repeat(64)
    })).unwrap();
    let _ = ResearchEnv::new(&data);

    let decider = Arc::new(AllowAllVerifierRelay(AtomicUsize::new(0)));
    let token = "tok-vrf-mcp-1";
    let relay = start_for_callers(
        Ledger::open(&data).unwrap(),
        sid.to_string(),
        token.to_string(),
        vec![SOLVE_VERIFIER_CALLER.to_string(), SOLVE_CHECK_CALLER.to_string()],
        decider,
    )
    .unwrap();

    let vrf_dir = data.join("sessions").join(format!("{sid}-vrf"));
    let chk_dir = data.join("sessions").join(format!("{sid}-chk"));
    for d in [vrf_dir.join("scratch"), vrf_dir.join("pycache"), chk_dir.join("scratch"), chk_dir.join("pycache")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let py = std::env::var("RE_SEARCH_PYTHON").ok().filter(|s| !s.is_empty());
    let script = std::env::var("RE_SEARCH_WORKER_SCRIPT")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join("python/worker.py");
            repo.is_file().then(|| repo.to_string_lossy().into_owned())
        });
    let mut env_pairs: Vec<(String, String)> = vec![
        ("CORE_APPROVAL_ADDR".into(), relay.addr.clone()),
        ("CORE_SESSION_TOKEN".into(), token.into()),
    ];
    if let (Some(py_exe), Some(scr)) = (py, script) {
        env_pairs.extend([
            ("CORE_PYTHON".into(), py_exe),
            ("CORE_WORKER_SCRIPT".into(), scr),
            ("CORE_VERIFIER_SCRATCH".into(), vrf_dir.join("scratch").to_string_lossy().into_owned()),
            ("CORE_VERIFIER_PYCACHE".into(), vrf_dir.join("pycache").to_string_lossy().into_owned()),
            ("CORE_CHECK_SCRATCH".into(), chk_dir.join("scratch").to_string_lossy().into_owned()),
            ("CORE_CHECK_PYCACHE".into(), chk_dir.join("pycache").to_string_lossy().into_owned()),
        ]);
    }
    let env_refs: Vec<(&str, &str)> = env_pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();

    let mut client = McpClient::spawn_verifier(sid, &data, &["e-1"], &env_refs);
    let listed = client.request("tools/list", json!({}));
    let names: BTreeSet<String> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    let expected: BTreeSet<String> = VERIFIER_MCP_TOOL_IDS.iter().map(|s| s.to_string()).collect();
    assert_eq!(names, expected, "expected strictly the 7 verifier tools");

    for forbidden in ["step_record", "solve_finish", "ledger_supersede", "set_session_title"] {
        let (is_err, _) = client.call_tool(forbidden, json!({}));
        assert!(is_err, "{forbidden} must fail for verifier");
    }

    let (e_out, _) = client.call_tool("ledger_query", json!({ "entry_id": "e-2" }));
    assert!(e_out, "ledger_query outside closure must error");
    let (e_q, q_txt) = client.call_tool("ledger_query", json!({}));
    assert!(!e_q, "ledger_query failed: {q_txt}");
    let qv: Value = serde_json::from_str(&q_txt).unwrap();
    assert_eq!(qv["closure_scoped"], true);
    let q_ids: Vec<&str> = qv["entries"].as_array().unwrap().iter().filter_map(|e| e["entry_id"].as_str()).collect();
    assert_eq!(q_ids, vec!["e-1"]);

    // When RE_SEARCH_PYTHON is set, verify isolated real Python `sympy_eval` + `check_run` work over MCP!
    let mut non_trivial_check_id: Option<String> = None;
    if env_pairs.iter().any(|(k, _)| k == "CORE_PYTHON") {
        let (e_py, py_txt) = client.call_tool("sympy_eval", json!({ "code": "import sympy as sp\nresult = sp.simplify(expr('lhs@1') - expr('rhs@1'))" }));
        assert!(!e_py, "verifier sympy_eval failed: {py_txt}");
        let pv: Value = serde_json::from_str(&py_txt).unwrap();
        assert_eq!(pv["process"], "verifier");
        let (e_chk, chk_txt) = client.call_tool("check_run", json!({ "entry_id": "e-1", "check": "identity_symbolic", "claim_index": 0 }));
        assert!(!e_chk, "verifier check_run failed: {chk_txt}");
        let cv: Value = serde_json::from_str(&chk_txt).unwrap();
        assert_eq!(cv["outcome"], "pass");
        non_trivial_check_id = cv["check_id"].as_str().map(str::to_string);
    }

    // Reject trivial check citation in report_verdict (R13).
    let (e_triv, triv_txt) = client.call_tool("report_verdict", json!({
        "verdicts": [{ "entry_id": "e-1", "verdict": "accepted", "summary": "ok", "checks_cited": ["chk-triv"] }]
    }));
    assert!(e_triv, "trivial check citation must fail: {triv_txt}");

    let cited = non_trivial_check_id.into_iter().collect::<Vec<_>>();
    let (e_ok, ok_txt) = client.call_tool("report_verdict", json!({
        "verdicts": [{ "entry_id": "e-1", "verdict": "accepted", "summary": "Verified algebraically.", "checks_cited": cited }]
    }));
    assert!(!e_ok, "valid report_verdict failed: {ok_txt}");

    drop(client);
    drop(relay);

    let final_events = Ledger::open(&data).unwrap().read_session(sid).unwrap();
    let state = SolveState::from_events(&final_events);
    assert_eq!(state.reviews.len(), 1);
    assert_eq!(state.reviews[0].independence, Some(ReviewIndependence::DifferentProvider));
    let req_callers: Vec<&str> = final_events
        .iter()
        .filter(|e| e.kind == event_kinds::PROOF_VERIFICATION)
        .filter_map(|e| e.payload["caller"].as_str())
        .collect();
    assert_eq!(req_callers, vec![SOLVE_VERIFIER_CALLER]);
    let tier = state.tier("e-1").unwrap();
    assert!(matches!(tier.own, Tier::ModelAgreed | Tier::Verified));
}
