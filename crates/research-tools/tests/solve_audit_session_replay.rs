//! WP1 session replay regression test against the synthetic fixture
//! `crates/research-tools/tests/fixtures/toy_self_compare_reroot.solve.jsonl`.

use ledger::{canonical_json, compute_event_hash, sha256_hex, Event, Ledger, GENESIS_HASH};
use research_tools::proof_closure::closure_for_target;
use research_tools::solve_done::{evaluate_done_criteria, validate_solve_finish_preconditions};
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::{badge_for_step, wording, Tier};
use std::collections::BTreeMap;
use tempfile::TempDir;

const TOY_SESSION_ID: &str = "s-toy-0000000000000001";

fn load_replay_events() -> Vec<Event> {
    let raw = include_str!("fixtures/toy_self_compare_reroot.solve.jsonl");
    let mut events = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let ev: Event = serde_json::from_str(trimmed)
            .unwrap_or_else(|e| panic!("invalid JSONL event on line {}: {e}", idx + 1));
        assert_eq!(
            ev.session,
            TOY_SESSION_ID,
            "unexpected session id on line {}",
            idx + 1
        );
        events.push(ev);
    }
    assert!(!events.is_empty(), "replay fixture must not be empty");
    events
}

#[test]
fn replay_session_has_valid_ledger_hash_chain_and_content_hashes() {
    let events = load_replay_events();

    let mut expected_prev = GENESIS_HASH.to_string();
    for (idx, ev) in events.iter().enumerate() {
        let expected_seq = (idx + 1) as u64;
        assert_eq!(ev.seq, expected_seq, "seq must be contiguous");
        assert_eq!(ev.schema_version, 1);
        assert_eq!(
            ev.prev_hash, expected_prev,
            "prev_hash mismatch at seq {}",
            ev.seq
        );
        let payload_text = canonical_json(&ev.payload);
        let expected_hash = compute_event_hash(
            &ev.session,
            ev.seq,
            ev.ts_ms,
            &ev.kind,
            ev.schema_version,
            &payload_text,
            &ev.prev_hash,
        );
        assert_eq!(
            ev.event_hash, expected_hash,
            "event_hash mismatch at seq {}",
            ev.seq
        );
        expected_prev = ev.event_hash.clone();
    }

    let tmp = TempDir::new().expect("temp dir");
    let ledger = Ledger::open(tmp.path()).expect("open ledger");
    // Companion SymPy srepr bytes for the immutable expression digests in
    // this fixture. A complete restore must now verify each of these objects.
    let hashes: std::collections::BTreeSet<_> = include_str!("fixtures/toy_self_compare_reroot.srepr.txt")
        .lines().map(|s| ledger.put_blob(s.as_bytes()).expect("store expression")).collect();
    let expected: std::collections::BTreeSet<_> = events.iter().filter(|e| e.kind == "solve.expr")
        .map(|e| e.payload["srepr_blob"].as_str().unwrap().to_string()).collect();
    assert_eq!(hashes, expected);
    let mut sessions = BTreeMap::new();
    sessions.insert(TOY_SESSION_ID.to_string(), events.clone());
    ledger
        .restore_sessions(&sessions)
        .expect("restore synthetic session");
    let report = ledger
        .verify_session(TOY_SESSION_ID)
        .expect("verify synthetic session");
    assert_eq!(report.event_count, events.len() as u64);

    let state = SolveState::from_events(&events);
    assert!(
        state.in_flight_tools.is_empty(),
        "replay fixture should resolve all tool.request calls: {:?}",
        state.in_flight_tools
    );
    assert!(
        state.pending_runs.is_empty(),
        "replay fixture should cite all sympy_eval runs: {:?}",
        state.pending_runs
    );

    let setup = state.setup.as_ref().expect("setup");
    let recomputed_math = compute_math_sha256(
        &setup.symbols,
        &setup.dimensions,
        &setup.assumptions,
        &setup.conventions,
    );
    assert_eq!(setup.math_sha256, recomputed_math);

    for entry in &state.entries {
        let recomputed_claim = if entry.claims.is_empty() {
            None
        } else {
            Some(
                compute_claim_sha256(&entry.claims, |h| {
                    state.handles.get(h).map(|e| e.srepr_sha256.as_str())
                })
                .expect("claim handles present"),
            )
        };
        assert_eq!(
            entry.claim_sha256, recomputed_claim,
            "claim_sha256 mismatch on {}",
            entry.entry_id
        );
        let recomputed_entry = compute_entry_sha256(
            recomputed_claim.as_deref(),
            &entry.summary,
            &entry.details,
        );
        assert_eq!(
            entry.entry_sha256.as_deref(),
            Some(recomputed_entry.as_str()),
            "entry_sha256 mismatch on {}",
            entry.entry_id
        );
    }

    for chk in &state.checks {
        assert_eq!(chk.math_sha256, setup.math_sha256);
        let recomputed_ev = sha256_hex(canonical_json(&chk.evidence).as_bytes());
        assert_eq!(
            chk.evidence_sha256, recomputed_ev,
            "evidence_sha256 mismatch on {}",
            chk.check_id
        );
    }

    for (href, expr) in &state.handles {
        assert!(expr.portable, "expected portable handle {href}");
        assert!(!expr.srepr_sha256.is_empty(), "missing srepr_sha256 on {href}");
        assert_eq!(
            expr.srepr_blob, expr.srepr_sha256,
            "srepr_blob != srepr_sha256 on {href}"
        );
        assert!(
            state.receipts.contains_key(&expr.produced_by.call_id),
            "missing producing receipt {} for {href}",
            expr.produced_by.call_id
        );
    }
}

