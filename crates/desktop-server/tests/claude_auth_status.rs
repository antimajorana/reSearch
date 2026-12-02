//! Integration tests for M11 (authenticated Claude Code status check + persisted turn auth
//! failures across restarts) and M12 (session.abort detail pin test).

mod common;

use cli_route::testkit::FakeCli;
use cli_route::TurnEnd;
use common::{raw_http, test_cfg};
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::cli_turn::{record_cli_turn_auth, CliRouteKind};
use desktop_server::connections::{claude_status, handle_connections};
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::DesktopState;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;

fn make_state(data_dir: &Path, claude_exe: &Path) -> DesktopState {
    let mut cfg = test_cfg(data_dir, None, None, None);
    cfg.claude_exe = Some(claude_exe.to_path_buf());
    cfg.connection_env = Some(BTreeMap::new());
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    DesktopState::new(cfg, AuthGuard::new(1).unwrap(), Arc::new(SseHub::new()), chatgpt)
}

#[test]
fn m11_claude_status_checks_auth_status_logged_in_and_refresh_clears_cache() {
    let tmp = TempDir::new().unwrap();

    // 1. Logged out (`auth status --json` prints {"loggedIn":false}) -> connected: false.
    let logged_out = FakeCli::new(tmp.path(), "claude-logged-out");
    logged_out.write("auth_status.json", r#"{"loggedIn":false,"authMethod":"none"}"#);
    logged_out.write("auth_exit_code.txt", "1");
    let st_out = make_state(&tmp.path().join("data-out"), &logged_out.exe);
    let res_out = claude_status(&st_out);
    assert!(!res_out.connected, "logged-out Claude must not be connected: {}", res_out.status);
    assert!(res_out.status.contains("not signed in"), "{}", res_out.status);
    assert!(res_out.how_to.as_deref().is_some_and(|h| h.contains("/login")), "{:?}", res_out.how_to);
    assert_eq!(res_out.version.as_deref(), Some("2.1.318"));

    // 2. Version-only stub / failing `auth status` -> connected: false (fail-closed).
    let version_only = FakeCli::new(tmp.path(), "claude-version-only");
    version_only.write("auth_status.json", "unknown command: auth");
    version_only.write("auth_exit_code.txt", "1");
    let st_stub = make_state(&tmp.path().join("data-stub"), &version_only.exe);
    let res_stub = claude_status(&st_stub);
    assert!(!res_stub.connected, "unverified auth status must not report connected: {}", res_stub.status);
    assert!(res_stub.status.contains("could not be verified"), "{}", res_stub.status);

    // 3. Logged in (FakeCli default) -> connected: true; refresh=1 invalidates cache.
    let logged_in = FakeCli::new(tmp.path(), "claude-logged-in");
    logged_in.write(
        "auth_status.json",
        r#"{"loggedIn":true,"authMethod":"claude.ai","email":"physicist@example.org","subscriptionType":"max"}"#,
    );
    let st_in = make_state(&tmp.path().join("data-in"), &logged_in.exe);
    let res_in = claude_status(&st_in);
    assert!(res_in.connected, "logged-in Claude must be connected: {}", res_in.status);
    assert!(res_in.status.contains("signed in") && res_in.status.contains("2.1.318"), "{}", res_in.status);

    // Change auth status to logged out: cached call stays true until refresh=1 clears cache.
    logged_in.write("auth_status.json", r#"{"loggedIn":false,"authMethod":"none"}"#);
    assert!(claude_status(&st_in).connected, "expected 30s TTL cache hit before refresh");
    let mut q = HashMap::new();
    q.insert("refresh".to_string(), "1".to_string());
    let (code, body) = handle_connections(&st_in, &q).unwrap();
    assert_eq!(code, 200);
    let claude = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "claude-cli")
        .unwrap();
    assert_eq!(claude["connected"], false, "refresh=1 must invalidate claude_auth_cache: {claude}");
}

#[test]
fn m11_persisted_turn_auth_error_survives_restart_and_clears_on_completed_turn() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data-persist");
    let fake = FakeCli::new(tmp.path(), "claude-persist");

    let state = make_state(&data, &fake.exe);
    assert!(claude_status(&state).connected);
    assert!(
        !data.join("cli-auth-state.json").exists(),
        "GET/status probe must not write cli-auth-state.json (H4)"
    );

    // A turn that aborts with an auth error persists the failure to disk.
    record_cli_turn_auth(
        &state,
        CliRouteKind::Claude,
        &TurnEnd::Aborted("Not logged in · Please run /login".to_string()),
    );
    assert!(data.join("cli-auth-state.json").exists(), "expected persisted cli-auth-state.json");
    assert!(!claude_status(&state).connected);

    // Simulated app restart: a fresh DesktopState on the same data_dir immediately reads it.
    let restarted = make_state(&data, &fake.exe);
    let st = claude_status(&restarted);
    assert!(!st.connected, "persisted auth error must survive restart: {}", st.status);
    assert!(st.status.contains("Not logged in"), "{}", st.status);

    // A subsequent completed turn clears the persisted error and removes the file.
    record_cli_turn_auth(
        &restarted,
        CliRouteKind::Claude,
        &TurnEnd::Completed { exit_code: Some(0), init_verified: true },
    );
    assert!(!data.join("cli-auth-state.json").exists(), "clearing errors should remove cli-auth-state.json");
    assert!(claude_status(&restarted).connected);
}

#[test]
fn m12_session_abort_detail_surfaces_in_solve_view_and_session_endpoint() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data-m12");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let sid = "s-m12-abort-pin";

    let hdrs = [("X-ReSearch-Token", tok.as_str())];
    let create_body = serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap();
    let (create_st, _, create_raw) = raw_http(port, "POST", "/api/sessions", &hdrs, &create_body);
    assert_eq!(create_st, 200, "create solve session failed: {}", String::from_utf8_lossy(&create_raw));

    let ledger = Ledger::open(&data).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Compute $\\int_0^1 x^2\\,dx$",
                "task_kind": "calculate",
                "target": { "description": "closed form", "form": "closed_form" },
                "done": [],
                "conventions": "",
                "symbols": [],
                "dimensions": {},
                "assumptions": [],
                "sources": [],
                "roles": {
                    "solver": { "provider": "claude-cli", "model": "sonnet" },
                    "verifier": { "provider": "", "model": "" }
                },
                "budgets": {
                    "max_model_calls": 24,
                    "max_wall_minutes": 10,
                    "max_model_calls_per_leg": 16,
                    "max_review_loops": 2,
                    "max_gate_bounces": 3
                },
                "review": "final_only",
                "tool_profile": "solve/1",
                "math_sha256": "0".repeat(64)
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "session.start",
            1,
            &json!({ "route": "claude-code-cli", "provider": "claude-cli", "model": "sonnet" }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "session.abort",
            1,
            &json!({ "reason": "Not logged in · Please run /login" }),
        )
        .unwrap();

    let (st, _, raw) = raw_http(
        port,
        "GET",
        &format!("/api/sessions/{sid}/solve/view"),
        &hdrs,
        b"",
    );
    assert_eq!(st, 200, "GET solve/view failed ({st}): {}", String::from_utf8_lossy(&raw));
    let view: Value = serde_json::from_slice(&raw).expect("solve view JSON");
    assert_eq!(view["run_state"]["state"], "interrupted", "{view}");
    assert_eq!(
        view["run_state"]["detail"],
        "Not logged in · Please run /login",
        "expected specific abort detail, got: {view}"
    );
    srv.shutdown();
}
