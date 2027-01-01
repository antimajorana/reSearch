//! Integration tests for Solve swarm (`explore_approaches`), Lean 4 axiom audit
//! (`lean_verify`), external scientific engine execution (`external_cas_eval`),
//! and desktop HTTP routes for engines, MCP settings, Codex CLI connections/models,
//! and project memory consolidation.

mod common;

use agent::solve_swarm::{
    check_distinct_approaches, run_solve_swarm, SolveSwarmRunCtx, SwarmBoard, SWARM_EVENT_KIND,
};
use agent::transport::{
    ContentBlock, ModelRequest, ModelResponse, PreparedRequest, StopReason, Transport,
    TransportError, TransportInfo,
};
use agent::verifier_tools::{
    CheckRunnerBinding, IsolatedEvalOutput, IsolatedPythonWorker, IsolatedWorkerFactory,
};
use common::{raw_http, test_cfg};
use desktop_server::start_desktop_server;
use ledger::{sha256_hex, Ledger};
use research_tools::external_engines::run_external_cas_eval;
use research_tools::lean_axiom_audit::{
    classify_axioms, extract_lean_declarations, parse_print_axioms_output, run_lean_verify,
};
use research_tools::solve_checks::{CheckExecError, CheckExecResult, CheckProcessRunner};
use research_tools::solve_exprs::{CanonicalizedExpr, CheckCanonicalizer};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tools::WorkerEpoch;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard(Vec<(&'static str, Option<OsString>)>);
impl EnvGuard {
    fn set(pairs: &[(&'static str, Option<&OsStr>)]) -> Self {
        let mut prev = Vec::with_capacity(pairs.len());
        for &(k, v) in pairs {
            prev.push((k, std::env::var_os(k)));
            match v { Some(val) => std::env::set_var(k, val), None => std::env::remove_var(k) }
        }
        Self(prev)
    }
}
impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, old) in self.0.drain(..).rev() {
            match old { Some(val) => std::env::set_var(k, val), None => std::env::remove_var(k) }
        }
    }
}

#[cfg(unix)]
fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn http_json(port: u16, method: &str, path: &str, token: &str, body: Option<&Value>) -> (u16, Value) {
    let payload = body.map(|v| serde_json::to_vec(v).unwrap()).unwrap_or_default();
    let hdrs = [("X-ReSearch-Token", token), ("Content-Type", "application/json")];
    let (status, _, bytes) = raw_http(port, method, path, &hdrs, &payload);
    let parsed: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("{method} {path} returned invalid JSON ({e}): {}", String::from_utf8_lossy(&bytes)));
    (status, parsed)
}

fn tree_entries(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let p = entry.path();
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            if p.is_dir() { walk(base, &p, out); }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

struct StubWorker(Arc<AtomicUsize>, Arc<AtomicUsize>);
impl IsolatedPythonWorker for StubWorker {
    fn evaluate(&self, code: &str, exprs_in: Option<&BTreeMap<String, String>>, _: Duration, _: Option<u64>) -> Result<IsolatedEvalOutput, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(IsolatedEvalOutput {
            result: json!({ "ok": true, "code": code, "expr_count": exprs_in.map_or(0, BTreeMap::len) }),
            epoch: 1,
            request_id: 1,
            environment: None,
        })
    }
    fn live_epoch(&self) -> Option<u64> { Some(1) }
    fn is_contained(&self) -> bool { true }
    fn containment_summary(&self) -> String { "stub".into() }
}
impl Drop for StubWorker {
    fn drop(&mut self) { self.1.fetch_add(1, Ordering::SeqCst); }
}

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

