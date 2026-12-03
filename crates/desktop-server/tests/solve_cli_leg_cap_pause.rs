//! Integration test for M2: CLI Solve turns emit `solve.paused` on G4/G5/G6 caps so the
//! run bar names `leg_cap` instead of falling back to `"turn finished"`.

mod common;

use common::test_cfg;
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::cli_turn_solve::emit_cli_leg_pause;
use desktop_server::solve::session_solve_view;
use desktop_server::sse::SseHub;
use desktop_server::state::DesktopState;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::TempDir;

fn seed_cli_setup(ledger: &Ledger, sid: &str, leg_cap: u32) {
    ledger.append_with_hash(sid, "solve.started", 1, &json!({})).unwrap();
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
                    "solver": { "provider": "antigravity", "model": "gemini-4-neon-medium" },
                    "verifier": { "provider": "", "model": "" }
                },
                "budgets": {
                    "max_model_calls": 24,
                    "max_wall_minutes": 10,
                    "max_model_calls_per_leg": leg_cap,
                    "max_review_loops": 2,
                    "max_gate_bounces": 3
                },
                "review": "final_only",
                "tool_profile": "solve/1",
                "math_sha256": "0".repeat(64)
            }),
        )
        .unwrap();
}

fn make_state(data: &std::path::Path) -> (DesktopState, Arc<ResearchEnv>) {
    let cfg = test_cfg(data, None, None, None);
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let state = DesktopState::new(cfg, AuthGuard::new(1).unwrap(), Arc::new(SseHub::new()), chatgpt);
    let research = Arc::new(ResearchEnv::new(data));
    (state, research)
}

#[test]
fn cli_leg_cap_writes_solve_paused_and_surfaces_leg_cap_in_solve_view() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (state, research) = make_state(&data);
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-cli-leg-cap-pause";

    seed_cli_setup(&ledger, sid, 2);
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "antigravity" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-1", "name": "mcp_core_sympy_eval" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-2", "name": "mcp_core_step_record" })).unwrap();
    ledger.append_with_hash(sid, event_kinds::GUARDRAIL_BLOCKED, 1, &json!({ "gate": "G4", "tool": "sympy_eval", "message": "leg cap" })).unwrap();
    ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 1, "is_error": false })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();

    emit_cli_leg_pause(&state, &research, sid).unwrap();

    let events = ledger.read_session(sid).unwrap();
    assert!(events.iter().any(|e| e.kind == event_kinds::SOLVE_PAUSED), "expected solve.paused event");
    let view: Value = session_solve_view(&state, sid, &events, false);
    assert_eq!(view["run_state"]["state"], "paused", "{view}");
    assert_eq!(view["run_state"]["reason"], "leg_cap", "{view}");
    assert_eq!(view["run_state"]["leg_calls_max"], 2, "{view}");
    assert_eq!(view["run_state"]["open_items"][0]["kind"], "leg_cap", "{view}");
}

/// F5-C2 (b): a resumed CLI leg records its real leg number, not a hard-coded 1.
#[test]
fn cli_leg_cap_pause_after_resume_records_leg_two() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (state, research) = make_state(&data);
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-cli-leg-two";

    seed_cli_setup(&ledger, sid, 2);
    for (i, opener) in ["session.start", "session.resume"].into_iter().enumerate() {
        ledger.append_with_hash(sid, opener, 1, &json!({ "route": "antigravity" })).unwrap();
        for k in 0..2 {
            let id = format!("step-{i}-{k}");
            ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": id, "name": "mcp_core_sympy_eval" })).unwrap();
        }
        ledger.append_with_hash(sid, event_kinds::GUARDRAIL_BLOCKED, 1, &json!({ "gate": "G4", "tool": "sympy_eval", "message": "leg cap" })).unwrap();
        ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 1, "is_error": false })).unwrap();
        ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();
        emit_cli_leg_pause(&state, &research, sid).unwrap();
    }

    let events = ledger.read_session(sid).unwrap();
    let legs: Vec<u64> = events
        .iter()
        .filter(|e| e.kind == event_kinds::SOLVE_PAUSED)
        .filter_map(|e| e.payload["leg"].as_u64())
        .collect();
    assert_eq!(legs, vec![1, 2], "{legs:?}");
}

#[test]
fn cli_completed_solve_done_writes_no_spurious_solve_paused() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let (state, research) = make_state(&data);
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-cli-done-no-pause";

    seed_cli_setup(&ledger, sid, 2);
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "antigravity" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-1", "name": "mcp_core_sympy_eval" })).unwrap();
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "step-2", "name": "mcp_core_solve_finish" })).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_DONE,
            1,
            &json!({
                "final_entry_id": "e-1",
                "own_tier": "verified",
                "effective_tier": "verified",
                "criteria": [],
                "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
                "status": "finished",
                "model_calls": { "solver": 2, "verifier": 0, "workers": 0 },
                "summary_markdown": "1/3",
                "open_items": []
            }),
        )
        .unwrap();
    ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 1, "is_error": false })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();

    emit_cli_leg_pause(&state, &research, sid).unwrap();

    let events = ledger.read_session(sid).unwrap();
    assert!(!events.iter().any(|e| e.kind == event_kinds::SOLVE_PAUSED), "must not emit solve.paused after solve.done");
    let view: Value = session_solve_view(&state, sid, &events, false);
    assert_eq!(view["run_state"]["state"], "done", "{view}");
}