#[test]
fn replay_session_blocks_vacuous_self_comparisons_and_invalidates_trivial_reviews() {
    let events = load_replay_events();

    // Replay right before e-6's review (after e-6 self-comparison checks).
    let e6_review_seq = events
        .iter()
        .find(|e| {
            e.kind == "proof.verification" && e.payload["target_entry_id"] == "e-6"
        })
        .expect("e-6 review event")
        .seq;
    let pre_review_e6: Vec<Event> = events
        .iter()
        .filter(|e| e.seq < e6_review_seq)
        .cloned()
        .collect();
    let state_pre_review = SolveState::from_events(&pre_review_e6);
    let e6_pre = state_pre_review
        .tier("e-6")
        .expect("e-6 tier before review");
    assert!(
        !e6_pre.own.is_computed(),
        "e-6 self-comparisons before review must NEVER earn Verified/CheckedNumerically; got {:?}",
        e6_pre.own
    );
    assert_eq!(e6_pre.own, Tier::Unchecked);
    assert!(
        e6_pre
            .check_note
            .as_deref()
            .is_some_and(|n| n.contains("both sides identical")),
        "e-6 must surface trivial check_note; got {:?}",
        e6_pre.check_note
    );

    // Replay full session.
    let state = SolveState::from_events(&events);

    // Self-comparisons on e-6, e-8, e-9 NEVER earn Verified or CheckedNumerically.
    for eid in ["e-6", "e-8", "e-9"] {
        let tier = state
            .tier(eid)
            .unwrap_or_else(|| panic!("missing tier for {eid}"));
        assert!(
            tier.own != Tier::Verified && tier.own != Tier::CheckedNumerically,
            "step `{eid}` self-comparison must NEVER earn a computed tier; got {:?}",
            tier.own
        );
    }

    // e-6 had a review with empty checks_cited, so it may only reach ModelAgreedSameModel
    // (never Verified/CheckedNumerically), while remaining effective Unchecked via deps.
    let e6_post = state.tier("e-6").expect("e-6 post tier");
    assert_eq!(e6_post.own, Tier::ModelAgreedSameModel);
    assert_eq!(e6_post.effective, Tier::Unchecked);

    // Reviews for e-8 and e-9 cited vacuous self-comparison checks,
    // so they must NOT grant ModelAgreed / ModelAgreedSameModel.
    for eid in ["e-8", "e-9"] {
        let tier = state.tier(eid).unwrap();
        assert_eq!(
            tier.own,
            Tier::Unchecked,
            "step `{eid}` review citing trivial checks must be invalidated -> Unchecked; got {:?}",
            tier.own
        );
        assert!(
            tier.check_note
                .as_deref()
                .is_some_and(|n| n.contains("both sides identical")),
            "step `{eid}` should surface identical-side check_note; got {:?}",
            tier.check_note
        );
    }
    assert_eq!(
        state.entry("e-9").expect("e-9").derived_depends_on,
        vec!["e-8".to_string()]
    );
}

