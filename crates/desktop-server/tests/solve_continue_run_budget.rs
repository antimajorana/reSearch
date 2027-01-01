//! Continue on a Solve run paused at its RUN budget must not open a new leg on any route
//! (sweep 2: an Antigravity run went to 4 of 3 model calls). A leg-cap pause still continues,
//! and raising the full budget cap in Edit setup unblocks Continue.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn setup_body(provider: &str, model: &str, max_calls: u32, per_leg: u32) -> Value {
    json!({
        "statement": "Compute $1+1$", "task_kind": "calculate",
        "target": { "description": "2", "form": "closed_form" }, "done": [], "conventions": "",
        "symbols": [], "dimensions": {}, "assumptions": [],
        "roles": { "solver": { "provider": provider, "model": model }, "verifier": { "provider": "", "model": "" } },
        "budgets": { "max_model_calls": max_calls, "max_wall_minutes": 30, "max_model_calls_per_leg": per_leg, "max_review_loops": 2, "max_gate_bounces": 3 },
        "review": "off", "tool_profile": "solve/1", "ask_before_running": true
    })
}

/// Record one finished leg of `calls` model calls on `route`, then the pause it ended with.
fn seed_paused_leg(ledger: &Ledger, sid: &str, route: &str, calls: u32, reason: &str, kind: &str, max: u32) {
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": route, "leg": 1 })).unwrap();
    for i in 1..=calls {
        if route == "api" {
            ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": i })).unwrap();
        } else {
            let id = format!("tu_{i}");
            ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": id, "name": "mcp__core__ledger_note" })).unwrap();
        }
    }
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_PAUSED, 1, &json!({
            "reason": reason, "leg": 1, "turn": 0, "model_calls_used": calls,
            "open_items": [{ "kind": kind, "used": calls, "max": max }],
        }))
        .unwrap();
}

fn new_leg_opened(ledger: &Ledger, sid: &str) -> bool {
    ledger.read_session(sid).unwrap().iter().any(|e| e.kind == "session.resume")
}

#[allow(dead_code)]
fn wait_for(mut cond: impl FnMut() -> bool, secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    cond()
}