struct StubFactory(Arc<AtomicUsize>, Arc<AtomicUsize>);
impl IsolatedWorkerFactory for StubFactory {
    fn spawn_isolated_python_worker(&self, _: &str, _: &str) -> Result<Box<dyn IsolatedPythonWorker>, String> {
        Ok(Box::new(StubWorker(Arc::clone(&self.0), Arc::clone(&self.1))))
    }
    fn check_runner(&self, _: &str) -> Result<CheckRunnerBinding, String> { Ok((Arc::new(StubCheck), Arc::new(StubCheck), true)) }
    fn check_canonicalizer(&self, _: &str) -> Result<Arc<dyn CheckCanonicalizer>, String> { Ok(Arc::new(StubCheck)) }
}

struct SwarmMockTransport(Barrier, Barrier);
impl Transport for SwarmMockTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo { provider: "anthropic-messages", endpoint: "http://127.0.0.1".into(), api_key_env: "TEST_KEY".into() }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        Ok(PreparedRequest { body: serde_json::to_vec(req).unwrap() })
    }
    fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let body: Value = serde_json::from_slice(&prepared.body).unwrap();
        let (msg_text, msg_count) = (body["messages"].to_string(), body["messages"].as_array().unwrap().len());
        let is_b1 = msg_text.contains("Assigned Approach (1/2)");
        let (stop, content) = match (is_b1, msg_count) {
            (_, 1) => {
                self.0.wait();
                (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "ev1".into(), name: "sympy_eval".into(), input: json!({ "code": "1 + 1" }) }])
            }
            (true, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse {
                id: "bp1".into(), name: "board_post".into(),
                input: json!({ "kind": "lemma", "summary": "Parity invariant holds", "equation_or_witness": "P^2 = 1" }),
            }]),
            (false, 3) => (StopReason::ToolUse, vec![ContentBlock::ToolUse {
                id: "bp2".into(), name: "board_post".into(),
                input: json!({ "kind": "counterexample", "summary": "Boundary mode splits at k=0", "equation_or_witness": "k = 0" }),
            }]),
            (_, 5) => {
                self.1.wait();
                (StopReason::ToolUse, vec![ContentBlock::ToolUse { id: "br1".into(), name: "board_read".into(), input: json!({ "after_id": 0 }) }])
            }
            (true, _) => {
                assert!(msg_text.contains("Boundary mode splits at k=0"));
                (StopReason::EndTurn, vec![ContentBlock::Text { text: "Branch 1 incorporated counterexample".into() }])
            }
            (false, _) => {
                assert!(msg_text.contains("Parity invariant holds"));
                (StopReason::EndTurn, vec![ContentBlock::Text { text: "Branch 2 incorporated lemma".into() }])
            }
        };
        Ok(ModelResponse {
            raw_body: b"{}".to_vec(), id: Some("mock-swarm".into()), model: "mock-model".into(),
            stop_reason: stop, content, usage: json!({ "input_tokens": 10, "output_tokens": 5 }),
        })
    }
}

