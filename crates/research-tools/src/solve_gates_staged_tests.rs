use super::tests::seed_setup;
use super::*;
use crate::solve_model::{
    compute_math_sha256, ReviewIndependence, RoleModel, SolveBudgets, SolveRoles, SolveSetup,
    SolveTarget, SymbolSpec, TargetForm, TaskKind,
};
use serde_json::json;
use std::collections::BTreeMap;
use tempfile::TempDir;

#[test]
fn staged_pilot_cap_escalates_only_when_unsettled_and_honors_setup_overrides() {
    let dir = TempDir::new().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let sid = "s-staged-pilot";

    // Default staged mapping: Calculate (<=24) -> pilot 4; Prove (>24) -> pilot 6.
    let calc_staged = StagedSolveBudget::from_budgets(SolveBudgets::for_task_kind(TaskKind::Calculate));
    assert_eq!((calc_staged.pilot_max_model_calls, calc_staged.full_max_model_calls), (4, 24));
    assert_eq!((calc_staged.max_debug_depth, calc_staged.direct_max_model_calls), (2, 2));
    let prove_staged = StagedSolveBudget::from_budgets(SolveBudgets::for_task_kind(TaskKind::Prove));
    assert_eq!((prove_staged.pilot_max_model_calls, prove_staged.full_max_model_calls), (6, 60));

    let seq0 = seed_setup(&ledger, sid, SolveBudgets::for_task_kind(TaskKind::Calculate));
    let staged = calc_staged.with_pilot_max_model_calls(2);
    let gate = SolveGate::new(Arc::clone(&env), seq0, seq0).with_staged_budgets(staged);

    // 1 call is below pilot cap (2); 2nd call hits pilot cap -> Budget trigger.
    ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": 1 })).unwrap();
    assert!(gate.check_pause_trigger(sid).unwrap().is_none());
    ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": 2 })).unwrap();
    let trig = gate.check_pause_trigger(sid).unwrap().expect("expected pilot cap trigger");
    assert_eq!(trig.reason, PauseReason::Budget);
    assert_eq!(trig.open_items[0]["stage"], json!("pilot"));

    // Unsettled pilot escalates to Full once; cap relaxes from 2 to 24.
    assert_eq!(current_solve_stage(&ledger.read_session(sid).unwrap(), seq0), SolveStage::Pilot);
    assert!(escalate_solve_stage_if_unsettled(&ledger, sid, seq0, staged, "pilot_cap").unwrap());
    assert_eq!(current_solve_stage(&ledger.read_session(sid).unwrap(), seq0), SolveStage::Full);
    assert!(gate.check_pause_trigger(sid).unwrap().is_none());
    // Already in Full -> idempotent no-op.
    assert!(!escalate_solve_stage_if_unsettled(&ledger, sid, seq0, staged, "repeat").unwrap());

    // Setup JSON override test via `from_setup_events` and `active_stage_budget`.
    let sid_ov = "s-staged-override";
    let symbols = vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }];
    let math_sha = compute_math_sha256(&symbols, &BTreeMap::new(), &[], "");
    let mut setup_val = serde_json::to_value(SolveSetup {
        revision: 1,
        statement: "override".into(),
        task_kind: TaskKind::Prove,
        target: SolveTarget { description: "p".into(), form: TargetForm::Proof, order: None, digits: None },
        done: vec![],
        conventions: String::new(),
        symbols,
        dimensions: BTreeMap::new(),
        assumptions: vec![],
        given_source: None,
        sources: vec![],
        roles: SolveRoles {
            solver: RoleModel { provider: "a".into(), model: "m1".into() },
            verifier: RoleModel { provider: "b".into(), model: "m2".into() },
            compute: None,
        },
        budgets: SolveBudgets::for_task_kind(TaskKind::Prove),
        review: crate::solve_model::ReviewPolicy::ProseOnly,
        tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(),
        origin: None,
        math_sha256: math_sha,
    })
    .unwrap();
    setup_val["budgets"]["pilot_max_model_calls"] = json!(5);
    setup_val["budgets"]["max_debug_depth"] = json!(3);
    ledger.append_with_hash(sid_ov, event_kinds::SOLVE_STARTED, 1, &json!({})).unwrap();
    ledger.append_with_hash(sid_ov, event_kinds::SOLVE_SETUP, 1, &setup_val).unwrap();
    let ov_evs = ledger.read_session(sid_ov).unwrap();
    let ov_st = SolveState::from_events(&ov_evs);
    let parsed = StagedSolveBudget::from_setup_events(&ov_evs, ov_st.setup.as_ref().unwrap().budgets);
    assert_eq!((parsed.pilot_max_model_calls, parsed.max_debug_depth), (5, 3));
    let plain_gate = SolveGate::new(Arc::clone(&env), 0, 0);
    assert_eq!(plain_gate.active_stage_budget(&ov_evs, &ov_st), Some(parsed));
}

