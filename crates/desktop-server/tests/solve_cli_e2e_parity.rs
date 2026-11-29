//! End-to-end Solve `#22` parity tests: `claude-cli` & `antigravity` as full Solve Verifiers
//! alongside CLI and API Solvers (`#22` requirements: Setup picker persistence, `/solve/prefill`,
//! `CORE_SOLVE_ROLE=verifier`, `<sid>-vrf` sandbox isolation, 7-tool Antigravity/Claude allowlists,
//! cross-provider independence, post-CLI review launch, and manual `POST /solve/review`).

#[cfg(windows)]
mod cli_support;
mod common;

#[cfg(windows)]
use cli_route::core_tools::{core_tool_set_for_profile, core_verifier_tool_set};
#[cfg(windows)]
use cli_route::testkit::FakeCli;
#[cfg(windows)]
use cli_support::{agy_init, agy_result, agy_step, clear_agy_env_auth, clear_env_auth, CliHarness};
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
use research_tools::solve_verifier_core::{EVENT_VERIFIER_INCOMPLETE, VERIFIER_MCP_TOOL_IDS};
#[cfg(windows)]
use research_tools::tool_profile::PROFILE_SOLVE_V1;
#[cfg(windows)]
use research_tools::ResearchEnv;
#[cfg(windows)]
use serde_json::{json, Value};
#[cfg(windows)]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
fn parse_body(raw: &[u8]) -> Value {
    serde_json::from_slice(raw).unwrap_or_else(|e| panic!("invalid json ({e}): {}", String::from_utf8_lossy(raw)))
}

#[cfg(windows)]
fn setup_body(solver: (&str, &str), verifier: (&str, &str), review: &str) -> Value {
    json!({
        "statement": "Prove (x+1)^2 = x^2 + 2x + 1",
        "task_kind": "prove",
        "target": { "description": "identity", "form": "proof" },
        "done": [],
        "conventions": "",
        "symbols": [],
        "dimensions": {},
        "assumptions": [],
        "roles": {
            "solver": { "provider": solver.0, "model": solver.1 },
            "verifier": { "provider": verifier.0, "model": verifier.1 }
        },
        "budgets": {
            "max_model_calls": 60, "max_wall_minutes": 30,
            "max_model_calls_per_leg": 48, "max_review_loops": 6, "max_gate_bounces": 3
        },
        "review": review,
        "tool_profile": "solve/1",
        "ask_before_running": false
    })
}

#[cfg(windows)]
fn claude_solve_init_and_done(tools: Vec<String>, text: &str) -> Vec<String> {
    vec![
        json!({
            "type": "system", "subtype": "init", "tools": tools,
            "mcp_servers": [{ "name": "core", "status": "connected" }],
            "model": "claude-sonnet", "claude_code_version": "2.1.318",
            "apiKeySource": "none", "session_id": "cli-e2e"
        }).to_string(),
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } }).to_string(),
        json!({ "type": "result", "subtype": "success", "is_error": false, "result": text, "num_turns": 1, "duration_ms": 5 }).to_string(),
    ]
}

#[cfg(windows)]
fn agy_verifier_script(tools: &[String], text: &str) -> Vec<String> {
    let eager: Vec<String> = tools.iter().map(|t| format!("mcp_core_{t}")).collect();
    vec![
        agy_init(&eager, "request-review"),
        agy_step(0, "DONE", "CORTEX_STEP_TYPE_PLANNER_RESPONSE", json!({ "planner_response": { "response": text } })),
        agy_result("success", text),
    ]
}

#[cfg(windows)]
fn wait_until(desc: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for: {desc}");
}