#[test]
fn explore_approaches_distinctness_and_parallel_swarm_ledger_integrity() {
    for bad in [
        vec!["single approach"],
        vec!["a1", "b2", "c3", "d4", "e5"],
        vec!["Jordan-Wigner", "   "],
        vec!["Use contour integration in the upper half plane", "Contour integration in the upper half plane"],
    ] {
        let items: Vec<String> = bad.into_iter().map(String::from).collect();
        assert!(check_distinct_approaches(&items).is_err());
    }
    let board = SwarmBoard::default();
    let norm = board.post(0, "unknown_kind", "Normalized entry", "eq=1");
    assert_eq!((norm.id, norm.kind.as_str(), board.read_since(0).len()), (1, "lemma", 1));
    assert!(board.read_since(1).is_empty());

    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = Arc::new(ResearchEnv::new(tmp.path()));
    let (evals, drops) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory(Arc::clone(&evals), Arc::clone(&drops)));
    let transport = SwarmMockTransport(Barrier::new(2), Barrier::new(2));
    let session = "s-swarm-int";
    let ctx = SolveSwarmRunCtx {
        transport: &transport, model: "mock-model".into(), max_tokens: 1024, ledger: &ledger,
        env, session, factory: &factory, cancel: None, conventions: Some("hbar = 1"),
    };

    assert!(run_solve_swarm(&ctx, &json!({
        "problem": "Check spectral gap",
        "approaches": ["Use contour integration in upper half plane", "Contour integration in the upper half plane"],
    })).is_err());
    assert!(ledger.read_session(session).unwrap().is_empty());

    let res = run_solve_swarm(&ctx, &json!({
        "problem": "Check spectral gap",
        "approaches": ["Jordan-Wigner transformation", "Majorana pairing ansatz"],
    })).unwrap();
    assert_eq!((res["ok"].as_bool(), res["branch_count"].as_u64(), res["board"].as_array().unwrap().len()), (Some(true), Some(2), 2));
    assert_eq!((res["total_input_tokens"].as_u64(), res["total_output_tokens"].as_u64()), (Some(80), Some(40)));
    assert_eq!((evals.load(Ordering::SeqCst), drops.load(Ordering::SeqCst)), (2, 2));

    let events = ledger.read_session(session).unwrap();
    let swarm_events: Vec<_> = events.iter().filter(|e| e.kind == SWARM_EVENT_KIND).collect();
    assert_eq!((swarm_events.len(), swarm_events[0].schema_version), (1, 1));
    let branches = swarm_events[0].payload["branches"].as_array().unwrap();
    assert_eq!(branches.len(), 2);
    for b in branches {
        let blob_json: Value = serde_json::from_slice(&ledger.get_blob(b["raw_blob"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(blob_json["approach"], b["approach"]);
        assert!(!blob_json["transcript"].as_array().unwrap().is_empty());
    }
    let report = ledger.verify_all().unwrap();
    assert_eq!(report.unreferenced_blobs, 0);
    assert!(report.blobs_verified >= 2);
}

#[test]
fn lean_verify_unavailable_and_axiom_audit() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().unwrap();
    let (data_dir, empty_bin, fake_home) = (tmp.path().join("data"), tmp.path().join("empty_bin"), tmp.path().join("home"));
    fs::create_dir_all(&empty_bin).unwrap();
    fs::create_dir_all(&fake_home).unwrap();
    let missing_lean = tmp.path().join("no-such-lean");
    let env = ResearchEnv::new(&data_dir);
    let code = "theorem demo : True := trivial\n";

    for lean_var in [Some(missing_lean.as_os_str()), None] {
        let _g = EnvGuard::set(&[
            ("RE_SEARCH_LEAN", lean_var), ("PATH", Some(empty_bin.as_os_str())), ("HOME", Some(fake_home.as_os_str())),
        ]);
        let out = run_lean_verify(&env, "s-lean", &json!({ "code": code })).unwrap();
        assert_eq!((out["ok"].as_bool(), out["status"].as_str()), (Some(false), Some("lean_unavailable")));
        assert_eq!(out["code_sha256"].as_str(), Some(sha256_hex(code.as_bytes()).as_str()));
    }

    assert_eq!(
        extract_lean_declarations("-- theorem fake : True := trivial\ntheorem Foo.bar : True := trivial\n@[simp] lemma baz : True := trivial\n"),
        vec!["Foo.bar", "baz"]
    );
    let (std_ax, nonstd_ax) = classify_axioms(&["propext".into(), "Classical.choice".into(), "Quot.sound".into(), "sorryAx".into(), "MyCustomAx".into()]);
    assert_eq!(std_ax, vec!["Classical.choice", "Quot.sound", "propext"]);
    assert_eq!(nonstd_ax, vec!["MyCustomAx", "sorryAx"]);
    let (by_decl, goals) = parse_print_axioms_output(
        "'Foo.bar' depends on axioms: [propext, Classical.choice, Quot.sound]\n",
        "Proof.lean:3:0: error: unsolved goals\n|- False\n",
    );
    assert_eq!((by_decl.get("Foo.bar").map(Vec::len), goals.len()), (Some(3), 1));

    #[cfg(unix)]
    {
        let lean_bin = write_exec_script(
            tmp.path(), "lean",
            "#!/bin/sh\nif [ -n \"${OPENAI_API_KEY:-}\" ]; then echo \"LEAK\" >&2; exit 9; fi\n\
             if ! grep -q '#print axioms ' \"$1\"; then echo \"missing print axioms\" >&2; exit 8; fi\n\
             if grep -q 'CASE_STD' \"$1\"; then echo \"'ok_thm' depends on axioms: [propext, Classical.choice, Quot.sound]\"; exit 0; fi\n\
             if grep -q 'CASE_SORRY' \"$1\"; then echo \"'bad_thm' depends on axioms: [propext, sorryAx]\"; exit 0; fi\n\
             if grep -q 'CASE_CUSTOM' \"$1\"; then echo \"'ax_thm' depends on axioms: [propext, MyCustomAx]\"; exit 0; fi\n\
             echo \"Proof.lean:1:2: error: unsolved goals\" >&2; echo \"|- False\" >&2; exit 1\n",
        );
        let _g = EnvGuard::set(&[("RE_SEARCH_LEAN", Some(lean_bin.as_os_str())), ("OPENAI_API_KEY", Some(OsStr::new("sk-scrub")))]);
        let std_out = run_lean_verify(&env, "s-lean", &json!({ "code": "-- CASE_STD\ntheorem ok_thm : True := trivial\n" })).unwrap();
        assert_eq!(
            (std_out["ok"].as_bool(), std_out["status"].as_str(), &std_out["standard_axioms"], &std_out["nonstandard_axioms"]),
            (Some(true), Some("verified"), &json!(["Classical.choice", "Quot.sound", "propext"]), &json!([]))
        );
        let sorry_out = run_lean_verify(&env, "s-lean", &json!({ "code": "-- CASE_SORRY\ntheorem bad_thm : True := trivial\n" })).unwrap();
        assert_eq!((sorry_out["ok"].as_bool(), sorry_out["status"].as_str(), &sorry_out["nonstandard_axioms"]), (Some(false), Some("rejected"), &json!(["sorryAx"])));
        let custom_src = "-- CASE_CUSTOM\naxiom MyCustomAx : True\ntheorem ax_thm : True := MyCustomAx\n";
        let flagged = run_lean_verify(&env, "s-lean", &json!({ "code": custom_src })).unwrap();
        let allowed = run_lean_verify(&env, "s-lean", &json!({ "code": custom_src, "allow_custom_axioms": true })).unwrap();
        assert_eq!((flagged["ok"].as_bool(), flagged["status"].as_str(), allowed["ok"].as_bool(), allowed["status"].as_str()), (Some(false), Some("axioms_flagged"), Some(true), Some("axioms_flagged")));
        let goal_out = run_lean_verify(&env, "s-lean", &json!({ "code": "theorem open_thm : False := by\n" })).unwrap();
        assert_eq!((goal_out["ok"].as_bool(), goal_out["status"].as_str(), goal_out["unsolved_goals"].as_array().unwrap().len()), (Some(false), Some("rejected"), 1));
    }
}

#[test]
fn external_cas_eval_missing_unknown_and_fake_sage() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().unwrap();
    let (data_dir, bin_dir) = (tmp.path().join("data"), tmp.path().join("bin"));
    fs::create_dir_all(&bin_dir).unwrap();
    let env = ResearchEnv::new(&data_dir);
    assert!(run_external_cas_eval(&env, "s-cas", &json!({ "engine": "unknown_cas", "code": "1+1" })).is_err());

    let code = "print(2 + 2)\n";
    {
        let _g = EnvGuard::set(&[("PATH", Some(bin_dir.as_os_str()))]);
        let miss = run_external_cas_eval(&env, "s-cas", &json!({ "engine": "sagemath", "code": code })).unwrap();
        assert_eq!((miss["ok"].as_bool(), miss["status"].as_str()), (Some(false), Some("engine_unavailable")));
        assert_eq!((miss["code_sha256"].as_str(), miss["output_sha256"].as_str()), (Some(sha256_hex(code.as_bytes()).as_str()), Some(sha256_hex(b"").as_str())));
    }

    #[cfg(unix)]
    {
        // Use POSIX shell builtins so the script works even when PATH contains only `bin_dir`.
        write_exec_script(
            &bin_dir, "sage",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"SageMath version 10.4\"; exit 0; fi\n\
             if [ -n \"${OPENAI_API_KEY:-}\" ] || [ -n \"${ANTHROPIC_API_KEY:-}\" ]; then echo \"ENV_LEAK\" >&2; exit 2; fi\n\
             echo \"sage_ok\"\nwhile IFS= read -r line || [ -n \"$line\" ]; do printf '%s\\n' \"$line\"; done < \"$1\"\nexit 0\n",
        );
        let _g = EnvGuard::set(&[
            ("PATH", Some(bin_dir.as_os_str())),
            ("OPENAI_API_KEY", Some(OsStr::new("sk-secret-openai"))),
            ("ANTHROPIC_API_KEY", Some(OsStr::new("sk-secret-anthropic"))),
        ]);
        let out = run_external_cas_eval(&env, "s-cas", &json!({ "engine": "sagemath", "code": code, "timeout_s": 5 })).unwrap();
        assert_eq!((out["ok"].as_bool(), out["exit_code"].as_i64(), out["engine"].as_str()), (Some(true), Some(0), Some("sagemath")));
        assert_eq!((out["version"].as_str(), out["truncated"].as_bool()), (Some("SageMath version 10.4"), Some(false)));
        let stdout = out["stdout"].as_str().unwrap();
        assert!(stdout.contains("sage_ok") && stdout.contains("print(2 + 2)"), "unexpected stdout: {stdout:?}");
        assert_eq!((out["code_sha256"].as_str(), out["output_sha256"].as_str()), (Some(sha256_hex(code.as_bytes()).as_str()), Some(sha256_hex(stdout.as_bytes()).as_str())));
    }
}

