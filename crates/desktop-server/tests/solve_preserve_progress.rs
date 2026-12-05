//! Focused regression tests reproducing the real Windows Antigravity Solve failure shape:
//! 71 `arxiv_search` + 23 `literature_search` + 6 `sympy_eval`, 0 `step_record`, 0 `solve_finish`,
//! 4,036-char Leg 1 roadmap + 1,707-char Leg 2 progress reply in `cli.result`, and final
//! `solve.paused` reason `gate_bounces` after G4 60/60 exhaustion + G5 repeated blocked calls.
//!
//! Verifies:
//! 1. Historical & reloaded runs surface both substantive unverified drafts, actionable stop cause,
//!    and factual activity breakdown in `GET /solve/view` and `GET /api/sessions/{id}`, while keeping
//!    `done: null` and `result_sheet` strictly R22-clean.
//! 2. Both CLI Solve resume (`build_cli_prompt`) and in-core Solve resume (`build_resume_brief`)
//!    preserve useful prior work in bounded, deterministic context instead of zero-history replay.
//! 3. Partially completed runs show both recorded steps and unverified draft; finished runs keep
//!    durable Result Sheet semantics and suppress `unverified_draft`.

mod common;

use agent::resume_brief::build_resume_brief;
use common::{raw_http, test_cfg};
use desktop_server::cli_turn_setup::build_cli_prompt;
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::paper_key::Mode;
use research_tools::solve_model::{compute_math_sha256, event_kinds, StepEntryType, StepOrigin};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tempfile::TempDir;

fn get_json(port: u16, tok: &str, path: &str) -> Value {
    let (st, _, raw) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    assert_eq!(st, 200, "GET {path}: {}", String::from_utf8_lossy(&raw));
    serde_json::from_slice(&raw).unwrap()
}

