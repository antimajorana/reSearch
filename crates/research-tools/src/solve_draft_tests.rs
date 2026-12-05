use super::*;
use crate::solve_gates::{
    check_search_without_steps, inspect_pause_triggers, SolveGate, MAX_RESUME_SEARCHES_WITHOUT_ANY_STEP,
    MAX_SEARCHES_WITHOUT_STEP,
};
use crate::solve_model::{compute_math_sha256, event_kinds, PauseReason, StepEntryType, StepOrigin};
use crate::ResearchEnv;
use ledger::{Event, Ledger};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tools::{Gate, GateDecision, GateRequest};

fn mk_event(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        session: "s-draft".into(),
        seq,
        ts_ms: 1_700_000_000_000 + (seq as i64) * 10,
        kind: kind.to_string(),
        schema_version: 1,
        payload,
        prev_hash: format!("p-{seq}"),
        event_hash: format!("h-{seq}"),
    }
}

fn setup_event(seq: u64, max_calls: u32, per_leg: u32) -> Event {
    let msha = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    mk_event(
        seq,
        event_kinds::SOLVE_SETUP,
        json!({
            "revision": 1,
            "statement": "Prove the conjectured dispersion relation.",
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
                "max_model_calls": max_calls,
                "max_wall_minutes": 30,
                "max_model_calls_per_leg": per_leg,
                "max_review_loops": 6,
                "max_gate_bounces": 3
            },
            "review": "final_only",
            "tool_profile": "solve/1",
            "math_sha256": msha
        }),
    )
}

