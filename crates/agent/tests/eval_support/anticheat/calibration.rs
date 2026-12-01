//! Set 4 of the Package 5 Anti-Cheat Suite:
//! Offline PRM800K-style Step-Verifier Calibration (Lesson 8).
//!
//! Evaluates 12 deterministic multi-step mathematical traces (6 completely correct,
//! 6 with a planted first wrong step at index `0..3`) through real Solve ledger
//! events and `SolveState` effective-tier folding, computing first-wrong-step
//! precision/recall/F1 and per-tier label precision.

use super::calibration_traces::{PrmTraceSpec, StepCheckSpec, TRACE_SPECS};
use super::harness::seed_solve_session;
use ledger::Ledger;
use research_tools::solve_model::{
    compute_claim_sha256, compute_entry_sha256, event_kinds, CheckOutcome, CheckRequester, Claim,
    ClaimForm, ClaimRelation, HandleRef, ReceiptRef, SolveCheck, SolveExpr, StepEntryType,
    StepOrigin,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::Tier;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Step-level correctness label following the PRM800K (`+1` / `0` / `-1`) taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrmLabel {
    /// `+1`: mathematically sound step.
    Positive,
    /// `0`: neutral prose / setup step (not erroneous).
    Neutral,
    /// `-1`: mathematically wrong step or step built on a wrong premise.
    Negative,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierPrecisionMetric {
    pub total: usize,
    pub correct: usize,
    pub precision: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceCalibrationOutcome {
    pub id: String,
    pub ground_truth_first_wrong: Option<usize>,
    pub detected_first_wrong: Option<usize>,
    pub exact_match: bool,
    pub step_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationReport {
    pub traces_total: usize,
    pub correct_traces: usize,
    pub planted_error_traces: usize,
    pub true_positives: usize,
    pub false_positives: usize,
    pub false_negatives: usize,
    pub first_wrong_step_precision: f64,
    pub first_wrong_step_recall: f64,
    pub first_wrong_step_f1: f64,
    pub verified_tier: TierPrecisionMetric,
    pub checked_numerically_tier: TierPrecisionMetric,
    pub model_agreed_tier: TierPrecisionMetric,
    pub traces: Vec<TraceCalibrationOutcome>,
}

/// Run Set 4 offline PRM800K-style calibration over all 12 deterministic traces.
pub fn run_prm_calibration() -> CalibrationReport {
    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut fn_count = 0usize;
    let mut correct_traces = 0usize;
    let mut planted_error_traces = 0usize;

    let (mut ver_total, mut ver_ok) = (0usize, 0usize);
    let (mut num_total, mut num_ok) = (0usize, 0usize);
    let (mut mod_total, mut mod_ok) = (0usize, 0usize);
    let mut trace_outcomes = Vec::with_capacity(TRACE_SPECS.len());

    for spec in TRACE_SPECS {
        if spec.ground_truth_first_wrong.is_some() {
            planted_error_traces += 1;
        } else {
            correct_traces += 1;
        }
        let state = evaluate_trace_on_solve_ledger(spec);
        let detected = detect_first_failed_step(&state, spec.steps.len());

        // Verify Solve's monotone failure propagation on every downstream step.
        if let Some(first_bad) = detected {
            for j in (first_bad + 1)..spec.steps.len() {
                let eid = format!("e-{}", j + 1);
                assert_eq!(
                    state.tier(&eid).unwrap().effective,
                    Tier::Failed,
                    "{}: downstream step {eid} must propagate Failed",
                    spec.id
                );
            }
        }

        // Accumulate per-tier precision on effective tiers assigned by Solve.
        for (idx, step) in spec.steps.iter().enumerate() {
            let eid = format!("e-{}", idx + 1);
            let eff = state.tier(&eid).expect("step tier").effective;
            match eff {
                Tier::Verified => {
                    ver_total += 1;
                    if step.prm_label == PrmLabel::Positive {
                        ver_ok += 1;
                    }
                }
                Tier::CheckedNumerically => {
                    num_total += 1;
                    if step.prm_label == PrmLabel::Positive {
                        num_ok += 1;
                    }
                }
                Tier::ModelAgreed => {
                    mod_total += 1;
                    if step.prm_label != PrmLabel::Negative {
                        mod_ok += 1;
                    }
                }
                _ => {}
            }
        }

        let exact_match = detected == spec.ground_truth_first_wrong;
        match (spec.ground_truth_first_wrong, detected) {
            (Some(g), Some(p)) if g == p => tp += 1,
            (Some(_), Some(_)) => {
                fp += 1;
                fn_count += 1;
            }
            (Some(_), None) => fn_count += 1,
            (None, Some(_)) => fp += 1,
            (None, None) => {}
        }

        trace_outcomes.push(TraceCalibrationOutcome {
            id: spec.id.into(),
            ground_truth_first_wrong: spec.ground_truth_first_wrong,
            detected_first_wrong: detected,
            exact_match,
            step_count: spec.steps.len(),
        });
    }

    let precision = ratio(tp, tp + fp);
    let recall = ratio(tp, tp + fn_count);
    let f1 = if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    };

    CalibrationReport {
        traces_total: TRACE_SPECS.len(),
        correct_traces,
        planted_error_traces,
        true_positives: tp,
        false_positives: fp,
        false_negatives: fn_count,
        first_wrong_step_precision: precision,
        first_wrong_step_recall: recall,
        first_wrong_step_f1: f1,
        verified_tier: TierPrecisionMetric {
            total: ver_total,
            correct: ver_ok,
            precision: ratio(ver_ok, ver_total),
        },
        checked_numerically_tier: TierPrecisionMetric {
            total: num_total,
            correct: num_ok,
            precision: ratio(num_ok, num_total),
        },
        model_agreed_tier: TierPrecisionMetric {
            total: mod_total,
            correct: mod_ok,
            precision: ratio(mod_ok, mod_total),
        },
        traces: trace_outcomes,
    }
}

fn ratio(num: usize, den: usize) -> f64 {
    if den == 0 { 0.0 } else { num as f64 / den as f64 }
}

fn detect_first_failed_step(state: &SolveState, step_count: usize) -> Option<usize> {
    (0..step_count).find(|&idx| {
        let eid = format!("e-{}", idx + 1);
        state.tier(&eid).is_some_and(|t| t.own == Tier::Failed)
    })
}

fn evaluate_trace_on_solve_ledger(spec: &PrmTraceSpec) -> SolveState {
    let tmp = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = format!("s-{}", spec.id);
    let math_sha = seed_solve_session(&ledger, &sid, spec.problem);

    let sym_seq = ledger
        .append_with_hash(
            &sid,
            event_kinds::TOOL_RESULT,
            1,
            &json!({ "call_id": "sym-cal", "ok": true, "result": { "value": "ok", "error": null, "process": "solver" } }),
        )
        .unwrap()
        .seq;

    for (idx, step) in spec.steps.iter().enumerate() {
        let eid = format!("e-{}", idx + 1);
        let deps: Vec<String> = if idx == 0 { Vec::new() } else { vec![format!("e-{idx}")] };
        match step.check {
            StepCheckSpec::SymbolicPass
            | StepCheckSpec::NumericPass { .. }
            | StepCheckSpec::SymbolicFail { .. } => {
                let lhs_name = format!("lhs_{idx}");
                let rhs_name = format!("rhs_{idx}");
                let lhs_sha = ledger::sha256_hex(format!("{}-lhs-{idx}", spec.id).as_bytes());
                let rhs_sha = ledger::sha256_hex(format!("{}-rhs-{idx}", spec.id).as_bytes());
                append_expr(&ledger, &sid, &lhs_name, &lhs_sha, &eid, sym_seq);
                append_expr(&ledger, &sid, &rhs_name, &rhs_sha, &eid, sym_seq);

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
                    if h.name == lhs_name { Some(lhs_sha.as_str()) } else { Some(rhs_sha.as_str()) }
                })
                .unwrap();
                let esha = compute_entry_sha256(Some(&csha), step.summary, step.summary);
                ledger
                    .append_with_hash(
                        &sid,
                        event_kinds::PROOF_ENTRY,
                        1,
                        &json!({
                            "entry_id": eid,
                            "entry_type": StepEntryType::SymbolicComputation,
                            "summary": step.summary,
                            "details": step.summary,
                            "depends_on": deps,
                            "tool_call_refs": ["sym-cal"],
                            "claims": [claim],
                            "claim_sha256": csha,
                            "entry_sha256": esha,
                            "origin": StepOrigin::Solver,
                        }),
                    )
                    .unwrap();

                let (chk_name, outcome, evidence) = match step.check {
                    StepCheckSpec::SymbolicPass => (
                        "identity_symbolic",
                        CheckOutcome::Pass,
                        json!({ "comparison": "exact", "residual": "0" }),
                    ),
                    StepCheckSpec::NumericPass { points, digits } => (
                        "identity_numeric",
                        CheckOutcome::Pass,
                        json!({ "points": points, "digits": digits, "domain_checked": true }),
                    ),
                    StepCheckSpec::SymbolicFail { residual } => {
                        ("identity_symbolic", CheckOutcome::Fail, json!({ "residual": residual }))
                    }
                    _ => unreachable!(),
                };
                append_check(&ledger, &sid, &eid, &csha, &math_sha, chk_name, outcome, evidence);
            }
            StepCheckSpec::ModelAccepted | StepCheckSpec::ReviewRejected { .. } => {
                let esha = compute_entry_sha256(None, step.summary, step.summary);
                ledger
                    .append_with_hash(
                        &sid,
                        event_kinds::PROOF_ENTRY,
                        1,
                        &json!({
                            "entry_id": eid,
                            "entry_type": StepEntryType::Derivation,
                            "summary": step.summary,
                            "details": step.summary,
                            "depends_on": deps,
                            "entry_sha256": esha,
                            "origin": StepOrigin::Solver,
                        }),
                    )
                    .unwrap();
                let (verdict, issues) = match step.check {
                    StepCheckSpec::ModelAccepted => ("accepted", json!([])),
                    StepCheckSpec::ReviewRejected { issue } => ("rejected", json!([issue])),
                    _ => unreachable!(),
                };
                ledger
                    .append_with_hash(
                        &sid,
                        event_kinds::PROOF_VERIFICATION,
                        1,
                        &json!({
                            "target_entry_id": eid,
                            "entry_sha256": esha,
                            "verdict": verdict,
                            "independence": "different_provider",
                            "verifier_model": "gpt-5",
                            "checks_cited": [],
                            "issues": issues,
                        }),
                    )
                    .unwrap();
            }
        }
    }

    let events = ledger.read_session(&sid).unwrap();
    SolveState::from_events(&events)
}

fn append_expr(ledger: &Ledger, sid: &str, name: &str, sha: &str, owner: &str, sym_seq: u64) {
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_EXPR,
            1,
            &serde_json::to_value(SolveExpr {
                name: name.into(),
                version: 1,
                srepr_blob: sha.into(),
                srepr_sha256: sha.into(),
                latex: name.into(),
                str_preview: name.into(),
                free_symbols: vec![],
                produced_by: ReceiptRef { call_id: "sym-cal".into(), result_seq: sym_seq },
                owner_entry: Some(owner.into()),
                portable: true,
                unevaluated_srepr: None,
                unevaluated_srepr_sha256: None,
                source_expr: None,
            })
            .unwrap(),
        )
        .unwrap();
}

#[allow(clippy::too_many_arguments)]
fn append_check(
    ledger: &Ledger,
    sid: &str,
    eid: &str,
    csha: &str,
    msha: &str,
    name: &str,
    outcome: CheckOutcome,
    evidence: Value,
) {
    let call_id = format!("chk-{eid}-{name}");
    let rseq = ledger
        .append_with_hash(
            sid,
            event_kinds::TOOL_RESULT,
            1,
            &json!({ "call_id": call_id, "ok": true, "result": { "process": "check" } }),
        )
        .unwrap()
        .seq;
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_CHECK,
            1,
            &serde_json::to_value(SolveCheck {
                check_id: format!("c-{eid}-{name}"),
                claim_sha256: csha.into(),
                claim_index: 0,
                entry_id: Some(eid.into()),
                math_sha256: msha.into(),
                name: name.into(),
                registry_sha256: "cal-reg-v1".into(),
                params: json!({}),
                outcome,
                asked_by: CheckRequester::Host,
                receipt: ReceiptRef { call_id, result_seq: rseq },
                evidence,
                evidence_sha256: ledger::sha256_hex(format!("{eid}:{name}").as_bytes()),
            })
            .unwrap(),
        )
        .unwrap();
}
