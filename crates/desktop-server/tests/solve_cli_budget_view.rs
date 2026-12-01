//! Integration tests for Bugs N2, N3, N4, N5 in `desktop-server`:
//! - (a) N3: Antigravity CLI turn calls align between Solve RunBar (`model_calls_used`) and
//!   TopBar usage (`SessionUsageProjection` / `GET /api/usage`) both in flight and after `cli.result`.
//! - (b) N4: `session.abort` surfaces `run_state.state == "interrupted"` and `run_state.detail`
//!   in `GET /api/sessions/{id}/solve/view`.
//! - (c) N5: `claude_status` / `agy_status` report `connected: false` on stored auth errors and
//!   failed `--version` probes, and recover once auth errors are cleared.
//! - (d) N2: Antigravity `cli.init` with `builtin_tools` surfaces `confinement_note` in
//!   `GET /api/sessions/{id}/solve/view`.

mod common;

use cli_route::testkit::FakeCli;
use common::{raw_http, test_cfg};
use desktop_server::antigravity::agy_status;
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::connections::claude_status;
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::{DesktopState, SessionMeta, ANTIGRAVITY_ROUTE};
use desktop_server::usage_stats::summarize_session_usage;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use tempfile::TempDir;

fn minimal_solve_setup(provider: &str, model: &str) -> Value {
    json!({
        "revision": 1,
        "statement": "Compute $\\int_0^1 x^2\\,dx$",
        "task_kind": "calculate",
        "target": { "description": "closed form", "form": "closed_form" },
        "done": [],
        "conventions": "real x",
        "symbols": [{ "name": "x", "assumptions": ["real"] }],
        "dimensions": {},
        "assumptions": [],
        "sources": [],
        "roles": {
            "solver": { "provider": provider, "model": model },
            "verifier": { "provider": "", "model": "" }
        },
        "budgets": {
            "max_model_calls": 24,
            "max_wall_minutes": 10,
            "max_model_calls_per_leg": 16,
            "max_review_loops": 2,
            "max_gate_bounces": 2
        },
        "review": "final_only",
        "tool_profile": "solve/1",
        "math_sha256": "0".repeat(64)
    })
}

fn create_solve_session(port: u16, tok: &str, sid: &str) {
    let hdrs = [("X-ReSearch-Token", tok)];
    let body = serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &hdrs, &body);
    assert_eq!(st, 200, "create solve session failed: {}", String::from_utf8_lossy(&raw));
}

fn get_json(port: u16, tok: &str, path: &str) -> Value {
    let hdrs = [("X-ReSearch-Token", tok)];
    let (st, _, raw) = raw_http(port, "GET", path, &hdrs, b"");
    assert_eq!(st, 200, "GET {path} failed ({st}): {}", String::from_utf8_lossy(&raw));
    serde_json::from_slice(&raw).expect("valid json")
}

#[test]
fn antigravity_cli_calls_align_between_solve_run_state_and_usage_projection() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let sid = "s-agy-budget";
    create_solve_session(port, &tok, sid);

    let ledger = Ledger::open(&data).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &minimal_solve_setup("antigravity", "gemini-4-neon-medium"),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "session.start",
            1,
            &json!({
                "route": "antigravity",
                "provider": "antigravity",
                "model": "gemini-4-neon-medium",
                "tool_profile": "solve/1"
            }),
        )
        .unwrap();
    for i in 1..=3 {
        ledger
            .append_with_hash(
                sid,
                "model.tool_use",
                1,
                &json!({ "id": format!("step-{i}"), "name": "mcp_core_sympy_eval", "input": {} }),
            )
            .unwrap();
    }

    // In-flight before cli.result: RunBar and usage both show 3 calls.
    let inflight_view = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(inflight_view["run_state"]["model_calls_used"], 3, "{inflight_view}");
    let inflight_usage = get_json(port, &tok, &format!("/api/usage?session_id={sid}"));
    assert_eq!(inflight_usage["session"]["calls"], 3, "{inflight_usage}");

    // Terminal cli.result with num_turns: 1 must settle to max(1, 3 + 1) = 4 on both surfaces.
    ledger
        .append_with_hash(
            sid,
            "cli.result",
            1,
            &json!({ "status": "SUCCESS", "is_error": false, "num_turns": 1, "result": "1/3" }),
        )
        .unwrap();

    let view = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(view["run_state"]["model_calls_used"], 4, "{view}");
    assert_eq!(view["run_state"]["model_calls_breakdown"]["solver"], 4, "{view}");

    let usage = get_json(port, &tok, &format!("/api/usage?session_id={sid}"));
    assert_eq!(usage["session"]["calls"], 4, "{usage}");

    let events = ledger.read_session(sid).unwrap();
    let meta = SessionMeta {
        id: sid.into(),
        route: Some(ANTIGRAVITY_ROUTE.into()),
        ..Default::default()
    };
    let summary = summarize_session_usage(sid, Some(&meta), &events);
    assert_eq!(summary.bucket.calls, 4);

    srv.shutdown();
}