fn seed_historical_antigravity_repro(ledger: &Ledger, sid: &str) -> (String, String) {
    let roadmap_prefix = "## Unverified Proof Roadmap\nKey reduction via Bogoliubov transform.\n";
    let roadmap_4036 = format!("{roadmap_prefix}{}", "R".repeat(4036 - roadmap_prefix.chars().count()));
    assert_eq!(roadmap_4036.chars().count(), 4036);
    let progress_prefix = "## Leg 2 Progress Update\nNarrowed parameter regime before hitting cap.\n";
    let progress_1707 = format!("{progress_prefix}{}", "P".repeat(1707 - progress_prefix.chars().count()));
    assert_eq!(progress_1707.chars().count(), 1707);

    let msha = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1,
                "statement": "Prove the conjectured dispersion bound.",
                "task_kind": "prove",
                "target": { "description": "Structured proof", "form": "proof" },
                "done": [{ "id": "final_result_tier", "kind": "final_tier_at_least", "params": { "tier": "verified" } }],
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
                    "max_model_calls": 60,
                    "max_wall_minutes": 30,
                    "max_model_calls_per_leg": 48,
                    "max_review_loops": 6,
                    "max_gate_bounces": 3
                },
                "review": "final_only",
                "tool_profile": "solve/1",
                "math_sha256": msha
            }),
        )
        .unwrap();

    // Leg 1: 48 model calls (searches + sympy), 0 step_record, 4,036-char cli.result roadmap.
    ledger
        .append_with_hash(
            sid,
            "session.start",
            1,
            &json!({ "route": "antigravity", "provider": "antigravity", "tool_profile": "solve/1", "leg": 1 }),
        )
        .unwrap();
    for i in 0..50u64 {
        let cid = format!("ax1-{i}");
        ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_REQUEST,
                1,
                &json!({ "call_id": cid, "caller": format!("antigravity:{sid}"), "tool": "arxiv_search", "args": { "query": format!("dispersion gap {}", i % 4) } }),
            )
            .unwrap();
        ledger
            .append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": cid, "tool": "arxiv_search", "ok": true }))
            .unwrap();
    }
    for i in 0..15u64 {
        let cid = format!("lit1-{i}");
        ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_REQUEST,
                1,
                &json!({ "call_id": cid, "caller": format!("antigravity:{sid}"), "tool": "literature_search", "args": { "q": "bogoliubov spectral bound" } }),
            )
            .unwrap();
        ledger
            .append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": cid, "tool": "literature_search", "ok": true }))
            .unwrap();
    }
    for i in 0..6u64 {
        let cid = format!("sym1-{i}");
        ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_REQUEST,
                1,
                &json!({ "call_id": cid, "caller": format!("antigravity:{sid}"), "tool": "sympy_eval", "args": { "code": "1 + 1" } }),
            )
            .unwrap();
        ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_RESULT,
                1,
                &json!({ "call_id": cid, "tool": "sympy_eval", "ok": true, "result": { "value": "2", "error": null } }),
            )
            .unwrap();
    }
    ledger
        .append_with_hash(sid, "cli.result", 1, &json!({ "status": "SUCCESS", "is_error": false, "result": roadmap_4036, "num_turns": 48 }))
        .unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({ "stop_reason": "end_turn" })).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_PAUSED,
            1,
            &json!({ "reason": "leg_cap", "leg": 1, "turn": 0, "model_calls_used": 48, "open_items": [{ "kind": "leg_cap", "used": 48, "max": 48 }] }),
        )
        .unwrap();

    // Leg 2: brief resume with zero history replay (historical shape), 21 arxiv + 8 lit searches,
    // hits 60/60 G4 budget followed by G5 gate_bounces, 1,707-char progress reply.
    ledger
        .append_with_hash(
            sid,
            "session.resume",
            1,
            &json!({
                "route": "antigravity", "provider": "antigravity", "tool_profile": "solve/1",
                "resume_mode": "brief", "history_replayed": false, "history_chars": 0, "leg": 2
            }),
        )
        .unwrap();
    for i in 0..21u64 {
        let cid = format!("ax2-{i}");
        ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_REQUEST,
                1,
                &json!({ "call_id": cid, "caller": format!("antigravity:{sid}"), "tool": "arxiv_search", "args": { "query": "asymptotic tail estimate" } }),
            )
            .unwrap();
        ledger
            .append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": cid, "tool": "arxiv_search", "ok": true }))
            .unwrap();
    }
    for i in 0..8u64 {
        let cid = format!("lit2-{i}");
        ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_REQUEST,
                1,
                &json!({ "call_id": cid, "caller": format!("antigravity:{sid}"), "tool": "literature_search", "args": { "q": "spectral gap inequality" } }),
            )
            .unwrap();
        ledger
            .append_with_hash(sid, event_kinds::TOOL_RESULT, 1, &json!({ "call_id": cid, "tool": "literature_search", "ok": true }))
            .unwrap();
    }
    ledger
        .append_with_hash(
            sid,
            event_kinds::GUARDRAIL_BLOCKED,
            1,
            &json!({ "gate": "G4", "tool": "arxiv_search", "call_id": "blk-1", "message": "model call budget reached (60 / 60); pause required (`budget`)" }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::GUARDRAIL_BLOCKED,
            1,
            &json!({ "gate": "G4", "tool": "arxiv_search", "call_id": "blk-2", "message": "model call budget reached (60 / 60); pause required (`budget`)" }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::GUARDRAIL_BLOCKED,
            1,
            &json!({ "gate": "G5", "tool": "arxiv_search", "call_id": "blk-3", "message": "3 consecutive guardrail refusals reached limit (3); pause required (`gate_bounces`)" }),
        )
        .unwrap();
    ledger
        .append_with_hash(sid, "cli.result", 1, &json!({ "status": "SUCCESS", "is_error": false, "result": progress_1707, "num_turns": 12 }))
        .unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({ "stop_reason": "end_turn" })).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_PAUSED,
            1,
            &json!({ "reason": "gate_bounces", "leg": 2, "turn": 0, "model_calls_used": 60, "open_items": [{ "kind": "gate_bounces", "count": 3, "limit": 3 }] }),
        )
        .unwrap();

    (roadmap_4036, progress_1707)
}

