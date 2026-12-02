//! Package 6 integration tests: harness-locked `solve.target`, dropped-dependency diff,
//! and explicit supersession enforcement (Lessons 1 & 2).

use ledger::{sha256_hex, Ledger};
use research_tools::proof_closure::closure_for_target;
use research_tools::quote_core::QuoteRef;
use research_tools::solve_done::{
    compute_dropped_dependencies, evaluate_done_criteria, run_solve_finish,
};
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, CheckOutcome,
    CheckRequester, Claim, ClaimForm, ClaimRelation, DoneCriterion, DoneCriterionKind, HandleRef,
    ReceiptRef, ReviewPolicy, RoleModel, SetupAssumption, SolveBudgets, SolveCheck, SolveExpr,
    SolveRoles, SolveSetup, SolveTarget, SolveTargetOrigin, StepEntryType, StepOrigin, SymbolSpec,
    TargetForm, TaskKind,
};
use research_tools::solve_setup::record_solve_setup;
use research_tools::solve_state::SolveState;
use research_tools::solve_status::Tier;
use research_tools::solve_steps::run_step_record;
use research_tools::ResearchEnv;
use serde_json::json;
use std::collections::BTreeMap;
use tempfile::TempDir;

fn build_setup(statement: &str) -> SolveSetup {
    let symbols = vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }];
    let assumptions = vec![SetupAssumption { id: "a1".into(), text: "x real".into() }];
    let math_sha = compute_math_sha256(&symbols, &BTreeMap::new(), &assumptions, "real x");
    SolveSetup {
        revision: 1,
        statement: statement.into(),
        task_kind: TaskKind::Calculate,
        target: SolveTarget {
            description: "closed form".into(),
            form: TargetForm::ClosedForm,
            order: None,
            digits: None,
        },
        done: vec![
            DoneCriterion {
                id: "final_result_tier".into(),
                kind: DoneCriterionKind::FinalTierAtLeast,
                params: json!({ "tier": "verified" }),
            },
            DoneCriterion {
                id: "closure_verified".into(),
                kind: DoneCriterionKind::ClosureTierAtLeast,
                params: json!({ "tier": "verified" }),
            },
        ],
        conventions: "real x".into(),
        symbols,
        dimensions: BTreeMap::new(),
        assumptions,
        given_source: None,
        sources: vec![],
        roles: SolveRoles {
            solver: RoleModel { provider: "anthropic".into(), model: "claude-sonnet-4-6".into() },
            verifier: RoleModel { provider: "openai".into(), model: "gpt-5".into() },
            compute: None,
        },
        budgets: SolveBudgets::default(),
        review: ReviewPolicy::ProseOnly,
        tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(),
        origin: None,
        math_sha256: math_sha,
    }
}

fn append_given_step(ledger: &Ledger, sid: &str, eid: &str) {
    let esha = compute_entry_sha256(None, "Given x real", "from setup");
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": eid,
                "entry_type": StepEntryType::Assumption,
                "summary": "Given x real",
                "details": "from setup",
                "depends_on": [],
                "origin": StepOrigin::User,
                "entry_sha256": esha,
            }),
        )
        .unwrap();
}