fn post(port: u16, tok: &str, path: &str, body: &Value) -> (u16, Value) {
    let hdrs = [("X-ReSearch-Token", tok), ("Content-Type", "application/json")];
    let (st, _, raw) = raw_http(port, "POST", path, &hdrs, &serde_json::to_vec(body).unwrap());
    (st, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

/// In-core route: Continue at 3 of 3 is refused with 409 before any transport or leg, also
/// through the composer (`POST .../messages`), and never reaches the model endpoint.
#[test]
fn in_core_continue_at_exhausted_run_budget_is_refused() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("providers.json"),
        serde_json::to_vec(&json!({ "providers": { "anthropic": { "api_key": "sk-test-anthropic" } } })).unwrap(),
    )
    .unwrap();
    // Nothing listens here: a request that slipped through would fail, never succeed.
    let srv = start_desktop_server(test_cfg(&data, None, Some("http://127.0.0.1:9".into()), None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let sid = "s-run-budget-api";
    assert_eq!(post(port, &tok, "/api/sessions", &json!({ "id": sid, "mode": "solve" })).0, 200);
    let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/solve/setup"), &setup_body("anthropic", "claude-sonnet-4-5", 3, 3));
    assert_eq!(st, 200, "{res}");
    let ledger = Ledger::open(&data).unwrap();
    seed_paused_leg(&ledger, sid, "api", 3, "budget", "budget_model_calls", 3);

    let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/solve/continue"), &json!({}));
    assert_eq!(st, 409, "{res}");
    let msg = res["error"].as_str().unwrap_or_default();
    assert!(msg.starts_with("Run budget reached (3 of 3 model calls)") && msg.contains("Edit setup"), "{msg}");
    let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/messages"), &json!({ "prompt": "go on" }));
    assert_eq!(st, 409, "{res}");
    std::thread::sleep(Duration::from_millis(300));
    let evs = ledger.read_session(sid).unwrap();
    assert!(!new_leg_opened(&ledger, sid), "no leg may open at an exhausted run budget: {evs:#?}");
    assert_eq!(evs.iter().filter(|e| e.kind == "model.request").count(), 3, "no further model request");
    assert!(!evs.iter().any(|e| e.kind == "model.error"), "{evs:#?}");
    srv.shutdown();
}

#[cfg(windows)]
mod cli {
    use super::*;
    use cli_route::testkit::FakeCli;
    use research_tools::ResearchEnv;
    use std::sync::Arc;

    fn short_cli_script(fake: &FakeCli, data: &std::path::Path) {
        let tools: Vec<String> = cli_route::core_tools::core_tool_set_for_profile(Arc::new(ResearchEnv::new(data)), "solve/1")
            .unwrap()
            .defs
            .iter()
            .map(|d| format!("mcp__core__{}", d.id))
            .collect();
        fake.script(&[
            json!({
                "type": "system", "subtype": "init", "tools": tools, "mcp_servers": [{ "name": "core", "status": "connected" }],
                "model": "sonnet", "claude_code_version": "2.1.318", "apiKeySource": "none", "session_id": "cli-budget-1"
            })
            .to_string(),
            json!({ "type": "result", "subtype": "success", "is_error": false, "result": "ok", "num_turns": 1 }).to_string(),
        ]);
    }

    /// CLI route: a budget pause refuses Continue (409, no CLI spawned, no leg); raising the full
    /// budget cap in Edit setup lets the same Continue start a leg. A leg-cap pause continues.
    #[test]
    fn cli_continue_refuses_at_run_budget_but_continues_after_leg_cap_or_raised_budget() {
        for v in cli_route::claude::CLAUDE_ENV_AUTH_VARS {
            std::env::remove_var(v);
        }
        std::env::remove_var(cli_route::env_auth::ALLOW_ENV_AUTH_VAR);
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let fake = FakeCli::new(tmp.path(), "claude-budget");
        short_cli_script(&fake, &data);
        let mut cfg = test_cfg(&data, None, None, None);
        cfg.claude_exe = Some(fake.exe.clone());
        cfg.core_exe = Some(fake.exe.clone());
        let srv = start_desktop_server(cfg).unwrap();
        let (port, tok) = (srv.addr.port(), srv.info.token.clone());
        let ledger = Ledger::open(&data).unwrap();
        let route = cli_route::claude::ROUTE;

        // 1. Run budget used up (3 of 3): refused, and the fake CLI never runs.
        let sid = "s-run-budget-cli";
        assert_eq!(post(port, &tok, "/api/sessions", &json!({ "id": sid, "mode": "solve" })).0, 200);
        let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/solve/setup"), &setup_body("claude-cli", "sonnet", 3, 3));
        assert_eq!(st, 200, "{res}");
        seed_paused_leg(&ledger, sid, route, 3, "budget", "budget_model_calls", 3);
        let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/solve/continue"), &json!({}));
        assert_eq!(st, 409, "{res}");
        assert!(res["error"].as_str().unwrap_or_default().starts_with("Run budget reached (3 of 3 model calls)"), "{res}");
        std::thread::sleep(Duration::from_millis(500));
        assert!(fake.argv().is_none(), "no CLI turn may be spawned at an exhausted run budget");
        assert!(!new_leg_opened(&ledger, sid));

        // 2. Edit setup raises the full budget cap: the same Continue now starts a leg.
        let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/solve/setup"), &setup_body("claude-cli", "sonnet", 10, 3));
        assert_eq!(st, 200, "{res}");
        let (st, res) = post(port, &tok, &format!("/api/sessions/{sid}/solve/continue"), &json!({}));
        assert_eq!(st, 202, "{res}");
        assert!(wait_for(|| new_leg_opened(&ledger, sid), 30), "raised budget must let Continue open a leg");
        assert!(wait_for(|| fake.argv().is_some(), 30), "the CLI turn must be spawned after raising the budget");
        let ended = |e: &ledger::Event| matches!(e.kind.as_str(), "session.end" | "session.abort");
        assert!(wait_for(|| ledger.read_session(sid).unwrap().iter().any(ended), 30));
        std::thread::sleep(Duration::from_millis(500));
        std::fs::remove_file(fake.dir.join("argv.txt")).unwrap();

        // 3. Leg cap (2 of 2 per leg) with run budget left (2 of 24): Continue starts a new leg.
        let sid2 = "s-leg-cap-cli";
        assert_eq!(post(port, &tok, "/api/sessions", &json!({ "id": sid2, "mode": "solve" })).0, 200);
        let (st, res) = post(port, &tok, &format!("/api/sessions/{sid2}/solve/setup"), &setup_body("claude-cli", "sonnet", 24, 2));
        assert_eq!(st, 200, "{res}");
        seed_paused_leg(&ledger, sid2, route, 2, "leg_cap", "leg_cap", 2);
        let (st, res) = post(port, &tok, &format!("/api/sessions/{sid2}/solve/continue"), &json!({}));
        assert_eq!(st, 202, "{res}");
        assert!(wait_for(|| new_leg_opened(&ledger, sid2), 30), "a leg-cap pause must still continue");
        assert!(wait_for(|| fake.argv().is_some(), 30), "the CLI turn must be spawned after a leg-cap pause");
        srv.shutdown();
    }
}
