//! Integration test for M6: CLI Solve runs automatically get a single repair continuation turn
//! when `solve.done` finishes with repairable `finished_open_items` and the CLI exited without
//! calling `solve_finish` again after `solve.repair_round`.

mod common;

use cli_route::testkit::FakeCli;
use cli_route::StopHandle;
use common::test_cfg;
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::cli_turn_solve::maybe_run_cli_solve_repair_turn;
use desktop_server::sse::SseHub;
use desktop_server::state::DesktopState;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use research_tools::solve_steps::run_step_record;
use research_tools::ResearchEnv;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn cli_post_turn_repair_runs_once_with_repair_prompt_and_never_recurses() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let fake_claude = FakeCli::new(tmp.path(), "claude-repair");
    let research = Arc::new(ResearchEnv::new(&data));

    let expected_tools: Vec<String> = cli_route::core_tools::core_tool_set_for_profile(Arc::clone(&research), "solve/1")
        .unwrap()
        .defs
        .into_iter()
        .map(|d| format!("mcp__core__{}", d.id))
        .collect();
    let init_line = json!({
        "type": "system",
        "subtype": "init",
        "model": "sonnet",
        "tools": expected_tools,
        "mcp_servers": [{ "name": "core", "status": "connected" }],
        "claude_code_version": "2.1.318",
        "apiKeySource": "none",
        "permissionMode": "default",
        "session_id": "cli-repair-1"
    });
    let assistant_line = json!({
        "type": "assistant",
        "message": { "id": "msg_rep", "content": [{ "type": "text", "text": "Repair attempted." }] }
    });
    let result_line = json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "Repair attempted.",
        "num_turns": 1
    });
    std::fs::write(
        fake_claude.dir.join("script.ndjson"),
        format!("{init_line}\n{assistant_line}\n{result_line}\n"),
    )
    .unwrap();

    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake_claude.exe.clone());
    cfg.core_exe = Some(fake_claude.exe.clone());
    cfg.connection_env = Some(BTreeMap::new());
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let state = Arc::new(DesktopState::new(
        cfg,
        AuthGuard::new(1).unwrap(),
        Arc::new(SseHub::new()),
        chatgpt,
    ));
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-m6-cli-repair";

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
                "target": { "description": "1/3", "form": "closed_form" },
                "done": [{ "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } }],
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
                "review": "off",
                "tool_profile": "solve/1",
                "math_sha256": "0".repeat(64)
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(sid, "session.start", 1, &json!({ "route": "claude-code-cli", "provider": "claude-cli", "model": "sonnet", "tool_profile": "solve/1" }))
        .unwrap();
    ledger
        .append(sid, event_kinds::TOOL_REQUEST, 1, &json!({ "call_id": "c-1", "tool": "sympy_eval", "caller": "claude-code-cli:s-m6-cli-repair" }))
        .unwrap();
    let inline = serde_json::to_string(&json!({ "value": "1/3", "error": null, "process": "solver" })).unwrap();
    ledger
        .append(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": "c-1", "ok": true, "result": { "inline": inline } }))
        .unwrap();
    run_step_record(
        &research,
        &ledger,
        sid,
        "claude-code-cli:s-m6-cli-repair",
        &json!({ "entry_type": "assumption", "summary": "x real", "details": "x in [0,1]" }),
    )
    .unwrap();
    // An unchecked intermediate step `e-2` that caps the final's tier (`rests_on.weakest`).
    run_step_record(
        &research,
        &ledger,
        sid,
        "claude-code-cli:s-m6-cli-repair",
        &json!({
            "entry_type": "result",
            "summary": "Antiderivative x^3/3",
            "details": "no claims",
            "depends_on": ["e-1"],
            "tool_call_refs": ["c-1"]
        }),
    )
    .unwrap();
    run_step_record(
        &research,
        &ledger,
        sid,
        "claude-code-cli:s-m6-cli-repair",
        // Claim-less (Unchecked) final entry: F25 refuses a claim-less `final_answer` under
        // `calculate`, and `solve_finish` accepts a `result` there.
        &json!({
            "entry_type": "result",
            "summary": "I = 1/3",
            "details": "no claims",
            "depends_on": ["e-2"],
            "tool_call_refs": ["c-1"]
        }),
    )
    .unwrap();
    research_tools::solve_done::run_solve_finish(
        &research,
        &ledger,
        sid,
        "claude-code-cli:s-m6-cli-repair",
        &json!({ "final_entry_id": "e-3", "summary_markdown": "The integral equals 1/3." }),
    )
    .unwrap();
    ledger.append_with_hash(sid, "cli.result", 1, &json!({ "num_turns": 2, "is_error": false })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({})).unwrap();

    let stop = StopHandle::new();
    let ran = maybe_run_cli_solve_repair_turn(
        &state,
        &research,
        sid,
        "claude-code-cli:s-m6-cli-repair",
        &stop,
    )
    .unwrap();
    assert!(ran, "expected one automatic CLI repair continuation turn");

    let stdin = std::fs::read_to_string(fake_claude.dir.join("stdin.txt")).unwrap();
    assert!(stdin.contains("<solve_repair_round>") && stdin.contains("final_result_tier"), "{stdin}");
    // F3(c) on the CLI route: the continuation prompt also names the dependency capping the final.
    assert!(stdin.contains("steps below target: e-3, e-2"), "{stdin}");

    let evs = ledger.read_session(sid).unwrap();
    assert_eq!(
        evs.iter().filter(|e| e.kind == event_kinds::SOLVE_REPAIR_ROUND).count(),
        1,
        "must record exactly one solve.repair_round"
    );
    assert_eq!(
        evs.iter().filter(|e| e.kind == "session.resume" && e.payload["repair_round"] == json!(true)).count(),
        1,
        "must record exactly one repair session.resume"
    );

    // Calling again must return Ok(false) and never loop a second time.
    let ran_again = maybe_run_cli_solve_repair_turn(
        &state,
        &research,
        sid,
        "claude-code-cli:s-m6-cli-repair",
        &stop,
    )
    .unwrap();
    assert!(!ran_again, "must never run a second automatic repair turn");
}
