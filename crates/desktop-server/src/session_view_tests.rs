use super::*;

fn ev(seq: u64, kind: &str, payload: Value) -> ledger::Event {
    ledger::Event {
        session: "s-view".into(),
        seq,
        ts_ms: seq as i64 * 10,
        kind: kind.into(),
        schema_version: 1,
        payload,
        prev_hash: "0".repeat(64),
        event_hash: "1".repeat(64),
    }
}

#[test]
fn completed_cli_result_without_text_survives_reopening() {
    let events = vec![
        ev(1, "session.start", json!({"prompt": "Compute"})),
        ev(2, "cli.result", json!({"result": "Four"})),
        ev(3, "session.end", json!({"cli_exit_code": 0})),
        ev(4, "session.resume", json!({"prompt": "Continue"})),
        ev(5, "cli.result", json!({"result": "Aborted draft"})),
        ev(6, "session.abort", json!({"reason": "stopped"})),
    ];
    let (messages, _, _) = reconstruct_session_view(&events);
    assert_eq!(messages.iter().filter(|msg| msg["role"] == "assistant")
        .map(|msg| msg["text"].as_str().unwrap()).collect::<Vec<_>>(), ["Four"]);
}

#[test]
fn saved_acceptance_with_blocking_issues_is_unverified() {
    let events = vec![
        ev(1, "session.start", json!({ "prompt": "Prove a claim" })),
        ev(2, "proof.entry", json!({ "entry_id": "e-1", "entry_type": "final_answer" })),
        ev(3, "model.text", json!({ "text": "The claim follows." })),
        ev(4, "proof.verification", json!({
            "kind": "full", "target_entry_id": "e-1", "verdict": "accepted",
            "issues": [{ "severity": "error", "message": "A required hypothesis is unstated." }],
        })),
        ev(5, "session.end", json!({ "outcome": "completed", "verified_entry_id": "e-1" })),
    ];
    let stats = summarize_session_events(&events);
    assert_eq!(stats["verified_status"], "unverified");
    assert_eq!(stats["accepted_entries"], 0);
    let (messages, _, _) = reconstruct_session_view(&events);
    assert_eq!(messages[1]["verified_status"], "unverified");
    assert!(messages[1]["verifications"][0]["summary"].as_str().unwrap().contains("recorded acceptance"));
    assert_eq!(events[3].payload["verdict"], "accepted");
}

#[test]
fn step_verdicts_and_unscoped_receipts_do_not_verify_the_answer() {
    let mut events = vec![
        ev(1, "session.start", json!({ "prompt": "Prove A" })),
        ev(2, "proof.entry", json!({ "entry_id": "e-1", "entry_type": "derivation" })),
        ev(3, "proof.entry", json!({ "entry_id": "e-2", "entry_type": "final_answer" })),
        ev(4, "model.text", json!({ "text": "Proof of A" })),
        ev(5, "proof.verification", json!({ "kind": "step", "target_entry_id": "e-2", "verdict": "accepted" })),
    ];
    let stats = summarize_session_events(&events);
    assert_eq!(stats["verified_status"], "none");
    assert_eq!(stats["accepted_entries"], 1);
    assert_eq!(stats["verification_rounds"], 0);
    let (messages, _, _) = reconstruct_session_view(&events);
    assert!(messages[1]["verified_status"].is_null());
    assert_eq!(messages[1]["verifications"][0]["kind"], "step");
    assert!(messages[1]["thinking"].as_str().unwrap().contains("Step Verifier accepted"));

    events.extend([
        ev(6, "proof.verification", json!({ "target_entry_id": "e-2", "verdict": "accepted" })),
        ev(7, "proof.verification", json!({ "kind": "full", "target_entry_id": "e-1", "verdict": "accepted" })),
        ev(8, "session.end", json!({ "outcome": "completed", "verified_entry_id": "e-2" })),
    ]);
    assert_eq!(summarize_session_events(&events)["verified_status"], "none");
    assert!(reconstruct_session_view(&events).0[1]["verified_status"].is_null());
}