#[test]
fn real_reproduction_projects_both_cli_drafts_activity_and_budget_root_cause() {
    let roadmap_4036 = format!("## Proof Roadmap\n{}", "A".repeat(4036 - 17));
    assert_eq!(roadmap_4036.chars().count(), 4036);
    let progress_1707 = format!("## Leg 2 Progress\n{}", "B".repeat(1707 - 18));
    assert_eq!(progress_1707.chars().count(), 1707);

    let mut events = vec![
        mk_event(1, event_kinds::SOLVE_STARTED, json!({})),
        setup_event(2, 60, 48),
        mk_event(3, "session.start", json!({ "route": "antigravity", "leg": 1 })),
    ];
    let mut seq = 4u64;
    for i in 0..71u64 {
        let cid = format!("ax-{i}");
        events.push(mk_event(
            seq,
            event_kinds::TOOL_REQUEST,
            json!({ "call_id": cid, "caller": "antigravity:s-draft", "tool": "arxiv_search", "args": { "query": format!("topic query {}", i % 5) } }),
        ));
        seq += 1;
        events.push(mk_event(seq, event_kinds::TOOL_RESULT, json!({ "call_id": cid, "tool": "arxiv_search", "ok": true })));
        seq += 1;
    }
    for i in 0..23u64 {
        let cid = format!("lit-{i}");
        events.push(mk_event(
            seq,
            event_kinds::TOOL_REQUEST,
            json!({ "call_id": cid, "caller": "antigravity:s-draft", "tool": "literature_search", "args": { "q": "spectral bound" } }),
        ));
        seq += 1;
        events.push(mk_event(seq, event_kinds::TOOL_RESULT, json!({ "call_id": cid, "tool": "literature_search", "ok": true })));
        seq += 1;
    }
    for i in 0..6u64 {
        let cid = format!("sym-{i}");
        events.push(mk_event(
            seq,
            event_kinds::TOOL_REQUEST,
            json!({ "call_id": cid, "caller": "antigravity:s-draft", "tool": "sympy_eval", "args": { "code": "1+1" } }),
        ));
        seq += 1;
        events.push(mk_event(seq, event_kinds::TOOL_RESULT, json!({ "call_id": cid, "tool": "sympy_eval", "ok": true, "result": { "value": "2", "error": null } })));
        seq += 1;
    }
    // Identical model.text + cli.result in Leg 1 must deduplicate to one 4036-char draft.
    events.push(mk_event(seq, "model.text", json!({ "text": roadmap_4036 })));
    seq += 1;
    events.push(mk_event(seq, "cli.result", json!({ "is_error": false, "result": roadmap_4036, "num_turns": 48 })));
    seq += 1;
    events.push(mk_event(seq, "session.end", json!({ "stop_reason": "end_turn" })));
    seq += 1;
    events.push(mk_event(seq, event_kinds::SOLVE_PAUSED, json!({ "reason": "leg_cap", "leg": 1, "turn": 0, "model_calls_used": 48, "open_items": [{ "kind": "leg_cap", "used": 48, "max": 48 }] })));
    seq += 1;

    // Leg 2 resumes, hits 60/60 G4 budget, bounces into G5 gate_bounces.
    events.push(mk_event(seq, "session.resume", json!({ "route": "antigravity", "leg": 2, "resume_mode": "brief" })));
    seq += 1;
    events.push(mk_event(seq, event_kinds::GUARDRAIL_BLOCKED, json!({ "gate": "G4", "tool": "arxiv_search", "call_id": "b1", "message": "model call budget reached (60 / 60); pause required (`budget`)" })));
    seq += 1;
    events.push(mk_event(seq, event_kinds::GUARDRAIL_BLOCKED, json!({ "gate": "G4", "tool": "arxiv_search", "call_id": "b2", "message": "model call budget reached (60 / 60); pause required (`budget`)" })));
    seq += 1;
    events.push(mk_event(seq, event_kinds::GUARDRAIL_BLOCKED, json!({ "gate": "G5", "tool": "arxiv_search", "call_id": "b3", "message": "3 consecutive guardrail refusals reached limit (3); pause required (`gate_bounces`)" })));
    seq += 1;
    events.push(mk_event(seq, "cli.result", json!({ "is_error": false, "result": progress_1707, "num_turns": 12 })));
    seq += 1;
    events.push(mk_event(seq, "session.end", json!({ "stop_reason": "end_turn" })));
    seq += 1;
    events.push(mk_event(seq, event_kinds::SOLVE_PAUSED, json!({ "reason": "gate_bounces", "leg": 2, "turn": 0, "model_calls_used": 60, "open_items": [{ "kind": "gate_bounces", "count": 3, "limit": 3 }] })));

    let solve = SolveState::from_events(&events);
    let draft = SolveDraftProjection::from_events(&events);
    let view = build_unverified_draft_view(&solve, &draft, 60, false, false).expect("draft view");

    assert_eq!(view["status_label"], "Unverified draft");
    assert_eq!(view["stop_cause"]["code"], "budget_and_gate_bounces");
    assert_eq!(view["stop_cause"]["can_raise_budget"], true);
    assert!(view["stop_cause"]["headline"].as_str().unwrap().contains("60 of 60"));
    assert_eq!(view["activity"]["arxiv_search"], 71);
    assert_eq!(view["activity"]["literature_search"], 23);
    assert_eq!(view["activity"]["sympy_eval"], 6);
    assert_eq!(view["activity"]["solver_steps"], 0);
    assert_eq!(view["activity"]["total_search_calls"], 94);

    let replies = view["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 2, "must preserve both leg drafts without duplicating Leg 1");
    assert_eq!(replies[0]["leg"], 2);
    assert_eq!(replies[0]["chars"], 1707);
    assert_eq!(replies[1]["leg"], 1);
    assert_eq!(replies[1]["chars"], 4036);

    // Bounded resume summary must preserve both drafts + queries + stop cause deterministically.
    let r1 = render_prior_work_for_resume(&events, DEFAULT_CLI_PRIOR_WORK_BUDGET_CHARS, true);
    let r2 = render_prior_work_for_resume(&events, DEFAULT_CLI_PRIOR_WORK_BUDGET_CHARS, true);
    assert_eq!(r1, r2, "resume prior-work summary must be byte-deterministic");
    assert!(r1.chars <= DEFAULT_CLI_PRIOR_WORK_BUDGET_CHARS);
    assert_eq!(r1.replies_included, 2);
    assert!(r1.markdown.contains("## Proof Roadmap"), "Leg 1 roadmap missing: {}", r1.markdown);
    assert!(r1.markdown.contains("## Leg 2 Progress"), "Leg 2 progress missing: {}", r1.markdown);
    assert!(r1.markdown.contains("spectral bound"), "searched query missing: {}", r1.markdown);
    assert!(r1.markdown.contains("71 arxiv_search"), "activity counts missing: {}", r1.markdown);

    // Tight budget clips cleanly without panicking.
    let tight = render_prior_work_for_resume(&events, 900, true);
    assert!(tight.chars <= 900);

    // Finished live sheet suppresses unverified_draft.
    assert!(build_unverified_draft_view(&solve, &draft, 60, false, true).is_none());
}

#[test]
fn search_without_steps_gate_blocks_loop_resets_on_step_record_and_tightens_on_resume() {
    let mut events = vec![
        mk_event(1, event_kinds::SOLVE_STARTED, json!({})),
        setup_event(2, 60, 48),
        mk_event(3, "session.start", json!({ "route": "antigravity", "leg": 1 })),
        // Setup-origin Given step must NOT satisfy the solver step requirement.
        mk_event(4, event_kinds::PROOF_ENTRY, json!({
            "entry_id": "e-1", "entry_type": "assumption", "summary": "Given", "details": "setup", "origin": StepOrigin::Setup
        })),
    ];
    let mut seq = 5u64;
    for i in 0..MAX_SEARCHES_WITHOUT_STEP {
        let cid = format!("s-{i}");
        events.push(mk_event(seq, event_kinds::TOOL_REQUEST, json!({ "call_id": cid, "caller": "antigravity:s", "tool": "arxiv_search" })));
        seq += 1;
        events.push(mk_event(seq, event_kinds::TOOL_RESULT, json!({ "call_id": cid, "tool": "arxiv_search", "ok": true })));
        seq += 1;
    }
    let st = SolveState::from_events(&events);
    // 7th search is blocked, while step_record and sympy_eval stay allowed.
    let err = check_search_without_steps(&st, &events, "antigravity:s", "arxiv_search", 3, Some("s-next")).unwrap_err();
    assert!(err.contains("step_record"), "{err}");
    assert!(check_search_without_steps(&st, &events, "antigravity:s", "step_record", 3, Some("s-step")).is_ok());
    assert!(check_search_without_steps(&st, &events, "antigravity:s", "sympy_eval", 3, Some("s-sym")).is_ok());

    // Resumed leg with still 0 solver steps gets tighter cap (2 searches).
    let leg2_seq = seq;
    events.push(mk_event(leg2_seq, "session.resume", json!({ "route": "antigravity", "leg": 2 })));
    seq += 1;
    for i in 0..MAX_RESUME_SEARCHES_WITHOUT_ANY_STEP {
        let cid = format!("s2-{i}");
        events.push(mk_event(seq, event_kinds::TOOL_REQUEST, json!({ "call_id": cid, "caller": "antigravity:s", "tool": "literature_search" })));
        seq += 1;
        events.push(mk_event(seq, event_kinds::TOOL_RESULT, json!({ "call_id": cid, "tool": "literature_search", "ok": true })));
        seq += 1;
    }
    let st2 = SolveState::from_events(&events);
    assert!(check_search_without_steps(&st2, &events, "antigravity:s", "literature_search", leg2_seq, Some("s2-next")).is_err());

    // Recording one solver step resets the search budget immediately.
    events.push(mk_event(seq, event_kinds::PROOF_ENTRY, json!({
        "entry_id": "e-2", "entry_type": StepEntryType::ReferenceLookup.as_str(),
        "summary": "Recorded literature baseline", "details": "Key paper bounds.", "origin": StepOrigin::Solver
    })));
    let st3 = SolveState::from_events(&events);
    assert!(check_search_without_steps(&st3, &events, "antigravity:s", "arxiv_search", leg2_seq, Some("s3-next")).is_ok());
}

#[test]
fn parallel_search_burst_without_receipts_is_blocked_at_cap_and_current_call_excluded() {
    let mut events = vec![
        mk_event(1, event_kinds::SOLVE_STARTED, json!({})),
        setup_event(2, 60, 48),
        mk_event(3, "session.start", json!({ "route": "antigravity", "leg": 1 })),
    ];
    let mut seq = 4u64;
    // Simulate 6 concurrent in-flight arxiv_search requests (no tool.result receipts yet).
    for i in 0..MAX_SEARCHES_WITHOUT_STEP {
        events.push(mk_event(seq, event_kinds::TOOL_REQUEST, json!({
            "call_id": format!("burst-{i}"), "caller": "antigravity:s", "tool": "arxiv_search"
        })));
        seq += 1;
    }
    // 6th call itself (excluding current_call_id) sees 5 prior calls -> allowed.
    let st = SolveState::from_events(&events);
    assert!(check_search_without_steps(&st, &events, "antigravity:s", "arxiv_search", 3, Some("burst-5")).is_ok());
    // 7th concurrent request in the burst sees 6 prior in-flight calls -> blocked before 20 searches pile up!
    events.push(mk_event(seq, event_kinds::TOOL_REQUEST, json!({
        "call_id": "burst-6", "caller": "antigravity:s", "tool": "arxiv_search"
    })));
    let err = check_search_without_steps(&st, &events, "antigravity:s", "arxiv_search", 3, Some("burst-6")).unwrap_err();
    assert!(err.contains("step_record"), "{err}");
}

#[test]
fn deduplicates_model_text_and_cli_result_across_crlf_and_chunks_while_keeping_both_legs() {
    let roadmap_part1 = "## Proof Roadmap\nPart 1 of the unverified proof roadmap establishes the commutator estimate and boundary normalization on the interval.\n";
    let roadmap_part2 = "Part 2 extends the bound via spectral monotonicity and checks the asymptotic tail behavior for large N.";
    let full_roadmap = format!("{roadmap_part1}{roadmap_part2}");
    let full_roadmap_crlf = full_roadmap.replace('\n', "\r\n");
    let leg2_note = "## Leg 2 Resumption Note\nReviewed the earlier roadmap; hit budget cap before recording steps. Next step is to call step_record for Lemma 1 and verify the bound.";
    let leg2_note_spaces = format!("  {}  \r\n", leg2_note.replace('\n', "\r\n"));

    let events = vec![
        mk_event(1, event_kinds::SOLVE_STARTED, json!({})),
        setup_event(2, 60, 48),
        mk_event(3, "session.start", json!({ "route": "antigravity", "leg": 1 })),
        mk_event(4, "model.text", json!({ "text": "Searching arXiv..." })),
        mk_event(5, "model.text", json!({ "text": roadmap_part1 })),
        mk_event(6, "model.text", json!({ "text": roadmap_part2 })),
        mk_event(7, "model.text", json!({ "text": full_roadmap_crlf })),
        mk_event(8, "cli.result", json!({ "is_error": false, "result": full_roadmap })),
        mk_event(9, "session.end", json!({ "stop_reason": "end_turn" })),
        mk_event(10, "session.resume", json!({ "route": "antigravity", "leg": 2 })),
        mk_event(11, "model.text", json!({ "text": leg2_note_spaces })),
        mk_event(12, "cli.result", json!({ "is_error": false, "result": leg2_note })),
        mk_event(13, "session.end", json!({ "stop_reason": "end_turn" })),
    ];
    let solve = SolveState::from_events(&events);
    let draft = SolveDraftProjection::from_events(&events);
    let view = build_unverified_draft_view(&solve, &draft, 20, false, false).expect("draft view");
    let replies = view["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 2, "must keep both legs with zero model.text/cli.result duplicates: {replies:?}");
    assert_eq!(replies[0]["leg"], 2);
    assert_eq!(replies[0]["source"], "cli.result");
    assert_eq!(replies[1]["leg"], 1);
    assert_eq!(replies[1]["source"], "cli.result");
    assert!(replies[1]["text"].as_str().unwrap().contains("Part 1"));
    assert!(replies[1]["text"].as_str().unwrap().contains("Part 2"));
}

#[test]
fn g4_budget_prioritized_over_cascading_g5_and_step_record_allowed_at_closing_cap() {
    let dir = TempDir::new().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let sid = "s-g4-over-g5";
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    let msha = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
    let seq0 = ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &json!({
        "revision": 1, "statement": "s", "task_kind": "prove",
        "target": { "description": "p", "form": "proof" }, "done": [], "conventions": "",
        "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
        "roles": { "solver": { "provider": "antigravity", "model": "m" }, "verifier": { "provider": "", "model": "" } },
        "budgets": { "max_model_calls": 3, "max_wall_minutes": 30, "max_model_calls_per_leg": 3, "max_review_loops": 2, "max_gate_bounces": 3 },
        "review": "off", "tool_profile": "solve/1", "math_sha256": msha
    })).unwrap().seq;
    let leg = ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "antigravity" })).unwrap().seq;
    // 2 calls done -> on 3rd (reserved closing reply) G4 triggers, but step_record is allowed!
    for i in 1..=2 {
        ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": format!("t{i}"), "name": "mcp_core_arxiv_search" })).unwrap();
        ledger.append_with_hash(sid, "model.tool_result", 1, &json!({ "tool_use_id": format!("t{i}"), "is_error": false })).unwrap();
    }
    ledger.append_with_hash(sid, "model.tool_use", 1, &json!({ "id": "t3", "name": "mcp_core_step_record" })).unwrap();
    let gate = SolveGate::new(Arc::clone(&env), seq0, leg);
    let step_args = json!({ "entry_type": "derivation", "summary": "Save progress", "details": "Body" });
    let dec = gate.before(&GateRequest {
        session: sid, caller: "antigravity:s-g4-over-g5", tool_id: "step_record", call_id: "c3",
        args: &step_args, canonical_args: "{}", effect: policy::EffectClass::ObserveLocal,
        approval_scope: tools::ApprovalScope::Once,
    });
    assert!(matches!(dec, GateDecision::Allow), "step_record must pass on closing cap call: {dec:?}");

    // Now exhaust budget (3/3) AND record 3 G4 bounces -> pause reason must be Budget (not masked by G5).
    for i in 1..=3 {
        ledger.append_with_hash(sid, event_kinds::GUARDRAIL_BLOCKED, 1, &json!({ "gate": "G4", "tool": "arxiv_search", "call_id": format!("b{i}"), "message": "budget reached" })).unwrap();
    }
    let evs = ledger.read_session(sid).unwrap();
    let st = SolveState::from_events(&evs);
    let trig = inspect_pause_triggers(&st, &evs, leg, seq0, Duration::ZERO).expect("pause trigger");
    assert_eq!(trig.reason, PauseReason::Budget, "G4 budget must win over cascading G5: {trig:?}");
    assert!(trig.open_items.iter().any(|i| i["kind"] == "budget_model_calls"), "{trig:?}");
    assert!(trig.open_items.iter().any(|i| i["kind"] == "gate_bounces"), "{trig:?}");
}