#[test]
fn desktop_engines_and_mcp_routes_respect_h4_and_validation() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new().unwrap();
    let fresh_data = tmp.path().join("fresh_data");
    let srv = start_desktop_server(test_cfg(&fresh_data, None, None, None)).unwrap();
    let (port, token) = (srv.addr.port(), srv.info.token.clone());

    let (st_eng, eng) = http_json(port, "GET", "/api/settings/engines", &token, None);
    assert_eq!(st_eng, 200);
    assert!(eng["engines"].as_array().unwrap().len() >= 6 && eng["lean"].is_object() && eng["latex"]["compilers"].is_array());
    assert!(!fresh_data.exists(), "H4: GET /api/settings/engines must not create data_dir");

    let (st_mcp, mcp) = http_json(port, "GET", "/api/settings/mcp", &token, None);
    assert_eq!((st_mcp, &mcp["servers"]), (200, &json!([])));
    assert!(!fresh_data.exists(), "H4: GET /api/settings/mcp must not create data_dir");

    let bad_env = json!({ "servers": [{ "id": "sym-py", "command": "python3", "args": [], "env_allowlist": ["OPENAI_API_KEY"] }] });
    assert_eq!(http_json(port, "POST", "/api/settings/mcp", &token, Some(&bad_env)).0, 400);

    let good = json!({ "servers": [{ "id": "sym-py", "command": "python3", "args": ["-u"], "env_allowlist": ["SAFE_VAR"] }] });
    let (st_save, saved) = http_json(port, "POST", "/api/settings/mcp", &token, Some(&good));
    assert_eq!((st_save, saved["ok"].as_bool()), (200, Some(true)));
    let (st_reload, reloaded) = http_json(port, "GET", "/api/settings/mcp", &token, None);
    assert_eq!((st_reload, &reloaded["servers"]), (200, &saved["servers"]));
}