#[test]
fn full_verdict_applies_only_to_the_current_active_final_answer() {
    let mut events = vec![
        ev(1, "session.start", json!({ "prompt": "Prove A" })),
        ev(2, "proof.entry", json!({ "entry_id": "e-1", "entry_type": "final_answer" })),
        ev(3, "model.text", json!({ "text": "Proof of A" })),
        ev(4, "proof.verification", json!({ "kind": "full", "target_entry_id": "e-1", "verdict": "accepted",
            "answer_sha256": ledger::sha256_hex(b"Proof of A") })),
        ev(5, "proof.verification", json!({ "kind": "step", "target_entry_id": "e-1", "verdict": "rejected" })),
        ev(6, "session.end", json!({ "outcome": "completed", "verified_entry_id": "e-1" })),
    ];
    assert_eq!(summarize_session_events(&events)["verified_status"], "verified");
    assert_eq!(reconstruct_session_view(&events).0[1]["verified_entry_id"], "e-1");

    events.extend([
        ev(7, "session.resume", json!({ "prompt": "Prove B" })),
        ev(8, "model.text", json!({ "text": "Proof of B" })),
        ev(9, "proof.verification", json!({ "kind": "full", "target_entry_id": "e-1", "verdict": "accepted" })),
    ]);
    let (messages, _, _) = reconstruct_session_view(&events);
    assert_eq!(messages[1]["verified_status"], "verified");
    assert!(messages[3]["verified_status"].is_null());
    assert_eq!(summarize_session_events(&events)["verified_status"], "none");

    events.extend([
        ev(10, "proof.entry", json!({ "entry_id": "e-2", "entry_type": "final_answer" })),
        ev(11, "proof.verification", json!({ "kind": "full", "target_entry_id": "e-2", "verdict": "accepted",
            "answer_sha256": ledger::sha256_hex(b"Proof of B") })),
    ]);
    assert_eq!(reconstruct_session_view(&events).0[3]["verified_entry_id"], "e-2");
    assert_eq!(summarize_session_events(&events)["verified_status"], "verified");

    events.extend([
        ev(12, "proof.entry", json!({ "entry_id": "e-3", "entry_type": "final_answer" })),
        ev(13, "proof.supersede", json!({ "entry_id": "e-2", "replaced_by": "e-3" })),
        ev(14, "proof.verification", json!({ "kind": "full", "target_entry_id": "e-2", "verdict": "accepted" })),
    ]);
    assert!(reconstruct_session_view(&events).0[3]["verified_status"].is_null());
    assert_eq!(summarize_session_events(&events)["verified_status"], "none");
}

#[test]
fn live_verification_status_follows_current_final_answer() {
    let sse = Arc::new(SseHub::new());
    let (_, frames) = sse.subscribe("s-live");
    let mut sink = SseEventSink::new(sse, "s-live");
    let mut receipt = AppendedEvent {
        seq: 0,
        ts_ms: 0,
        prev_hash: String::new(),
        event_hash: String::new(),
    };
    let mut emit = |kind, payload| -> Value {
        receipt.seq += 1;
        EventSink::on_event(&mut sink, &receipt, kind, &payload).unwrap();
        let crate::sse::SseFrame::Event { data, .. } = frames.try_recv().unwrap() else {
            panic!("expected a live event");
        };
        serde_json::from_str(&data).unwrap()
    };

    emit("proof.entry", json!({ "entry_id": "e-1", "entry_type": "final_answer" }));
    let step = emit("proof.verification", json!({ "kind": "step", "target_entry_id": "e-1", "verdict": "accepted" }));
    assert!(step["verified_status"].is_null());
    emit("model.response", json!({}));
    emit("model.text", json!({"text": "First block."}));
    emit("model.text", json!({"text": "Second block."}));
    let old_review = emit("proof.verification", json!({ "kind": "full", "target_entry_id": "e-1", "verdict": "accepted" }));
    assert_eq!(old_review["verified_status"], "proof_reviewed");
    let mismatch = emit("proof.verification", json!({ "kind": "full", "target_entry_id": "e-1", "verdict": "accepted",
        "answer_sha256": ledger::sha256_hex(b"Second block.") }));
    assert_eq!(mismatch["verified_status"], "unverified");
    let full = emit("proof.verification", json!({ "kind": "full", "target_entry_id": "e-1", "verdict": "accepted",
        "answer_sha256": ledger::sha256_hex(b"First block.\nSecond block.") }));
    assert_eq!(full["verified_status"], "verified");
    let replacement = emit("proof.entry", json!({ "entry_id": "e-2", "entry_type": "final_answer" }));
    assert_eq!(replacement["verification_invalidated"], true);
    assert_eq!(sink.final_text(), "First block.\nSecond block.");
}