#[test]
fn historical_antigravity_repro_surfaces_drafts_stop_cause_across_reload_and_bounded_resume() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-agy-repro-hist";
    let (roadmap, progress) = seed_historical_antigravity_repro(&ledger, sid);
    let events = ledger.read_session(sid).unwrap();
    drop(ledger);

    // Check first server boot AND a fresh second server boot (reload / historical reopen).
    for pass in 0..2 {
        let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
        let (port, tok) = (srv.addr.port(), srv.info.token.clone());

        let view = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
        let sess = get_json(port, &tok, &format!("/api/sessions/{sid}"));
        for (label, v) in [("solve/view", &view), ("sessions/{id}.solve", &sess["solve"])] {
            assert!(v["done"].is_null(), "pass {pass} {label}: durable done must stay null");
            assert_eq!(v["result_sheet"]["done"], false, "pass {pass} {label}");
            let sheet_lower = v["result_sheet"].to_string().to_ascii_lowercase();
            assert!(!sheet_lower.contains("verified") && !sheet_lower.contains("proved"), "{sheet_lower}");

            let draft = &v["unverified_draft"];
            assert_eq!(draft["status_label"], "Unverified draft", "pass {pass} {label}: {draft}");
            assert_eq!(draft["stop_cause"]["code"], "budget_and_gate_bounces", "{draft}");
            assert_eq!(draft["stop_cause"]["can_raise_budget"], true, "{draft}");
            assert!(draft["stop_cause"]["headline"].as_str().unwrap().contains("60 of 60"), "{draft}");
            assert_eq!(draft["activity"]["arxiv_search"], 71);
            assert_eq!(draft["activity"]["literature_search"], 23);
            assert_eq!(draft["activity"]["sympy_eval"], 6);
            assert_eq!(draft["activity"]["solver_steps"], 0);

            let replies = draft["replies"].as_array().expect("replies array");
            assert_eq!(replies.len(), 2, "{draft}");
            assert_eq!(replies[0]["leg"], 2);
            assert_eq!(replies[0]["chars"], 1707);
            assert_eq!(replies[0]["text"], progress);
            assert_eq!(replies[1]["leg"], 1);
            assert_eq!(replies[1]["chars"], 4036);
            assert_eq!(replies[1]["text"], roadmap);
        }
        srv.shutdown();
    }

    // Both CLI resume prompt and in-core resume brief preserve useful prior work deterministically.
    let cli_build = build_cli_prompt(
        Mode::Solve,
        &events,
        None,
        "Continue Solve derivation.",
        None,
        None,
        false,
        false,
    );
    assert!(cli_build.replayed, "CLI Solve resume must report replayed prior work");
    assert!(cli_build.history_chars > 0);
    assert_eq!(cli_build.turns_included, 2);
    let cli_prompt = &cli_build.prompt;
    assert!(cli_prompt.contains("Prior Leg Progress & Unverified Draft"), "{cli_prompt}");
    assert!(cli_prompt.contains("Key reduction via Bogoliubov transform."), "{cli_prompt}");
    assert!(cli_prompt.contains("Narrowed parameter regime before hitting cap."), "{cli_prompt}");
    assert!(cli_prompt.contains("bogoliubov spectral bound"), "{cli_prompt}");
    assert!(cli_prompt.contains("60/60 run model calls used"), "{cli_prompt}");
    assert!(cli_prompt.contains("do NOT"), "{cli_prompt}");

    let brief = build_resume_brief(&events, events.last().unwrap().seq, 16_000);
    assert!(brief.contains("Prior Leg Progress & Unverified Draft"), "{brief}");
    assert!(brief.contains("Key reduction via Bogoliubov transform."), "{brief}");
    assert!(brief.contains("Narrowed parameter regime before hitting cap."), "{brief}");
    assert!(brief.chars().count() <= 16_000);
}

#[test]
fn partial_run_keeps_draft_alongside_steps_and_finished_run_suppresses_draft() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let ledger = Ledger::open(&data).unwrap();
    let sid = "s-partial-then-done";
    let msha = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_SETUP,
            1,
            &json!({
                "revision": 1, "statement": "Compute sum", "task_kind": "calculate",
                "target": { "description": "closed form", "form": "closed_form" }, "done": [],
                "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
                "roles": { "solver": { "provider": "openai", "model": "gpt-5" }, "verifier": { "provider": "", "model": "" } },
                "budgets": { "max_model_calls": 24, "max_wall_minutes": 10, "max_model_calls_per_leg": 16, "max_review_loops": 2, "max_gate_bounces": 2 },
                "review": "off", "tool_profile": "solve/1", "math_sha256": msha
            }),
        )
        .unwrap();
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "api", "leg": 1 })).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-1", "entry_type": StepEntryType::Derivation.as_str(),
                "summary": "Initial step", "details": "Partial work.", "depends_on": [], "origin": StepOrigin::Solver
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "model.text",
            1,
            &json!({ "text": "Remaining roadmap: integrate by parts and evaluate boundary terms at infinity to finish." }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_PAUSED,
            1,
            &json!({ "reason": "leg_cap", "leg": 1, "turn": 16, "model_calls_used": 16, "open_items": [{ "kind": "leg_cap", "used": 16, "max": 16 }] }),
        )
        .unwrap();

    let partial = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(partial["steps"].as_array().unwrap().len(), 1);
    assert_eq!(partial["unverified_draft"]["stop_cause"]["code"], "leg_cap");
    assert_eq!(partial["unverified_draft"]["activity"]["solver_steps"], 1);
    assert!(partial["unverified_draft"]["replies"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Remaining roadmap"));

    // Once solve.done lands, unverified_draft is suppressed so durable Result Sheet owns display.
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_DONE,
            1,
            &json!({
                "final_entry_id": "e-1", "own_tier": "unchecked", "effective_tier": "unchecked",
                "criteria": [], "rests_on": { "given": [], "cited": [], "assumed_by_model": [], "weakest": [] },
                "status": "finished_open_items", "model_calls": { "solver": 16, "verifier": 0, "workers": 0 },
                "summary_markdown": "Finished."
            }),
        )
        .unwrap();
    let finished = get_json(port, &tok, &format!("/api/sessions/{sid}/solve/view"));
    assert_eq!(finished["result_sheet"]["done"], true);
    assert!(finished["unverified_draft"].is_null(), "finished run must hide unverified_draft: {finished}");
    srv.shutdown();
}