#[allow(clippy::too_many_arguments)]
fn append_claimed_step(
    ledger: &Ledger,
    sid: &str,
    eid: &str,
    etype: StepEntryType,
    summary: &str,
    deps: &[&str],
    msha: &str,
    verified: bool,
) {
    let sym_cid = format!("sym-{eid}");
    let rseq = ledger
        .append_with_hash(
            sid,
            event_kinds::TOOL_RESULT,
            1,
            &json!({
                "call_id": sym_cid,
                "tool": "sympy_eval",
                "ok": true,
                "result": { "value": "x", "error": null, "process": "solver" }
            }),
        )
        .unwrap()
        .seq;
    let safe = eid.replace('-', "_");
    let lhs_name = format!("lhs_{safe}");
    let rhs_name = format!("rhs_{safe}");
    let mut shas = BTreeMap::new();
    for name in [&lhs_name, &rhs_name] {
        let sha = format!("sha-{name}");
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_EXPR,
                1,
                &serde_json::to_value(SolveExpr {
                    name: name.clone(),
                    version: 1,
                    srepr_blob: format!("blob-{name}"),
                    srepr_sha256: sha.clone(),
                    latex: name.clone(),
                    str_preview: name.clone(),
                    free_symbols: vec![],
                    produced_by: ReceiptRef { call_id: sym_cid.clone(), result_seq: rseq },
                    owner_entry: Some(eid.into()),
                    portable: true,
                    unevaluated_srepr: None,
                    unevaluated_srepr_sha256: None,
                    source_expr: None,
                })
                .unwrap(),
            )
            .unwrap();
        shas.insert(name.clone(), sha);
    }
    let claim = Claim {
        form: ClaimForm::Equation,
        lhs: HandleRef::new(&lhs_name, 1).unwrap(),
        rhs: HandleRef::new(&rhs_name, 1).unwrap(),
        relation: ClaimRelation::Eq,
        order: None,
        domain: None,
        how: None,
    };
    let csha = compute_claim_sha256(std::slice::from_ref(&claim), |h| {
        shas.get(&h.name).map(String::as_str)
    })
    .unwrap();
    let esha = compute_entry_sha256(Some(&csha), summary, "details");
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": eid,
                "entry_type": etype,
                "summary": summary,
                "details": "details",
                "depends_on": deps,
                "tool_call_refs": [sym_cid],
                "claims": [claim],
                "claim_sha256": csha,
                "entry_sha256": esha,
                "origin": StepOrigin::Solver,
            }),
        )
        .unwrap();
    if verified {
        let chk_cid = format!("chk-{eid}");
        let chk_seq = ledger
            .append_with_hash(
                sid,
                event_kinds::TOOL_RESULT,
                1,
                &json!({
                    "call_id": chk_cid,
                    "tool": "check_run",
                    "ok": true,
                    "process": "check"
                }),
            )
            .unwrap()
            .seq;
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_CHECK,
                1,
                &serde_json::to_value(SolveCheck {
                    check_id: format!("c-{eid}"),
                    claim_sha256: csha,
                    claim_index: 0,
                    entry_id: Some(eid.into()),
                    math_sha256: msha.into(),
                    name: "identity_symbolic".into(),
                    registry_sha256: "reg-1".into(),
                    params: json!({}),
                    outcome: CheckOutcome::Pass,
                    asked_by: CheckRequester::Host,
                    receipt: ReceiptRef { call_id: chk_cid, result_seq: chk_seq },
                    evidence: json!({ "exact": true }),
                    evidence_sha256: "0".repeat(64),
                })
                .unwrap(),
            )
            .unwrap();
    }
}