#[test]
fn reconstructed_verdict_is_attached_to_entire_model_response() {
    let events = [
        ev(1, "session.start", json!({"prompt": "Expand"})),
        ev(2, "proof.entry", json!({"entry_id": "e-1", "entry_type": "final_answer"})),
        ev(3, "model.response", json!({})),
        ev(4, "model.text", json!({"text": "First block."})),
        ev(5, "model.text", json!({"text": "Second block."})),
        ev(6, "proof.verification", json!({"kind": "full", "target_entry_id": "e-1",
            "verdict": "accepted", "answer_sha256": ledger::sha256_hex(b"First block.\nSecond block.")})),
    ];
    let (messages, _, _) = reconstruct_session_view(&events);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["text"], "First block.\nSecond block.");
    assert_eq!(messages[1]["verified_status"], "verified");
}

#[test]
fn summarizes_and_reconstructs_delegation_honesty_and_phase() {
    let events = vec![
        ev(1, "session.start", json!({ "prompt": "Check", "model": "claude-sonnet-4-6" })),
        ev(2, "campaign.phase", json!({ "phase": "EXPLORE" })),
        ev(3, "explore.end", json!({ "model": "claude-haiku-4-5", "branch_count": 2, "turns": 4, "input_tokens": 30, "output_tokens": 12 })),
        ev(4, "delegate.end", json!({ "worker": "compute_worker", "worker_name": "Compute Worker", "model": "claude-haiku-4-5", "turns": 2, "input_tokens": 40, "output_tokens": 15 })),
        ev(5, "human.steer", json!({ "steer_id": "st-1", "text": "Use k=0 gauge", "ts_ms": 50 })),
        ev(6, "human.decision", json!({ "checkpoint_id": "chk-1", "kind": "plan", "selected_option": "Approve", "text": "", "cancelled": false })),
        ev(7, "model.text", json!({ "text": "Done." })),
        ev(8, "honesty.lint", json!({ "passed": false, "findings": [{ "severity": "warning", "claim": "q.e.d." }] })),
    ];
    let stats = summarize_session_events(&events);
    assert_eq!(stats["worker_input_tokens"], 70);
    assert_eq!(stats["worker_output_tokens"], 27);
    assert_eq!(stats["delegation_count"], 2);
    assert_eq!(stats["honesty_warnings"], 1);
    assert_eq!(stats["campaign_phase"], "EXPLORE");

    let (msgs, _, _) = reconstruct_session_view(&events);
    assert_eq!(msgs.len(), 2);
    let think = msgs[1]["thinking"].as_str().unwrap();
    assert!(think.contains("[Ultramath Explorer (claude-haiku-4-5): 2 branches, 4 turns, 30+12 tok]"));
    assert!(think.contains("[Worker Compute Worker (claude-haiku-4-5): 2 turn(s), 40+15 tok]"));
    assert!(think.contains("[Human steer: Use k=0 gauge]"));
    assert!(think.contains("[Checkpoint decision (plan): Approve]"));
    assert_eq!(msgs[1]["honesty"]["passed"], false);
    assert_eq!(msgs[1]["honesty"]["findings"][0]["claim"], "q.e.d.");
}