#[cfg(windows)]
#[test]
fn cli_verifiers_claude_and_antigravity_prefill_setup_and_fail_closed_when_disconnected() {
    clear_env_auth();
    clear_agy_env_auth();
    let tmp = tempfile::TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let fake_claude = FakeCli::new(tmp.path(), "claude-bin");
    let fake_agy = FakeCli::new_agy(tmp.path(), "agy-bin");
    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake_claude.exe.clone());
    cfg.agy_exe = Some(fake_agy.exe.clone());
    cfg.core_exe = Some(fake_claude.exe.clone());

    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let hdrs = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let (_, _, raw_s) = raw_http(
        port,
        "POST",
        "/api/sessions",
        &hdrs,
        br#"{"mode":"solve","provider":"claude-cli","model":"claude-sonnet-4-6"}"#,
    );
    let sid = parse_body(&raw_s)["id"].as_str().unwrap().to_string();

    for (solver, verifier, expected_transport) in [
        (("claude-cli", "claude-sonnet-4-6"), ("claude-cli", "claude-haiku-4-5"), "claude_cli"),
        (("claude-cli", "claude-sonnet-4-6"), ("claude-cli", "claude-sonnet-4-6"), "claude_cli"),
        (("claude-cli", "claude-sonnet-4-6"), ("antigravity", "gemini-3.8-flash-medium"), "antigravity_cli"),
        (("antigravity", "gemini-3.8-flash-medium"), ("antigravity", "claude-opus-5-5-medium"), "antigravity_cli"),
    ] {
        let body = serde_json::to_vec(&json!({
            "statement": "Solve identity",
            "solver": { "provider": solver.0, "model": solver.1 },
            "verifier": { "provider": verifier.0, "model": verifier.1 }
        }))
        .unwrap();
        let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/prefill"), &hdrs, &body);
        assert_eq!(st, 200);
        let p = parse_body(&raw);
        assert_eq!(p["cli_review"]["cli_helper_rejected"], false, "{p}");
        assert_eq!(p["cli_review"]["automatic_review_available"], true, "{p}");
        assert_eq!(p["cli_review"]["verifier_transport"], expected_transport, "{p}");
        assert_eq!(p["cli_review"]["verifier"]["provider"], verifier.0, "{p}");
        assert_eq!(p["cli_review"]["notice"], Value::Null, "{p}");
    }

    // Persist CLI Verifier in setup and verify reopened session retains roles.verifier.
    let setup = serde_json::to_vec(&setup_body(("claude-cli", "claude-sonnet-4-6"), ("antigravity", "gemini-3.8-flash-medium"), "all")).unwrap();
    let (st_setup, _, _) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/setup"), &hdrs, &setup);
    assert_eq!(st_setup, 200);
    let (st_view, _, raw_view) = raw_http(port, "GET", &format!("/api/sessions/{sid}/solve/view"), &hdrs, b"");
    assert_eq!(st_view, 200);
    let view = parse_body(&raw_view);
    assert_eq!(view["setup"]["roles"]["solver"]["provider"], "claude-cli");
    assert_eq!(view["setup"]["roles"]["verifier"]["provider"], "antigravity");
    assert_eq!(view["cli_review"]["verifier_transport"], "antigravity_cli");
    srv.shutdown();

    // When Antigravity CLI is disconnected, resolve_solve_verifier fails closed (400) for antigravity.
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
fn cross_cli_solver_plus_antigravity_verifier_and_manual_claude_review_enforce_sandbox_and_7_tools() {
    clear_env_auth();
    clear_agy_env_auth();
    let fake_agy = FakeCli::new_agy(std::env::temp_dir().as_path(), &format!("e2e-agy-{}", std::process::id()));
    let agy_exe = fake_agy.exe.clone();

    let h = CliHarness::start_with(|cfg| {
        cfg.agy_exe = Some(agy_exe);
    });
    let solver_tools: Vec<String> = core_tool_set_for_profile(Arc::new(ResearchEnv::new(&h.data)), PROFILE_SOLVE_V1)
        .unwrap()
        .defs
        .into_iter()
        .map(|d| format!("mcp__core__{}", d.id))
        .collect();
    assert_eq!(solver_tools.len(), 17);
    h.fake.script(&claude_solve_init_and_done(solver_tools, "Derived identity cleanly."));

    let vrf_tools: Vec<String> = core_verifier_tool_set(Arc::new(ResearchEnv::new(&h.data)))
        .unwrap()
        .defs
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(vrf_tools.len(), 7);
    fake_agy.script(&agy_verifier_script(&vrf_tools, "Verifier inspected step."));

    // Create CLI Solve session with Claude Solver + Antigravity Verifier (`DifferentProvider`).
    let (st_c, created) = h.post(
        "/api/sessions",
        &json!({ "mode": "solve", "title": "cli-vrf", "provider": "claude-cli", "model": "claude-sonnet-4-6" }),
    );
    assert_eq!(st_c, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_string();

    let (st_s, s_res) = h.post(
        &format!("/api/sessions/{sid}/solve/setup"),
        &setup_body(("claude-cli", "claude-sonnet-4-6"), ("antigravity", "gemini-3.8-flash-medium"), "all"),
    );
    assert_eq!(st_s, 200, "{s_res}");

    // Seed an unchecked prose step `e-1` so post-CLI review selects and launches Verifier on `e-1`.
    let ledger = Ledger::open(&h.data).unwrap();
    ledger
        .append_with_hash(
            &sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-1",
                "entry_type": "derivation",
                "summary": "Unchecked derivation step",
                "details": "Expansion details.",
                "depends_on": []
            }),
        )
        .unwrap();

    let mut sse = h.sse(&sid);
    let (st_cont, cont_res) = h.post(&format!("/api/sessions/{sid}/solve/continue"), &json!({}));
    assert_eq!(st_cont, 202, "{cont_res}");
    sse.wait_turn_end(Duration::from_secs(20)).expect("solve continue turn_complete");
    drop(sse);

    // Wait for `verifier.request` and verify BOTH FakeClis ran with strict tool & sandbox separation!
    wait_until("verifier.request recorded", || {
        ledger
            .read_session(&sid)
            .unwrap()
            .iter()
            .any(|e| e.kind == "verifier.request")
    });
    let agy_mcp = fake_agy.read("mcp_copy.json").expect("antigravity verifier mcp_copy.json");
    let agy_cfg: Value = serde_json::from_str(&agy_mcp).unwrap();
    let core_env = &agy_cfg["mcpServers"]["core"]["env"];
    assert_eq!(core_env["CORE_SOLVE_ROLE"], "verifier");
    assert_eq!(core_env["CORE_TOOL_PROFILE"], PROFILE_SOLVE_V1);
    assert_eq!(core_env["CORE_VERIFIER_PROVIDER"], "antigravity");
    assert_eq!(core_env["CORE_VERIFIER_MODEL"], "gemini-3.8-flash-medium");
    assert_eq!(core_env["CORE_VERIFIER_TARGETS"], "[\"e-1\"]");

    let expected_vrf_sid = verifier_sandbox_id(&sid);
    assert!(
        core_env["CORE_VERIFIER_SCRATCH"]
            .as_str()
            .is_some_and(|p| p.contains(&expected_vrf_sid)),
        "expected isolated <sid>-vrf scratch dir, got: {}",
        core_env["CORE_VERIFIER_SCRATCH"]
    );
    let enabled_tools: BTreeSet<String> = agy_cfg["mcpServers"]["core"]["enabledTools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let expected_enabled: BTreeSet<String> = VERIFIER_MCP_TOOL_IDS.iter().map(|s| s.to_string()).collect();
    assert_eq!(enabled_tools, expected_enabled, "Antigravity verifier must expose ONLY the 7 verifier tools");

    // Verify main session chat & route are NOT polluted by CLI Verifier transcript!
    let evs = ledger.read_session(&sid).unwrap();
    assert!(evs.iter().any(|e| e.kind == "verifier.request"));
    assert!(evs.iter().any(|e| e.kind == EVENT_VERIFIER_INCOMPLETE));
    assert!(!evs.iter().any(|e| e.kind == "verifier.cli_start"), "cli stdout must stay in audit session");
    let (_, sess) = h.get(&format!("/api/sessions/{sid}"));
    let sidebar = h.get("/api/sessions");
    let listed_ids: Vec<&str> = sidebar.1["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert!(!listed_ids.iter().any(|id| id.contains("-vrf") || id.starts_with("verifier:")), "audit session must stay hidden from sidebar: {listed_ids:?}");
    let _ = sess;

    // Also test manual `POST /solve/review` targeting `claude-cli` Verifier (7 mcp__core__* tools).
    let claude_vrf_tools: Vec<String> = vrf_tools.iter().map(|t| format!("mcp__core__{t}")).collect();
    h.fake.script(&claude_solve_init_and_done(claude_vrf_tools, "Claude verifier finished."));
    let (st_rev, rev_res) = h.post(
        &format!("/api/sessions/{sid}/solve/review"),
        &json!({ "entry_id": "e-1", "verifier": { "provider": "claude-cli", "model": "claude-haiku-4-5" } }),
    );
    assert_eq!(st_rev, 200, "{rev_res}");
    assert_eq!(rev_res["ok"], true);
    assert_eq!(rev_res["outcome"]["independence"], "different_model");
    let claude_mcp = h.fake.read("mcp_copy.json").expect("claude verifier mcp_copy.json");
    let claude_cfg: Value = serde_json::from_str(&claude_mcp).unwrap();
    assert_eq!(claude_cfg["mcpServers"]["core"]["env"]["CORE_SOLVE_ROLE"], "verifier");
    assert_eq!(claude_cfg["mcpServers"]["core"]["env"]["CORE_VERIFIER_PROVIDER"], "claude-cli");

    let _ = std::fs::remove_dir_all(&fake_agy.dir);
}

#[cfg(windows)]
#[test]
fn antigravity_solver_plus_antigravity_verifier_manual_review_respects_independence_and_sandbox() {
    clear_env_auth();
    clear_agy_env_auth();
    let h = CliHarness::start_agy();
    let vrf_tools: Vec<String> = core_verifier_tool_set(Arc::new(ResearchEnv::new(&h.data)))
        .unwrap()
        .defs
        .into_iter()
        .map(|d| d.id)
        .collect();
    h.fake.script(&agy_verifier_script(&vrf_tools, "Antigravity same/diff verifier."));

    let (st_c, created) = h.post(
        "/api/sessions",
        &json!({ "mode": "solve", "title": "agy-vrf", "provider": "antigravity", "model": "gemini-3.8-flash-medium" }),
    );
    assert_eq!(st_c, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_string();

    let (st_s, s_res) = h.post(
        &format!("/api/sessions/{sid}/solve/setup"),
        &setup_body(("antigravity", "gemini-3.8-flash-medium"), ("antigravity", "claude-opus-5-5-medium"), "prose_only"),
    );
    assert_eq!(st_s, 200, "{s_res}");

    let ledger = Ledger::open(&h.data).unwrap();
    ledger
        .append_with_hash(
            &sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-1",
                "entry_type": "derivation",
                "summary": "Agy step",
                "details": "Details",
                "depends_on": []
            }),
        )
        .unwrap();

    // Distinct model inside Antigravity -> `different_model` independence.
    let (st_r1, r1) = h.post(&format!("/api/sessions/{sid}/solve/review"), &json!({ "entry_id": "e-1" }));
    assert_eq!(st_r1, 200, "{r1}");
    assert_eq!(r1["outcome"]["independence"], "different_model");

    // SameModel override inside Antigravity -> `same_model`.
    let (st_r2, r2) = h.post(
        &format!("/api/sessions/{sid}/solve/review"),
        &json!({ "entry_id": "e-1", "verifier": { "provider": "antigravity", "model": "gemini-3.8-flash-medium" } }),
    );
    assert_eq!(st_r2, 200, "{r2}");
    assert_eq!(r2["outcome"]["independence"], "same_model");

    let agy_mcp = h.fake.read("mcp_copy.json").expect("agy mcp_copy.json");
    let agy_cfg: Value = serde_json::from_str(&agy_mcp).unwrap();
    assert_eq!(agy_cfg["mcpServers"]["core"]["env"]["CORE_SOLVE_ROLE"], "verifier");
    let expected_enabled: BTreeSet<String> = VERIFIER_MCP_TOOL_IDS.iter().map(|s| s.to_string()).collect();
    let enabled: BTreeSet<String> = agy_cfg["mcpServers"]["core"]["enabledTools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    assert_eq!(enabled, expected_enabled);
}
