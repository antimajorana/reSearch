//! True End-to-End Solve `#22` parity tests against real compiled `core.exe` + SymPy/Python:
//! - `claude-cli` Solver + `claude-cli` Verifier (`DifferentModel` & `SameModel`),
//! - `antigravity` Solver + `antigravity` Verifier (`DifferentModel` & `SameModel`),
//! - Cross-provider CLI (`claude-cli` Solver + `antigravity` Verifier) & cross-route
//!   (in-core ChatGPT/OpenAI Solver + `claude-cli` Verifier via `DesktopSolveHostHooks`),
//! - Comparing result-sheet tiers, `done.status`, and step tiers against in-core ChatGPT/OpenAI
//!   on the exact same toy problem, plus WP1 trivial check rejection and `<sid>-vrf` 7-tool fence.

#[cfg(windows)]
mod cli_support;
mod common;

#[cfg(windows)]
use cli_route::testkit::FakeCli;
#[cfg(windows)]
use cli_support::e2e_helpers::{
    assert_parity_with_baseline, solver_mcp_plan, toy_setup_body, verifier_mcp_plan,
    wait_solve_finished, OpenAiToyServer,
};
#[cfg(windows)]
use cli_support::mcp_driver::{resolve_math_runtime, resolve_real_core_exe, McpCliHandle};
#[cfg(windows)]
use cli_support::{clear_agy_env_auth, clear_env_auth};
#[cfg(windows)]
use common::{raw_http, test_cfg};
#[cfg(windows)]
use desktop_server::solve_cli_verifier::{resolve_solve_verifier, verifier_sandbox_id, SolveVerifierRoute};
#[cfg(windows)]
use desktop_server::start_desktop_server;
#[cfg(windows)]
use ledger::Ledger;
#[cfg(windows)]
use research_tools::solve_model::{event_kinds, ReviewIndependence, RoleModel};
#[cfg(windows)]
use research_tools::solve_verifier_core::VERIFIER_MCP_TOOL_IDS;
#[cfg(windows)]
use research_tools::tool_profile::PROFILE_SOLVE_V1;
#[cfg(windows)]
use serde_json::{json, Value};
#[cfg(windows)]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(windows)]
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use tempfile::TempDir;

#[cfg(windows)]
static APPCONTAINER_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(windows)]
fn parse_body(raw: &[u8]) -> Value {
    serde_json::from_slice(raw)
        .unwrap_or_else(|e| panic!("invalid json ({e}): {}", String::from_utf8_lossy(raw)))
}

#[cfg(windows)]
fn post_json(port: u16, tok: &str, path: &str, body: &Value) -> (u16, Value) {
    let hdrs = [("X-ReSearch-Token", tok), ("Content-Type", "application/json")];
    let (st, _, raw) = raw_http(port, "POST", path, &hdrs, serde_json::to_vec(body).unwrap().as_slice());
    (st, parse_body(&raw))
}

#[cfg(windows)]
fn get_json(port: u16, tok: &str, path: &str) -> (u16, Value) {
    let (st, _, raw) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    (st, parse_body(&raw))
}

#[cfg(windows)]
fn run_solve_route(
    port: u16,
    tok: &str,
    title: &str,
    solver: (&str, &str),
    verifier: (&str, &str),
    same_model_tier: bool,
) -> (String, Value) {
    let (st_c, created) = post_json(
        port,
        tok,
        "/api/sessions",
        &json!({ "mode": "solve", "title": title, "provider": solver.0, "model": solver.1 }),
    );
    assert_eq!(st_c, 200, "{title}: {created}");
    let sid = created["id"].as_str().unwrap().to_string();

    let (st_s, s_res) = post_json(
        port,
        tok,
        &format!("/api/sessions/{sid}/solve/setup"),
        &toy_setup_body(solver, verifier, same_model_tier),
    );
    assert_eq!(st_s, 200, "{title}: {s_res}");

    let (st_go, go_res) = post_json(port, tok, &format!("/api/sessions/{sid}/solve/continue"), &json!({}));
    assert_eq!(st_go, 202, "{title}: {go_res}");
    let view = wait_solve_finished(port, tok, &sid);
    (sid, view)
}