#[cfg(unix)]
#[test]
fn desktop_connections_and_models_show_fake_codex_and_sympy_worker() {
    let tmp = TempDir::new().unwrap();
    let codex_bin = write_exec_script(tmp.path(), "codex", "#!/bin/sh\necho \"codex-cli 0.48.0\"\n");
    let worker_py = tmp.path().join("worker.py");
    fs::write(&worker_py, "# placeholder\n").unwrap();

    let mut cfg = test_cfg(&tmp.path().join("data"), None, None, None);
    cfg.codex_exe = Some(codex_bin);
    cfg.python = Some(PathBuf::from("/usr/bin/python3"));
    cfg.worker_script = Some(worker_py);

    let srv = start_desktop_server(cfg).unwrap();
    let (port, token) = (srv.addr.port(), srv.info.token.clone());

    let (st_conn, conn) = http_json(port, "GET", "/api/connections", &token, None);
    assert_eq!((st_conn, conn["capabilities"]["sympy_worker"].as_str()), (200, Some("configured")));
    let codex = conn["connections"].as_array().unwrap().iter().find(|c| c["id"] == "codex-cli").unwrap();
    assert_eq!((codex["connected"].as_bool(), codex["version"].as_str(), codex["route"].as_str()), (Some(true), Some("0.48.0"), Some("codex-cli")));

    let (st_models, models) = http_json(port, "GET", "/api/models", &token, None);
    assert_eq!(st_models, 200);
    let grp = models["providers"].as_array().unwrap().iter().find(|g| g["id"] == "codex-cli").unwrap();
    assert_eq!(grp["route"], "codex-cli");
    assert!(grp["models"].as_array().unwrap().iter().any(|m| m["id"] == "gpt-5.4"));
}