#[test]
fn replay_session_e3_has_check_note_and_no_symbolic_sublabel_while_unchecked() {
    let events = load_replay_events();
    let state = SolveState::from_events(&events);

    let e3_tier = state.tier("e-3").expect("e-3 tier");
    let e3_badge = badge_for_step(&state, "e-3").expect("e-3 badge");
    assert_eq!(e3_tier.own, Tier::Unchecked);
    assert_eq!(e3_tier.effective, Tier::Unchecked);
    assert!(
        !e3_tier
            .sublabels
            .iter()
            .any(|s| s == wording::SUBLABEL_SYMBOLIC),
        "Unchecked step e-3 must NOT carry `symbolic` sublabel; got {:?}",
        e3_tier.sublabels
    );
    assert!(
        !e3_badge
            .sublabels
            .iter()
            .any(|s| s == wording::SUBLABEL_SYMBOLIC),
        "Unchecked badge e-3 must NOT carry `symbolic` sublabel; got {:?}",
        e3_badge.sublabels
    );
    assert!(
        e3_tier
            .sublabels
            .iter()
            .any(|s| s == wording::SUBLABEL_TRIVIAL_IDENTICAL),
        "Unchecked trivial step e-3 should carry trivial sublabel; got {:?}",
        e3_tier.sublabels
    );
    assert!(
        e3_tier
            .check_note
            .as_deref()
            .is_some_and(|n| n.contains("both sides identical on 4 of 5 claims")),
        "e-3 check_note should report its 4 of 5 identical-side claims; got {:?}",
        e3_tier.check_note
    );
    assert_eq!(e3_badge.check_note, e3_tier.check_note);
}

#[test]
fn replay_session_refuses_rerooted_second_finish_and_fails_tier_criteria() {
    let events = load_replay_events();
    let state = SolveState::from_events(&events);
    let setup = state.setup.as_ref().expect("setup");

    // Both historical solve.done records (on e-7 and on e-10) are preserved.
    assert_eq!(state.done_history.len(), 2);
    assert_eq!(state.done_history[0].final_entry_id, "e-7");
    assert_eq!(state.done_history[1].final_entry_id, "e-10");
    assert!(!state.done_history[1].summary_markdown.is_empty());
    assert!(!state.done_history[1].open_items.is_empty());

    // Pre-second-done state right before the second finish on e-10: e-7 is still active & outside closure.
    let second_done_seq = events
        .iter()
        .filter(|e| e.kind == "solve.done")
        .nth(1)
        .expect("second solve.done event")
        .seq;
    let pre_second_done: Vec<Event> = events
        .iter()
        .filter(|e| e.seq < second_done_seq)
        .cloned()
        .collect();
    let state_pre_second = SolveState::from_events(&pre_second_done);
    let err = validate_solve_finish_preconditions(
        &state_pre_second,
        "e-10",
        "Toy polynomial counterexample summary without overclaiming.",
    )
    .expect_err("second finish on e-10 must be refused while active e-7 is outside closure");
    assert!(
        err.contains("earlier final answer `e-7` is still active"),
        "expected active earlier final answer refusal, got: {err}"
    );

    // Replaying evaluation of the historical re-rooted solve.done on e-10:
    // FinalTierAtLeast and ClosureTierAtLeast MUST report met: false with `re_rooted_past_active_final`.
    let closure_e10 = closure_for_target(&state.entries, "e-10").expect("e-10 closure");
    assert!(
        !closure_e10.iter().any(|id| id == "e-7"),
        "e-10 closure must be re-rooted outside e-7: {closure_e10:?}"
    );
    let outcomes =
        evaluate_done_criteria(setup, &state, "e-10", &closure_e10).expect("criteria");

    let final_crit = outcomes
        .iter()
        .find(|c| c.id == "final_different_model_review")
        .expect("final_different_model_review");
    assert!(
        !final_crit.met,
        "re-rooted e-10 must NOT meet final_different_model_review: {final_crit:?}"
    );
    assert!(
        final_crit
            .evidence
            .get("re_rooted_past_active_final")
            .is_some(),
        "evidence must include re_rooted_past_active_final: {:?}",
        final_crit.evidence
    );

    let closure_crit = outcomes
        .iter()
        .find(|c| c.id == "closure_model_agreed")
        .expect("closure_model_agreed");
    assert!(
        !closure_crit.met,
        "re-rooted e-10 must NOT meet closure_model_agreed: {closure_crit:?}"
    );
    assert!(
        closure_crit
            .evidence
            .get("re_rooted_past_active_final")
            .is_some(),
        "evidence must include re_rooted_past_active_final: {:?}",
        closure_crit.evidence
    );
}