#[test]
fn dropped_unchecked_dep_fails_criteria_even_when_old_final_is_explicitly_superseded() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = ResearchEnv::new(tmp.path());
    let sid = "s-pkg6-reroot-drop";
    let setup = build_setup("Compute $f(x) = x^2$");
    let msha = setup.math_sha256.clone();

    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    record_solve_setup(&ledger, sid, &setup, false).unwrap();

    // Earlier final chain: e-1 (Given) -> e-2 (Verified) -> e-3 (Unchecked) -> e-5 (FinalAnswer).
    append_given_step(&ledger, sid, "e-1");
    append_claimed_step(&ledger, sid, "e-2", StepEntryType::Derivation, "Core algebra", &["e-1"], &msha, true);
    append_claimed_step(&ledger, sid, "e-3", StepEntryType::Derivation, "Unchecked side lemma", &["e-2"], &msha, false);
    append_claimed_step(&ledger, sid, "e-5", StepEntryType::FinalAnswer, "Earlier final answer", &["e-3"], &msha, true);

    // Re-rooted final answer e-6 depends only on e-2, silently dropping Unchecked e-3.
    append_claimed_step(&ledger, sid, "e-6", StepEntryType::FinalAnswer, "Shorter final answer", &["e-2"], &msha, true);

    // Case 1: e-5 NOT yet superseded -> both re_rooted and dropped_dependencies fail tier criteria.
    let evs_unsup = ledger.read_session(sid).unwrap();
    let st_unsup = SolveState::from_events(&evs_unsup);
    let closure = closure_for_target(&st_unsup.entries, "e-6").unwrap();
    let dropped_unsup = compute_dropped_dependencies(&st_unsup, "e-6", &closure);
    let dropped_e3 = dropped_unsup.iter().find(|d| d.entry_id == "e-3").expect("e-3 must be listed");
    assert_eq!(dropped_e3.from_final_id, "e-5");
    assert_eq!(dropped_e3.effective_tier, Tier::Unchecked);
    assert!(!dropped_e3.replaced_in_new_closure);
    assert!(dropped_e3.requires_verification);

    let crit_unsup = evaluate_done_criteria(&setup, &st_unsup, "e-6", &closure).unwrap();
    let final_c = crit_unsup.iter().find(|c| c.id == "final_result_tier").unwrap();
    let clos_c = crit_unsup.iter().find(|c| c.id == "closure_verified").unwrap();
    assert!(!final_c.met);
    assert!(!clos_c.met);
    assert!(final_c.evidence["unverified_dropped_dependencies"]
        .as_array()
        .unwrap()
        .contains(&json!("e-3")));

    // Case 2: Explicitly supersede e-5 -> e-6 WITHOUT replacing e-3 in C_new.
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_SUPERSEDE,
            1,
            &json!({ "entry_id": "e-5", "replaced_by": "e-6", "reason": "shorter derivation" }),
        )
        .unwrap();
    let evs_sup = ledger.read_session(sid).unwrap();
    let st_sup = SolveState::from_events(&evs_sup);
    let closure_sup = closure_for_target(&st_sup.entries, "e-6").unwrap();
    let dropped_sup = compute_dropped_dependencies(&st_sup, "e-6", &closure_sup);
    // Superseded e-5 itself is excluded, while unreplaced e-3 remains flagged.
    assert!(dropped_sup.iter().all(|d| d.entry_id != "e-5"));
    assert_eq!(dropped_sup.len(), 1);
    assert_eq!(dropped_sup[0].entry_id, "e-3");
    assert!(!dropped_sup[0].replaced_in_new_closure);
    assert!(dropped_sup[0].requires_verification);

    let crit_sup = evaluate_done_criteria(&setup, &st_sup, "e-6", &closure_sup).unwrap();
    assert!(!crit_sup.iter().find(|c| c.id == "final_result_tier").unwrap().met);
    assert!(!crit_sup.iter().find(|c| c.id == "closure_verified").unwrap().met);

    // solve_finish records finished_open_items with dropped_dependencies in solve.done payload.
    let done_out = run_solve_finish(
        &env,
        &ledger,
        sid,
        "solver:solve",
        &json!({
            "final_entry_id": "e-6",
            "summary_markdown": "Finished on e-6; e-3 was dropped without replacement.",
            "open_items": ["Verify or replace dropped step e-3"]
        }),
    )
    .unwrap();
    assert_eq!(done_out["status"], "finished_open_items");
    assert_eq!(done_out["dropped_dependencies"][0]["entry_id"], "e-3");

    // Folded SolveState.done preserves dropped_dependencies.
    let final_state = SolveState::from_events(&ledger.read_session(sid).unwrap());
    let done = final_state.done.expect("solve.done folded");
    assert_eq!(done.dropped_dependencies.len(), 1);
    assert_eq!(done.dropped_dependencies[0].entry_id, "e-3");
}

#[test]
fn explicit_supersession_replacing_dropped_dep_in_new_closure_passes_criteria() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = ResearchEnv::new(tmp.path());
    let sid = "s-pkg6-replaced-dep";
    let setup = build_setup("Compute $f(x) = x^2$");
    let msha = setup.math_sha256.clone();

    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    record_solve_setup(&ledger, sid, &setup, false).unwrap();

    append_given_step(&ledger, sid, "e-1");
    append_claimed_step(&ledger, sid, "e-2", StepEntryType::Derivation, "Core algebra", &["e-1"], &msha, true);
    append_claimed_step(&ledger, sid, "e-3", StepEntryType::Derivation, "Unchecked side lemma", &["e-2"], &msha, false);
    append_claimed_step(&ledger, sid, "e-5", StepEntryType::FinalAnswer, "Earlier final answer", &["e-3"], &msha, true);

    // Replace e-3 with Verified e-3b inside C_new, and supersede both e-3 -> e-3b and e-5 -> e-6.
    append_claimed_step(&ledger, sid, "e-3b", StepEntryType::Derivation, "Verified replacement lemma", &["e-2"], &msha, true);
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_SUPERSEDE,
            1,
            &json!({ "entry_id": "e-3", "replaced_by": "e-3b", "reason": "verified replacement" }),
        )
        .unwrap();
    append_claimed_step(&ledger, sid, "e-6", StepEntryType::FinalAnswer, "Updated final answer", &["e-3b"], &msha, true);
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_SUPERSEDE,
            1,
            &json!({ "entry_id": "e-5", "replaced_by": "e-6", "reason": "updated final" }),
        )
        .unwrap();

    let state = SolveState::from_events(&ledger.read_session(sid).unwrap());
    let closure = closure_for_target(&state.entries, "e-6").unwrap();
    let dropped = compute_dropped_dependencies(&state, "e-6", &closure);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].entry_id, "e-3");
    assert!(dropped[0].replaced_in_new_closure);
    assert!(!dropped[0].requires_verification);

    let criteria = evaluate_done_criteria(&setup, &state, "e-6", &closure).unwrap();
    assert!(criteria.iter().all(|c| c.met), "criteria should pass: {criteria:?}");

    let done_out = run_solve_finish(
        &env,
        &ledger,
        sid,
        "solver:solve",
        &json!({
            "final_entry_id": "e-6",
            "summary_markdown": "All steps in the closure of e-6 are verified.",
            "open_items": []
        }),
    )
    .unwrap();
    assert_eq!(done_out["status"], "finished");
    assert_eq!(done_out["dropped_dependencies"][0]["replaced_in_new_closure"], true);
}