#[test]
fn desktop_project_memory_readonly_and_consolidate_deterministic() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let (port, token) = (srv.addr.port(), srv.info.token.clone());

    let (st_proj, proj) = http_json(port, "POST", "/api/projects", &token, Some(&json!({ "title": "Majorana Memory" })));
    assert_eq!(st_proj, 201);
    let pid = proj["id"].as_str().unwrap().to_string();

    let before_get = tree_entries(&data_dir);
    let (st_empty, empty_mem) = http_json(port, "GET", &format!("/api/projects/{pid}/memory"), &token, None);
    assert_eq!((st_empty, empty_mem["consolidated"].as_bool(), empty_mem["memory_md"].is_null(), empty_mem["memory_snapshot"].is_null()), (200, Some(false), true, true));
    assert_eq!(tree_entries(&data_dir), before_get, "H4: GET /api/projects/{{id}}/memory must be read-only");

    let mut sids = Vec::new();
    for _ in 0..2 {
        let (st_s, s) = http_json(port, "POST", "/api/sessions", &token, Some(&json!({})));
        assert_eq!(st_s, 200);
        let sid = s["id"].as_str().unwrap().to_string();
        assert_eq!(http_json(port, "PUT", &format!("/api/projects/{pid}/sessions/{sid}"), &token, None).0, 200);
        sids.push(sid);
    }

    let ledger = Ledger::open(&data_dir).unwrap();
    let (s1, s2) = (sids[0].as_str(), sids[1].as_str());
    ledger.append_with_hash(s1, "proof.entry", 1, &json!({ "entry_id": "e1", "entry_type": "lemma", "summary": "Parity commutes with H", "details": "d" })).unwrap();
    ledger.append_with_hash(s1, "proof.verification", 1, &json!({ "entry_id": "e1", "verdict": "verified" })).unwrap();
    ledger.append_with_hash(s1, "proof.entry", 1, &json!({ "entry_id": "e-old", "entry_type": "lemma", "summary": "Superseded claim", "details": "d" })).unwrap();
    ledger.append_with_hash(s1, "proof.verification", 1, &json!({ "entry_id": "e-old", "verdict": "verified" })).unwrap();
    ledger.append_with_hash(s1, "proof.supersede", 1, &json!({ "entry_id": "e-old", "replaced_by": "e1" })).unwrap();
    ledger.append_with_hash(s1, "solve.check", 1, &json!({
        "check_id": "c1", "claim_sha256": "abc123", "claim_index": 0, "entry_id": "e1", "math_sha256": "m1",
        "name": "sympy_diff_zero", "registry_sha256": "r1", "outcome": "pass", "asked_by": "host",
        "receipt": { "call_id": "k1", "result_seq": 1 }, "evidence_sha256": "ev1"
    })).unwrap();
    ledger.append_with_hash(s1, "solve.check", 1, &json!({
        "check_id": "c-stale", "claim_sha256": "oldsha", "claim_index": 0, "entry_id": "e-old", "math_sha256": "m1",
        "name": "stale_check", "registry_sha256": "r1", "outcome": "pass", "asked_by": "host",
        "receipt": { "call_id": "k2", "result_seq": 2 }, "evidence_sha256": "ev2"
    })).unwrap();
    for sid in [s1, s2] {
        ledger.append_with_hash(sid, "solve.swarm", 1, &json!({
            "problem": "Gap", "branches": [],
            "board": [{ "kind": "lemma", "summary": "Majorana zero mode protected", "equation_or_witness": "P^2=1" }]
        })).unwrap();
        ledger.append_with_hash(sid, "solve.notebook", 1, &json!({
            "op": "save", "branch": 0, "id": 0, "entry": { "kind": "result", "text": "Confirmed gap at t=0" }
        })).unwrap();
    }
    ledger.append_with_hash(s1, "solve.notebook", 1, &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "failed", "text": "Naive ansatz broke parity" } })).unwrap();
    ledger.append_with_hash(s1, "solve.notebook", 1, &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "open", "text": "Stale question", "stale": true } })).unwrap();
    ledger.append_with_hash(s1, "solve.notebook", 1, &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "open", "text": "Check disorder robustness" } })).unwrap();
    ledger.append_with_hash(s2, "lessons.supplied", 1, &json!({ "run_id": "r1", "lesson_ids": ["L-42"] })).unwrap();

    let (st_c1, c1) = http_json(port, "POST", &format!("/api/projects/{pid}/consolidate-memory"), &token, None);
    let (st_c2, c2) = http_json(port, "POST", &format!("/api/projects/{pid}/consolidate-memory"), &token, None);
    assert_eq!((st_c1, st_c2, c1["ok"].as_bool()), (200, 200, Some(true)));
    assert_eq!((&c1["memory_md"], &c1["memory_snapshot"]["snapshot_sha256"]), (&c2["memory_md"], &c2["memory_snapshot"]["snapshot_sha256"]));

    let snap = &c1["memory_snapshot"];
    assert_eq!((snap["accepted_claims"].as_array().unwrap().len(), snap["accepted_claims"][0]["entry_id"].as_str()), (1, Some("e1")));
    assert_eq!((snap["passed_checks"].as_array().unwrap().len(), snap["passed_checks"][0]["name"].as_str()), (1, Some("sympy_diff_zero")));
    assert_eq!(snap["swarm_board"].as_array().unwrap().len(), 1);
    assert_eq!((snap["notebook_results"].as_array().unwrap().len(), snap["notebook_failed"].as_array().unwrap().len(), snap["notebook_open"].as_array().unwrap().len()), (1, 1, 1));
    assert_eq!((snap["notebook_open"][0]["text"].as_str(), snap["supplied_lessons"][0]["lesson_id"].as_str()), (Some("Check disorder robustness"), Some("L-42")));

    let (st_get, got) = http_json(port, "GET", &format!("/api/projects/{pid}/memory"), &token, None);
    assert_eq!((st_get, got["consolidated"].as_bool()), (200, Some(true)));
    assert_eq!((&got["memory_md"], &got["memory_snapshot"]["snapshot_sha256"]), (&c1["memory_md"], &snap["snapshot_sha256"]));
}