#[test]
fn claude_abort_reason_surfaces_in_solve_view_run_state_detail() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let sid = "s-claude-abort";
    create_solve_session(port, &tok, sid);

    let ledger = Ledger::open(&data).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &minimal_solve_setup("claude-cli", "sonnet"),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "session.start",
            1,
            &json!({
                "route": "claude-code-cli",
                "provider": "claude-cli",
                "model": "sonnet",
                "tool_profile": "solve/1"
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "session.abort",
            1,
            &json!({ "reason": "Failed to authenticate: OAuth session expired" }),
        )
        .unwrap();

    let view = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(view["run_state"]["state"], "interrupted", "{view}");
    let detail = view["run_state"]["detail"].as_str().unwrap_or("");
    assert!(detail.contains("Failed to authenticate"), "expected abort detail, got: {view}");

    // A subsequent resumed leg clears the previous abort detail.
    ledger
        .append_with_hash(
            sid,
            "session.resume",
            1,
            &json!({ "route": "claude-code-cli", "provider": "claude-cli", "model": "sonnet" }),
        )
        .unwrap();
    ledger
        .append_with_hash(sid, "session.end", 1, &json!({ "stop_reason": "end_turn" }))
        .unwrap();
    let view_after = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert!(view_after["run_state"]["detail"].is_null(), "{view_after}");

    srv.shutdown();
}

#[test]
fn cli_status_reports_disconnected_on_auth_error_and_version_probe_failure() {
    let tmp = TempDir::new().unwrap();
    let fake_claude = FakeCli::new(tmp.path(), "claude");
    let fake_agy = FakeCli::new_agy(tmp.path(), "agy");

    let mut cfg = test_cfg(&tmp.path().join("data"), None, None, None);
    cfg.claude_exe = Some(fake_claude.exe.clone());
    cfg.agy_exe = Some(fake_agy.exe.clone());
    cfg.connection_env = Some(BTreeMap::new());
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), Arc::new(SseHub::new()), chatgpt);

    // Baseline: both CLIs healthy and connected.
    let cl_ok = claude_status(&state);
    assert!(cl_ok.connected, "expected claude connected: {}", cl_ok.status);
    let agy_ok = agy_status(&state);
    assert!(agy_ok.connected, "expected agy connected: {}", agy_ok.status);

    // Auth error marks Claude disconnected with clear sign-in guidance; clearing restores connected.
    *state.claude_auth_error.lock().unwrap() =
        Some("Failed to authenticate: OAuth token expired".to_string());
    let cl_err = claude_status(&state);
    assert!(!cl_err.connected, "expected claude disconnected on auth error");
    assert!(cl_err.status.contains("sign in"), "{}", cl_err.status);
    assert!(cl_err.how_to.as_deref().is_some_and(|h| h.contains("/login")), "{:?}", cl_err.how_to);

    *state.claude_auth_error.lock().unwrap() = None;
    assert!(claude_status(&state).connected);

    // Same for Antigravity auth error.
    *state.agy_auth_error.lock().unwrap() = Some("Authentication required".to_string());
    let agy_err = agy_status(&state);
    assert!(!agy_err.connected, "expected agy disconnected on auth error");
    assert!(agy_err.status.contains("sign in"), "{}", agy_err.status);
    *state.agy_auth_error.lock().unwrap() = None;
    assert!(agy_status(&state).connected);

    // Broken / failing `--version` probe must report connected == false for both CLIs.
    let bad_claude = tmp.path().join("bad-claude.txt");
    let bad_agy = tmp.path().join("bad-agy.txt");
    std::fs::write(&bad_claude, b"not a runnable binary").unwrap();
    std::fs::write(&bad_agy, b"not a runnable binary").unwrap();
    let mut bad_cfg = test_cfg(&tmp.path().join("data-bad"), None, None, None);
    bad_cfg.claude_exe = Some(bad_claude);
    bad_cfg.agy_exe = Some(bad_agy);
    bad_cfg.connection_env = Some(BTreeMap::new());
    let bad_chatgpt = ChatGptHub::new(&bad_cfg).unwrap();
    let bad_state = DesktopState::new(bad_cfg, AuthGuard::new(1).unwrap(), Arc::new(SseHub::new()), bad_chatgpt);
    let bad_cl = claude_status(&bad_state);
    assert!(!bad_cl.connected, "failed --version probe must not report connected: {}", bad_cl.status);
    let bad_ag = agy_status(&bad_state);
    assert!(!bad_ag.connected, "failed --version probe must not report connected: {}", bad_ag.status);
}

#[test]
fn antigravity_init_builtin_tools_surfaces_confinement_note_in_solve_view() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let sid = "s-agy-confine";
    create_solve_session(port, &tok, sid);

    let ledger = Ledger::open(&data).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &minimal_solve_setup("antigravity", "gemini-4-neon-medium"),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "session.start",
            1,
            &json!({ "route": "antigravity", "provider": "antigravity", "model": "gemini-4-neon-medium" }),
        )
        .unwrap();
    // Before cli.init, confinement_note is absent.
    let pre_view = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert!(pre_view.get("confinement_note").is_none(), "{pre_view}");

    ledger
        .append_with_hash(
            sid,
            "cli.init",
            1,
            &json!({
                "permission_mode": "request-review",
                "builtin_tools": ["run_command", "view_file", "call_mcp_tool"],
                "tools": ["run_command", "view_file", "call_mcp_tool"]
            }),
        )
        .unwrap();

    let view = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    let note = view["confinement_note"].as_str().expect("confinement_note string");
    assert!(note.contains("3 built-in CLI tools"), "{note}");
    assert!(note.contains("fail-closed"), "{note}");

    srv.shutdown();
}