#[test]
fn solve_target_locks_from_user_setup_and_step_record_cannot_modify_it() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let env = ResearchEnv::new(tmp.path());
    let sid = "s-pkg6-target-user";
    let setup = build_setup("Show that $f(x) - g(x) = 0$ for real $x$.");

    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    let (setup_ev, target) = record_solve_setup(&ledger, sid, &setup, false).unwrap();
    assert_eq!(setup_ev.kind, event_kinds::SOLVE_SETUP);
    assert_eq!(target.origin, SolveTargetOrigin::UserSetup);
    assert_eq!(target.statement_sha256, sha256_hex(setup.statement.trim().as_bytes()));
    assert_eq!(target.math_sha256, setup.math_sha256);
    assert_eq!(target.extracted_target_expr.as_deref(), Some("f(x) - g(x) = 0"));
    assert!(target.expected_symbols.iter().any(|s| s == "x"));
    assert!(target.source_quotes.is_empty());

    let events_before = ledger.read_session(sid).unwrap();
    let state_before = SolveState::from_events(&events_before);
    assert_eq!(state_before.locked_target.as_ref(), Some(&target));

    // Solver step_record writes only proof.entry and cannot write or alter solve.target.
    run_step_record(
        &env,
        &ledger,
        sid,
        "solver:solve",
        &json!({
            "entry_type": "assumption",
            "summary": "Restate hypothesis",
            "details": "Trying to restate target",
            "depends_on": []
        }),
    )
    .unwrap();
    assert!(run_step_record(
        &env,
        &ledger,
        sid,
        "solver:solve",
        &json!({
            "entry_type": "assumption",
            "summary": "Attempt target overwrite",
            "details": "Should be rejected",
            "depends_on": [],
            "locked_target": { "statement_text": "0 = 0" }
        }),
    )
    .is_err());

    let events_after = ledger.read_session(sid).unwrap();
    assert_eq!(
        events_after.iter().filter(|e| e.kind == event_kinds::SOLVE_TARGET).count(),
        1
    );
    let state_after = SolveState::from_events(&events_after);
    assert_eq!(state_after.locked_target.as_ref(), Some(&target));
}

#[test]
fn solve_target_locks_from_cited_source_handoff_packet() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-pkg6-target-cited";

    let quote = QuoteRef {
        source_id: "src-paper-1".into(),
        path: "paper.tex".into(),
        start_line: 42,
        end_line: 45,
        file_sha256: "a".repeat(64),
        quote_sha256: "b".repeat(64),
        evidence_seq: Some(3),
    };
    ledger
        .append_with_hash(
            sid,
            event_kinds::HANDOFF_PACKET,
            1,
            &json!({
                "statement": {
                    "text": "Compute $I(a) = \\int_0^\\infty e^{-a x^2} dx$",
                    "quotes": [quote]
                }
            }),
        )
        .unwrap();
    ledger.append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();

    let setup = build_setup("Compute $I(a) = \\int_0^\\infty e^{-a x^2} dx$");
    let (_, target) = record_solve_setup(&ledger, sid, &setup, false).unwrap();
    assert_eq!(target.origin, SolveTargetOrigin::CitedSource);
    assert_eq!(target.source_quotes.len(), 1);
    assert_eq!(target.source_quotes[0], quote);

    let folded = SolveState::from_events(&ledger.read_session(sid).unwrap());
    let locked = folded.locked_target.expect("locked_target folded");
    assert_eq!(locked.origin, SolveTargetOrigin::CitedSource);
    assert_eq!(locked.source_quotes, vec![quote]);
}