#[cfg(windows)]
#[test]
fn cli_verifiers_claude_and_antigravity_prefill_setup_and_fail_closed_when_disconnected() {
    clear_env_auth();
    clear_agy_env_auth();
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let fake_claude = FakeCli::new(tmp.path(), "claude-bin");
    let fake_agy = FakeCli::new_agy(tmp.path(), "agy-bin");
    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake_claude.exe.clone());
    cfg.agy_exe = Some(fake_agy.exe.clone());
    cfg.core_exe = Some(resolve_real_core_exe());

    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let (_, created) = post_json(
        port,
        &tok,
        "/api/sessions",
        &json!({ "mode": "solve", "provider": "claude-cli", "model": "claude-sonnet-4-6" }),
    );
    let sid = created["id"].as_str().unwrap().to_string();

    for (solver, verifier, expected_transport) in [
        (("claude-cli", "claude-sonnet-4-6"), ("claude-cli", "claude-haiku-4-5"), "claude_cli"),
        (("claude-cli", "claude-sonnet-4-6"), ("claude-cli", "claude-sonnet-4-6"), "claude_cli"),
        (("claude-cli", "claude-sonnet-4-6"), ("antigravity", "gemini-3.8-flash-medium"), "antigravity_cli"),
        (("antigravity", "gemini-3.8-flash-medium"), ("antigravity", "claude-opus-5-5-medium"), "antigravity_cli"),
    ] {
        let (st, p) = post_json(
            port,
            &tok,
            &format!("/api/sessions/{sid}/solve/prefill"),
            &json!({
                "statement": "Solve identity",
                "solver": { "provider": solver.0, "model": solver.1 },
                "verifier": { "provider": verifier.0, "model": verifier.1 }
            }),
        );
        assert_eq!(st, 200);
        assert_eq!(p["cli_review"]["cli_helper_rejected"], false, "{p}");
        assert_eq!(p["cli_review"]["automatic_review_available"], true, "{p}");
        assert_eq!(p["cli_review"]["verifier_transport"], expected_transport, "{p}");
        assert_eq!(p["cli_review"]["verifier"]["provider"], verifier.0, "{p}");
        assert_eq!(p["cli_review"]["notice"], Value::Null, "{p}");
    }

    let (st_setup, _) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid}/solve/setup"),
        &toy_setup_body(("claude-cli", "claude-sonnet-4-6"), ("antigravity", "gemini-3.8-flash-medium"), false),
    );
    assert_eq!(st_setup, 200);
    let (st_view, view) = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(st_view, 200);
    assert_eq!(view["setup"]["roles"]["solver"]["provider"], "claude-cli");
    assert_eq!(view["setup"]["roles"]["verifier"]["provider"], "antigravity");
    assert_eq!(view["cli_review"]["verifier_transport"], "antigravity_cli");
    srv.shutdown();

    let mut cfg_no_agy = test_cfg(&data, None, None, None);
    cfg_no_agy.connection_env = Some(BTreeMap::new());
    cfg_no_agy.claude_exe = Some(fake_claude.exe.clone());
    let chatgpt = desktop_server::chatgpt::ChatGptHub::new(&cfg_no_agy).unwrap();
    let state_no_agy = desktop_server::state::DesktopState::new(
        cfg_no_agy,
        desktop_server::auth::AuthGuard::new(1).unwrap(),
        Arc::new(desktop_server::sse::SseHub::new()),
        chatgpt,
    );
    let ui = state_no_agy.load_ui_settings();
    let err = resolve_solve_verifier(
        &state_no_agy,
        &ui,
        None,
        Some(&json!({ "verifier": { "provider": "antigravity", "model": "gemini-3.8-flash-medium" } })),
        None,
    )
    .err()
    .expect("disconnected antigravity verifier must fail closed");
    assert_eq!(err.0, 400);
    assert!(err.1.contains("not connected"), "{}", err.1);

    let ok_claude = resolve_solve_verifier(
        &state_no_agy,
        &ui,
        None,
        Some(&json!({ "verifier": { "provider": "claude-cli", "model": "claude-haiku-4-5" } })),
        Some(&RoleModel { provider: "claude-cli".into(), model: "claude-sonnet-4-6".into() }),
    )
    .expect("connected claude-cli verifier must resolve");
    assert!(matches!(ok_claude, SolveVerifierRoute::Cli(ref c) if c.independence == ReviewIndependence::DifferentModel));
}