/// F5-C2: a CLI that keeps calling tools is stopped at the per-leg cap before it can start
/// another generation. The leg ends at `used <= max` (not 18 of 16), the turn is recorded as a
/// cap stop (never "stopped by the user"), and the post-turn path still writes `solve.paused`.
#[cfg(windows)]
#[test]
fn cli_turn_that_keeps_calling_tools_is_stopped_at_the_leg_cap() {
    use cli_route::testkit::FakeCli;
    use common::raw_http;
    use desktop_server::start_desktop_server;
    use std::time::{Duration, Instant};

    for v in cli_route::claude::CLAUDE_ENV_AUTH_VARS {
        std::env::remove_var(v);
    }
    std::env::remove_var(cli_route::env_auth::ALLOW_ENV_AUTH_VAR);
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let fake = FakeCli::new(tmp.path(), "claude-cap");
    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake.exe.clone());
    cfg.core_exe = Some(fake.exe.clone());
    cfg.connection_env = Some(std::collections::BTreeMap::new());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let hdrs = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];
    let sid = "s-cli-cap-stop";
    let body = |v: Value| serde_json::to_vec(&v).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &hdrs, &body(json!({ "id": sid, "mode": "solve" })));
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));
    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/setup"), &hdrs, &body(json!({
        "statement": "Compute $1+1$", "task_kind": "calculate",
        "target": { "description": "2", "form": "closed_form" }, "done": [], "conventions": "",
        "symbols": [], "dimensions": {}, "assumptions": [],
        "roles": { "solver": { "provider": "claude-cli", "model": "sonnet" }, "verifier": { "provider": "", "model": "" } },
        "budgets": { "max_model_calls": 24, "max_wall_minutes": 30, "max_model_calls_per_leg": 4, "max_review_loops": 2, "max_gate_bounces": 3 },
        "review": "off", "tool_profile": "solve/1", "ask_before_running": false
    })));
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    // The fake CLI never stops on its own: 12 generations, each one tool call and its result.
    let tools: Vec<String> = cli_route::core_tools::core_tool_set_for_profile(Arc::new(ResearchEnv::new(&data)), "solve/1")
        .unwrap()
        .defs
        .iter()
        .map(|d| format!("mcp__core__{}", d.id))
        .collect();
    let mut lines = vec![json!({
        "type": "system", "subtype": "init", "tools": tools, "mcp_servers": [{ "name": "core", "status": "connected" }],
        "model": "sonnet", "claude_code_version": "2.1.318", "apiKeySource": "none", "session_id": "cli-cap-1"
    })
    .to_string()];
    for i in 1..=12 {
        let tu = format!("tu_{i}");
        lines.push(json!({ "type": "assistant", "message": { "id": format!("msg_{i}"), "content": [
            { "type": "tool_use", "id": tu, "name": "mcp__core__ledger_note", "input": { "text": format!("note {i}") } }
        ] } }).to_string());
        lines.push(json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": tu, "content": "ok" }
        ] } }).to_string());
        lines.push("@sleep 150".to_string());
    }
    lines.push(json!({ "type": "result", "subtype": "success", "is_error": false, "result": "done", "num_turns": 13 }).to_string());
    fake.script(&lines);

    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/continue"), &hdrs, b"{}");
    assert_eq!(st, 202, "{}", String::from_utf8_lossy(&raw));
    let ledger = Ledger::open(&data).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && !ledger.read_session(sid).unwrap().iter().any(|e| e.kind == event_kinds::SOLVE_PAUSED) {
        std::thread::sleep(Duration::from_millis(25));
    }
    let evs = ledger.read_session(sid).unwrap();
    let uses = evs.iter().filter(|e| e.kind == "model.tool_use").count();
    assert!(uses <= 4, "the turn ran past the cap: {uses} generations");
    assert!(!evs.iter().any(|e| e.kind == "cli.result" || e.kind == "session.end"), "the CLI must be stopped, not finish");
    let abort = evs.iter().find(|e| e.kind == "session.abort").expect("session.abort for the cap stop");
    let reason = abort.payload["reason"].as_str().unwrap_or("");
    assert_eq!(abort.payload["cap_stop"], true, "{abort:?}");
    assert!(abort.payload.get("stopped").is_none(), "{abort:?}");
    assert!(reason.starts_with(desktop_server::cli_turn_cap::CAP_STOP_PREFIX) && !reason.contains("by the user"), "{reason}");
    let paused = evs.iter().find(|e| e.kind == event_kinds::SOLVE_PAUSED).expect("solve.paused after the cap stop");
    assert_eq!(paused.payload["reason"], "leg_cap", "{paused:?}");
    let item = &paused.payload["open_items"][0];
    assert_eq!(item["max"], 4, "{paused:?}");
    assert!(item["used"].as_u64().unwrap() <= 4, "{paused:?}");

    let (st, _, raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/solve/view"), &hdrs, b"");
    assert_eq!(st, 200);
    let view: Value = serde_json::from_slice(&raw).unwrap();
    let rs = &view["run_state"];
    assert_eq!(rs["state"], "paused", "{rs}");
    assert_eq!(rs["reason"], "leg_cap", "{rs}");
    assert!(rs["leg_calls_used"].as_u64().unwrap() <= rs["leg_calls_max"].as_u64().unwrap(), "run bar over its cap: {rs}");
    srv.shutdown();
}