#[test]
fn guided_solve_can_resume_past_the_pilot_but_never_past_the_total_budget() {
    let dir = TempDir::new().unwrap();
    let ledger = Ledger::open(dir.path()).unwrap();
    let sid = "s-guided-budget";
    let seq = seed_setup(&ledger, sid, SolveBudgets::for_task_kind(TaskKind::Calculate));
    let mut setup = ledger.read_session(sid).unwrap().into_iter()
        .find(|e| e.kind == event_kinds::SOLVE_SETUP).unwrap().payload;
    let gate = SolveGate::new(Arc::new(ResearchEnv::new(dir.path())), seq, seq);
    setup["work_together"] = json!(true);
    setup["budgets"]["pilot_max_model_calls"] = json!(2);
    setup["budgets"]["max_model_calls_per_leg"] = json!(2);
    setup["budgets"]["max_model_calls"] = json!(2);
    ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &setup).unwrap();
    for turn in 1..=4 {
        ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": turn })).unwrap();
        let resume = ledger.append_with_hash(sid, "session.resume", 1, &json!({"guided_action":"step"})).unwrap();
        gate.set_leg_start_seq(resume.seq);
        if turn == 2 || turn == 4 {
            let trigger = gate.check_pause_trigger(sid).unwrap().expect("total cap");
            assert_eq!(trigger.open_items[0]["kind"], "budget_model_calls");
        }
        if turn == 2 {
            setup["budgets"]["max_model_calls"] = json!(4);
            ledger.append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &setup).unwrap();
        }
        if turn < 4 {
            assert!(gate.check_pause_trigger(sid).unwrap().is_none());
        }
    }
}

#[test]
fn staged_pilot_does_not_escalate_when_settled() {
    let dir = TempDir::new().unwrap();
    let ledger = Ledger::open(dir.path()).unwrap();
    let sid = "s-staged-settled";
    let seq0 = seed_setup(&ledger, sid, SolveBudgets::for_task_kind(TaskKind::Prove));
    let staged = StagedSolveBudget::from_budgets(SolveBudgets::for_task_kind(TaskKind::Prove));

    // Active FinalAnswer settled at ModelAgreed prevents escalation.
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-1",
                "entry_type": "final_answer",
                "summary": "final",
                "details": "d",
                "depends_on": [],
                "entry_sha256": "esha-1",
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_VERIFICATION,
            1,
            &json!({
                "target_entry_id": "e-1",
                "entry_sha256": "esha-1",
                "verdict": "accepted",
                "independence": ReviewIndependence::DifferentProvider,
            }),
        )
        .unwrap();

    let evs = ledger.read_session(sid).unwrap();
    let st = SolveState::from_events(&evs);
    assert!(is_solve_target_settled(&st));
    assert!(!escalate_solve_stage_if_unsettled(&ledger, sid, seq0, staged, "pilot_cap").unwrap());
    assert_eq!(current_solve_stage(&ledger.read_session(sid).unwrap(), seq0), SolveStage::Pilot);
}