#[cfg(windows)]
#[test]
fn solve_cli_e2e_parity_across_claude_antigravity_cross_and_incore_routes() {
    let _guard = APPCONTAINER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_env_auth();
    clear_agy_env_auth();
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("providers.json"),
        serde_json::to_vec(&json!({
            "providers": { "openai": { "api_key": "sk-test-e2e-openai" } }
        }))
        .unwrap(),
    )
    .unwrap();

    let (py, worker) = resolve_math_runtime();
    let core_exe = resolve_real_core_exe();
    let claude_cli = McpCliHandle::new(tmp.path(), "mcp-claude", false);
    let agy_cli = McpCliHandle::new(tmp.path(), "mcp-agy", true);
    claude_cli.set_solver_plan(&solver_mcp_plan());
    claude_cli.set_verifier_plan(&verifier_mcp_plan());
    agy_cli.set_solver_plan(&solver_mcp_plan());
    agy_cli.set_verifier_plan(&verifier_mcp_plan());

    let openai_mock = OpenAiToyServer::start();
    let mut cfg = test_cfg(&data, None, Some(openai_mock.base_url.clone()), None);
    cfg.python = Some(py);
    cfg.worker_script = Some(worker);
    cfg.core_exe = Some(core_exe);
    cfg.claude_exe = Some(claude_cli.exe.clone());
    cfg.agy_exe = Some(agy_cli.exe.clone());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let ledger = Ledger::open(&data).unwrap();

    // 1. In-core OpenAI/ChatGPT baseline on the exact same toy problem.
    let (_sid_base, baseline) = run_solve_route(
        port,
        &tok,
        "toy-incore-baseline",
        ("openai", "gpt-4.1"),
        ("openai", "gpt-5.4"),
        false,
    );
    assert_parity_with_baseline("incore-baseline", &baseline, &baseline, "model_agreed", "Model agreed");

    // 2. Claude CLI Solver + Claude CLI Verifier (SameProviderDifferentModel -> DifferentModel).
    let (sid_cc_diff, view_cc_diff) = run_solve_route(
        port,
        &tok,
        "toy-claude-diff",
        ("claude-cli", "claude-sonnet-4-6"),
        ("claude-cli", "claude-haiku-4-5"),
        false,
    );
    assert_parity_with_baseline("claude-diff", &view_cc_diff, &baseline, "model_agreed", "Model agreed");
    let evs_cc = ledger.read_session(&sid_cc_diff).unwrap();
    assert!(evs_cc.iter().any(|e| e.kind == event_kinds::PROOF_VERIFICATION && e.payload["independence"] == "different_model" && e.payload["verdict"] == "accepted"));
    assert!(!evs_cc.iter().any(|e| e.kind == "verifier.cli_start"));
    let vrf_trace = claude_cli.read_verifier_trace();
    let vrf_tools: BTreeSet<String> = vrf_trace["tools"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect();
    let expected_7: BTreeSet<String> = VERIFIER_MCP_TOOL_IDS.iter().map(|s| s.to_string()).collect();
    assert_eq!(vrf_tools, expected_7, "Claude verifier must expose strictly 7 tools");
    let vrf_sympy = vrf_trace["calls"].as_array().unwrap().iter().find(|c| c["tool"] == "sympy_eval").expect("verifier sympy_eval call");
    let vrf_sympy_body: Value = serde_json::from_str(vrf_sympy["text"].as_str().unwrap()).unwrap();
    assert!(vrf_sympy_body.get("error").is_none(), "verifier sympy_eval must evaluate without error: {vrf_sympy_body}");
    assert_eq!(vrf_sympy_body["process"], "verifier");

    // 3. Claude CLI Solver + Claude CLI Verifier (SameModel + waiver criterion).
    let (sid_cc_same, view_cc_same) = run_solve_route(
        port,
        &tok,
        "toy-claude-same",
        ("claude-cli", "claude-sonnet-4-6"),
        ("claude-cli", "claude-sonnet-4-6"),
        true,
    );
    assert_parity_with_baseline("claude-same", &view_cc_same, &baseline, "model_agreed_same_model", "Model agreed (same model)");
    let evs_cc_same = ledger.read_session(&sid_cc_same).unwrap();
    assert!(evs_cc_same.iter().any(|e| e.kind == event_kinds::PROOF_VERIFICATION && e.payload["independence"] == "same_model"));

    // 4. Antigravity Solver + Antigravity Verifier (DifferentModel) enforcing .agents/mcp_config.json enabledTools == 7.
    let (sid_agy_diff, view_agy_diff) = run_solve_route(
        port,
        &tok,
        "toy-agy-diff",
        ("antigravity", "gemini-3.8-flash-medium"),
        ("antigravity", "claude-opus-5-5-medium"),
        false,
    );
    assert_parity_with_baseline("agy-diff", &view_agy_diff, &baseline, "model_agreed", "Model agreed");
    let agy_vrf_mcp: Value = serde_json::from_str(&agy_cli.read("verifier_mcp_copy.json").unwrap()).unwrap();
    let agy_env = &agy_vrf_mcp["mcpServers"]["core"]["env"];
    assert_eq!(agy_env["CORE_SOLVE_ROLE"], "verifier");
    assert_eq!(agy_env["CORE_TOOL_PROFILE"], PROFILE_SOLVE_V1);
    assert!(agy_env["CORE_VERIFIER_SCRATCH"].as_str().unwrap().contains(&verifier_sandbox_id(&sid_agy_diff)));
    let enabled_agy: BTreeSet<String> = agy_vrf_mcp["mcpServers"]["core"]["enabledTools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    assert_eq!(enabled_agy, expected_7);

    // 5. Cross-CLI (`claude-cli` Solver + `antigravity` Verifier -> `different_provider`).
    let (sid_cross_cli, view_cross_cli) = run_solve_route(
        port,
        &tok,
        "toy-cross-cli",
        ("claude-cli", "claude-sonnet-4-6"),
        ("antigravity", "gemini-3.8-flash-medium"),
        false,
    );
    assert_parity_with_baseline("cross-cli", &view_cross_cli, &baseline, "model_agreed", "Model agreed");
    assert!(ledger.read_session(&sid_cross_cli).unwrap().iter().any(|e| e.kind == event_kinds::PROOF_VERIFICATION && e.payload["independence"] == "different_provider"));

    // 6. Cross-route: In-core ChatGPT/OpenAI Solver + Claude CLI Verifier via DesktopSolveHostHooks.
    let (sid_incore_cli, view_incore_cli) = run_solve_route(
        port,
        &tok,
        "toy-incore-plus-cli",
        ("openai", "gpt-4.1"),
        ("claude-cli", "claude-haiku-4-5"),
        false,
    );
    assert_parity_with_baseline("incore+cli", &view_incore_cli, &baseline, "model_agreed", "Model agreed");
    assert!(ledger.read_session(&sid_incore_cli).unwrap().iter().any(|e| e.kind == event_kinds::PROOF_VERIFICATION && e.payload["independence"] == "different_provider"));

    // Sidebar must never expose `-vrf` / `verifier:` audit sessions.
    let (_, sidebar) = get_json(port, &tok, "/api/sessions");
    let listed: Vec<&str> = sidebar["sessions"].as_array().unwrap().iter().filter_map(|s| s["id"].as_str()).collect();
    assert!(!listed.iter().any(|id| id.contains("-vrf") || id.starts_with("verifier:")), "{listed:?}");

    srv.shutdown();
    openai_mock.shutdown();
}

#[cfg(windows)]
#[test]
fn cli_wp1_trivial_check_rejected_and_verifier_mcp_refuses_trivial_citation() {
    let _guard = APPCONTAINER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_env_auth();
    clear_agy_env_auth();
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (py, worker) = resolve_math_runtime();
    let core_exe = resolve_real_core_exe();
    let claude_cli = McpCliHandle::new(tmp.path(), "mcp-wp1", false);
    // Solver records trivial lhs == lhs identity check, then manual CLI verifier cites that trivial check and must fail, then inspects real step.
    claude_cli.set_solver_plan(&[
        format!("CALL sympy_eval {}", json!({ "code": "import sympy as sp\nx = sp.Symbol('x', real=True)\ne_lhs = (x + 1)**2\nsave_expr('lhs', e_lhs)\nresult = e_lhs" })),
        format!("CALL step_record {}", json!({
            "entry_type": "symbolic_computation",
            "summary": "Tautological identity check lhs == lhs",
            "details": "Attempts vacuous self-comparison.",
            "depends_on": [],
            "tool_call_refs": ["__LAST_CALL_REF__"],
            "claims": [{ "form": "equation", "lhs": "lhs@1", "rhs": "lhs@1", "relation": "eq" }]
        })),
        format!("CALL check_run {}", json!({ "entry_id": "__STEP_0__", "check": "identity_symbolic", "claim_index": 0 })),
        "FINAL_TEXT Recorded tautological step.".into(),
    ]);
    claude_cli.set_verifier_plan(&[
        "EXPECT_VERIFIER_TOOLS".into(),
        "CALL ledger_query {}".into(),
        format!("CALL check_run {}", json!({ "entry_id": "__TARGET_0__", "check": "identity_symbolic", "claim_index": 0 })),
        format!("CALL_EXPECT_ERR report_verdict {}", json!({
            "verdicts": [{ "entry_id": "__TARGET_0__", "verdict": "accepted", "summary": "Should reject trivial check.", "checks_cited": ["__LAST_CHECK_ID__"] }]
        })),
        format!("CALL report_verdict {}", json!({
            "verdicts": [{ "entry_id": "__TARGET_0__", "verdict": "rejected", "summary": "Rejected tautological self-comparison.", "issues": [{ "severity": "blocker", "message": "Vacuous lhs == lhs." }], "checks_cited": [] }]
        })),
        "FINAL_TEXT WP1 trivial check enforced cleanly.".into(),
    ]);

    let mut cfg = test_cfg(&data, None, None, None);
    cfg.python = Some(py);
    cfg.worker_script = Some(worker);
    cfg.core_exe = Some(core_exe);
    cfg.claude_exe = Some(claude_cli.exe.clone());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let (_, created) = post_json(port, &tok, "/api/sessions", &json!({ "mode": "solve", "provider": "claude-cli", "model": "claude-sonnet-4-6" }));
    let sid = created["id"].as_str().unwrap().to_string();
    let mut setup = toy_setup_body(("claude-cli", "claude-sonnet-4-6"), ("claude-cli", "claude-haiku-4-5"), false);
    setup["review"] = json!("prose_only");
    let (st_s, _) = post_json(port, &tok, &format!("/api/sessions/{sid}/solve/setup"), &setup);
    assert_eq!(st_s, 200);
    let (st_go, _) = post_json(port, &tok, &format!("/api/sessions/{sid}/solve/continue"), &json!({}));
    assert_eq!(st_go, 202);

    let ledger = Ledger::open(&data).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    while std::time::Instant::now() < deadline {
        let (_, view_cur) = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
        let running = view_cur["run_state"]["running"].as_bool().unwrap_or(true);
        if !running && ledger.read_session(&sid).unwrap().iter().any(|e| e.kind == event_kinds::SOLVE_CHECK) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let all_evs = ledger.read_session(&sid).unwrap();
    let chk_ev = all_evs.iter().find(|e| e.kind == event_kinds::SOLVE_CHECK).unwrap_or_else(|| {
        panic!(
            "solve.check missing; events={:#?}; solver_trace={:?}; argv={:?}; stdin={:?}",
            all_evs,
            std::fs::read_to_string(claude_cli.dir.join("solver_trace.json")),
            claude_cli.read("argv.txt"),
            claude_cli.read("stdin.txt"),
        )
    });
    assert_eq!(chk_ev.payload["outcome"], "trivial", "WP1 must mark lhs == lhs check as trivial: {chk_ev:?}");
    let step_eid = chk_ev.payload["entry_id"].as_str().unwrap().to_string();

    let (st_rev, rev_res) = post_json(port, &tok, &format!("/api/sessions/{sid}/solve/review"), &json!({ "entry_id": step_eid, "verifier": { "provider": "claude-cli", "model": "claude-haiku-4-5" } }));
    assert_eq!(st_rev, 200, "{rev_res}");
    assert_eq!(rev_res["outcome"]["verdicts"][0]["verdict"], "rejected", "{rev_res}");
    assert_eq!(rev_res["outcome"]["independence"], "different_model", "{rev_res}");
    let vrf_trace = claude_cli.read_verifier_trace();
    assert!(vrf_trace["calls"].as_array().unwrap().iter().any(|c| c["tool"] == "report_verdict" && c["is_error"] == true));
    let (_, view) = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(view["result_sheet"]["done"], false);
    assert_eq!(view["result_sheet"]["status"], "not_done");
    srv.shutdown();
}