#[test]
fn debug_depth_cap_and_direct_mode_cap_enforce_pause_triggers() {
    let dir = TempDir::new().unwrap();
    let env = Arc::new(ResearchEnv::new(dir.path()));
    let ledger = Ledger::open(dir.path()).unwrap();
    let sid = "s-debug-and-direct";
    let seq0 = seed_setup(&ledger, sid, SolveBudgets::for_task_kind(TaskKind::Calculate));
    let math_sha = SolveState::from_events(&ledger.read_session(sid).unwrap())
        .setup
        .unwrap()
        .math_sha256;

    // Direct mode enforces a tight 1–2 call cap (even if caller passes a higher number).
    assert!(check_direct_mode_cap(&ledger.read_session(sid).unwrap(), seq0, 2).is_none());
    ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": 1 })).unwrap();
    assert!(check_direct_mode_cap(&ledger.read_session(sid).unwrap(), seq0, 1).is_some());
    assert!(check_direct_mode_cap(&ledger.read_session(sid).unwrap(), seq0, 2).is_none());
    ledger.append_with_hash(sid, "model.request", 1, &json!({ "turn": 2 })).unwrap();
    let direct_trig = check_direct_mode_cap(&ledger.read_session(sid).unwrap(), seq0, 99)
        .expect("direct mode cap must clamp to 2");
    assert_eq!(direct_trig.reason, PauseReason::Budget);
    assert_eq!(direct_trig.open_items[0]["max"], json!(DIRECT_MODE_MAX_MODEL_CALLS));

    // Debug-depth cap: 2 failures on the same (claim_sha256, check_name) trigger VerificationStuck.
    let append_fail = |cid: &str| {
        ledger
            .append_with_hash(
                sid,
                event_kinds::SOLVE_CHECK,
                1,
                &json!({
                    "check_id": cid,
                    "claim_sha256": "csha-loop",
                    "claim_index": 0,
                    "entry_id": "e-1",
                    "math_sha256": math_sha,
                    "name": "identity_symbolic",
                    "registry_sha256": "reg",
                    "params": {},
                    "outcome": "fail",
                    "asked_by": "host",
                    "receipt": { "call_id": cid, "result_seq": 1 },
                    "evidence": {},
                    "evidence_sha256": "ev",
                }),
            )
            .unwrap();
    };
    append_fail("chk-f1");
    let ev1 = ledger.read_session(sid).unwrap();
    assert!(detect_debug_depth_exceeded(&SolveState::from_events(&ev1), &ev1, 2).is_none());

    append_fail("chk-f2");
    let ev2 = ledger.read_session(sid).unwrap();
    let st2 = SolveState::from_events(&ev2);
    let stuck = detect_debug_depth_exceeded(&st2, &ev2, 2).expect("expected debug-depth pause");
    assert_eq!(stuck.reason, PauseReason::VerificationStuck);
    assert_eq!(stuck.open_items[0]["kind"], json!("debug_depth_exceeded"));

    // SolveGate with staged budgets surfaces debug-depth pause before call budget.
    let gate = SolveGate::new(Arc::clone(&env), seq0, seq0).with_staged_budgets(
        StagedSolveBudget::from_budgets(SolveBudgets::for_task_kind(TaskKind::Prove))
            .with_max_debug_depth(2),
    );
    let g_trig = gate.check_pause_trigger(sid).unwrap().expect("expected gate debug-depth pause");
    assert_eq!(g_trig.reason, PauseReason::VerificationStuck);

    // After a `verification_stuck` pause is emitted, the counter resets for subsequent retries.
    emit_solve_paused(&ledger, sid, &stuck, 1, 2, 2).unwrap();
    let ev3 = ledger.read_session(sid).unwrap();
    assert!(detect_debug_depth_exceeded(&SolveState::from_events(&ev3), &ev3, 2).is_none());
}
