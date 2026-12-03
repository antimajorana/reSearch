//! F2 regression: an exact passing `identity_symbolic` check grades a `value` claim like an
//! `equation` claim (`solve.md` 4.4 claim-form table), while the identical-sides and
//! receipt guards still hold.

use crate::solve_badge::{wording, Tier};
use crate::solve_model::{
    compute_claim_sha256, compute_entry_sha256, compute_math_sha256, event_kinds, CheckOutcome,
    CheckRequester, Claim, ClaimForm, ClaimRelation, HandleRef, ReceiptRef, ReviewPolicy,
    RoleModel, SolveBudgets, SolveCheck, SolveExpr, SolveRoles, SolveSetup, SolveTarget,
    StepEntryType, StepOrigin, TargetForm, TaskKind,
};
use crate::solve_state::SolveState;
use ledger::Event;
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Harness {
    seq: u64,
    state: SolveState,
}

impl Harness {
    fn new() -> Self {
        let mut h = Self { seq: 0, state: SolveState::new() };
        h.emit(event_kinds::SOLVE_STARTED, json!({}));
        let math_sha256 = compute_math_sha256(&[], &BTreeMap::new(), &[], "");
        let setup = SolveSetup {
            revision: 1,
            statement: "Basel sum value".into(),
            task_kind: TaskKind::Calculate,
            target: SolveTarget {
                description: "sum".into(),
                form: TargetForm::ClosedForm,
                order: None,
                digits: None,
            },
            done: vec![],
            conventions: String::new(),
            symbols: vec![],
            dimensions: BTreeMap::new(),
            assumptions: vec![],
            given_source: None,
            sources: vec![],
            roles: SolveRoles {
                solver: RoleModel { provider: "anthropic".into(), model: "solver-1".into() },
                verifier: RoleModel { provider: "openai".into(), model: "verifier-1".into() },
                compute: None,
            },
            budgets: SolveBudgets::default(),
            review: ReviewPolicy::ProseOnly,
            tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(),
            origin: None,
            math_sha256,
        };
        h.emit(event_kinds::SOLVE_SETUP, serde_json::to_value(setup).unwrap());
        h
    }

    fn emit(&mut self, kind: &str, payload: Value) -> u64 {
        self.seq += 1;
        let ev = Event {
            session: "s-own-tier-value".into(),
            seq: self.seq,
            ts_ms: (self.seq as i64) * 100,
            kind: kind.into(),
            schema_version: 1,
            payload,
            prev_hash: "0".repeat(64),
            event_hash: "2".repeat(64),
        };
        self.state.apply(&ev);
        self.seq
    }

    fn add_tool_run(&mut self, call_id: &str, tool: &str, process: &str) -> u64 {
        self.emit(event_kinds::TOOL_REQUEST, json!({"call_id": call_id, "tool": tool}));
        self.emit(
            event_kinds::TOOL_RESULT,
            json!({
                "call_id": call_id,
                "ok": true,
                "result": {
                    "value": "ok",
                    "error": Value::Null,
                    "code_sha256": format!("code-{call_id}"),
                    "process": process
                }
            }),
        )
    }

    fn add_expr(&mut self, name: &str, srepr_sha: &str, produced_by: (&str, u64)) -> HandleRef {
        let expr = SolveExpr {
            name: name.into(),
            version: 1,
            srepr_blob: format!("blob-{name}"),
            srepr_sha256: srepr_sha.into(),
            latex: name.into(),
            str_preview: name.into(),
            free_symbols: vec![],
            produced_by: ReceiptRef { call_id: produced_by.0.into(), result_seq: produced_by.1 },
            owner_entry: None,
            portable: true,
            unevaluated_srepr: None, unevaluated_srepr_sha256: None, source_expr: None,
        };
        let handle = expr.handle().unwrap();
        self.emit(event_kinds::SOLVE_EXPR, serde_json::to_value(expr).unwrap());
        handle
    }

    fn add_step(&mut self, id: &str, claims: Vec<Claim>) -> String {
        let claim_sha = compute_claim_sha256(&claims, |h| {
            self.state.handles.get(h).map(|e| e.srepr_sha256.as_str())
        })
        .unwrap();
        let entry_sha = compute_entry_sha256(Some(&claim_sha), id, "details");
        self.emit(
            event_kinds::PROOF_ENTRY,
            json!({
                "entry_id": id,
                "entry_type": StepEntryType::Result,
                "summary": id,
                "details": "details",
                "depends_on": [],
                "claims": claims,
                "claim_sha256": claim_sha,
                "entry_sha256": entry_sha,
                "origin": StepOrigin::Solver,
            }),
        );
        claim_sha
    }

    fn add_check(&mut self, claim_sha: &str, entry_id: &str, name: &str, outcome: CheckOutcome, evidence: Value) {
        let cid = format!("c-chk-{}", self.seq + 1);
        let rseq = self.add_tool_run(&cid, "check_run", "check");
        let math_sha = self.state.setup.as_ref().unwrap().math_sha256.clone();
        self.emit(
            event_kinds::SOLVE_CHECK,
            serde_json::to_value(SolveCheck {
                check_id: format!("chk-{}", self.seq + 1),
                claim_sha256: claim_sha.into(),
                claim_index: 0,
                entry_id: Some(entry_id.into()),
                math_sha256: math_sha,
                name: name.into(),
                registry_sha256: "reg-v1".into(),
                params: json!({}),
                outcome,
                asked_by: CheckRequester::Host,
                receipt: ReceiptRef { call_id: cid, result_seq: rseq },
                evidence,
                evidence_sha256: "ev-sha".into(),
            })
            .unwrap(),
        );
    }
}

fn value_claim(lhs: HandleRef, rhs: HandleRef) -> Claim {
    Claim {
        form: ClaimForm::Value,
        lhs,
        rhs,
        relation: ClaimRelation::Eq,
        order: None,
        domain: None,
        how: None,
    }
}

fn exact_pass_evidence() -> Value {
    json!({"comparison": "exact", "exact": true, "float_free": true, "residual_srepr": "Integer(0)", "guard_points": 12})
}

#[test]
fn value_claim_exact_identity_symbolic_pass_is_verified_even_from_one_call() {
    let mut h = Harness::new();
    // Both sides come from the SAME sympy call (same code hash), as in the Basel ledger.
    let r = h.add_tool_run("c-basel", "sympy_eval", "solver");
    let sum = h.add_expr("basel_sum", "sha-sum", ("c-basel", r));
    let val = h.add_expr("basel_value", "sha-pi2-6", ("c-basel", r));
    let csha = h.add_step("e-1", vec![value_claim(sum, val)]);
    h.add_check(&csha, "e-1", "identity_symbolic", CheckOutcome::Pass, exact_pass_evidence());

    let tier = h.state.tier("e-1").unwrap();
    assert_eq!(tier.own, Tier::Verified, "exact symbolic pass on a value claim must grade");
    assert!(tier.sublabels.contains(&wording::SUBLABEL_SYMBOLIC.to_string()), "{:?}", tier.sublabels);
}

#[test]
fn value_claim_identity_symbolic_without_exact_evidence_stays_unchecked() {
    for ev in [json!({}), json!({"comparison": "exact", "exact": false}), json!({"comparison": "numeric"})] {
        let mut h = Harness::new();
        let r = h.add_tool_run("c-1", "sympy_eval", "solver");
        let a = h.add_expr("A", "sa", ("c-1", r));
        let b = h.add_expr("B", "sb", ("c-1", r));
        let csha = h.add_step("e-1", vec![value_claim(a, b)]);
        h.add_check(&csha, "e-1", "identity_symbolic", CheckOutcome::Pass, ev.clone());
        assert_eq!(h.state.tier("e-1").unwrap().own, Tier::Unchecked, "evidence {ev}");
    }
}

/// Review finding (F2): a floating-point side (e.g. a quadrature result 0.5) compared with an
/// exact constant (1/2) passes identity_symbolic exactly, but must not grade Verified "symbolic".
#[test]
fn value_claim_float_vs_rational_identity_symbolic_pass_stays_unchecked() {
    let float_side = json!({"comparison": "exact", "exact": true, "float_free": false, "residual_srepr": "Integer(0)"});
    let legacy = json!({"comparison": "exact", "exact": true, "residual_srepr": "Integer(0)"});
    for ev in [float_side, legacy] {
        let mut h = Harness::new();
        let r = h.add_tool_run("c-quad", "sympy_eval", "solver");
        let quad = h.add_expr("quad", "sha-float-0.5", ("c-quad", r));
        let half = h.add_expr("half", "sha-rational-1-2", ("c-quad", r));
        let csha = h.add_step("e-1", vec![value_claim(quad, half)]);
        h.add_check(&csha, "e-1", "identity_symbolic", CheckOutcome::Pass, ev.clone());
        let tier = h.state.tier("e-1").unwrap();
        assert_eq!(tier.own, Tier::Unchecked, "evidence {ev}");
        assert!(!tier.sublabels.contains(&wording::SUBLABEL_SYMBOLIC.to_string()), "{:?}", tier.sublabels);
    }
}

#[test]
fn value_claim_identical_sides_identity_symbolic_stays_trivial() {
    let mut h = Harness::new();
    let r = h.add_tool_run("c-1", "sympy_eval", "solver");
    let v = h.add_expr("V", "sv", ("c-1", r));
    let csha = h.add_step("e-1", vec![value_claim(v.clone(), v)]);
    h.add_check(&csha, "e-1", "identity_symbolic", CheckOutcome::Pass, exact_pass_evidence());

    let tier = h.state.tier("e-1").unwrap();
    assert_eq!(tier.own, Tier::Unchecked);
    assert!(tier.sublabels.contains(&wording::SUBLABEL_TRIVIAL_IDENTICAL.to_string()), "{:?}", tier.sublabels);
}

#[test]
fn value_claim_identity_symbolic_without_check_receipt_stays_unchecked() {
    let mut h = Harness::new();
    let r = h.add_tool_run("c-1", "sympy_eval", "solver");
    let a = h.add_expr("A", "sa", ("c-1", r));
    let b = h.add_expr("B", "sb", ("c-1", r));
    let csha = h.add_step("e-1", vec![value_claim(a, b)]);
    let math_sha = h.state.setup.as_ref().unwrap().math_sha256.clone();
    h.emit(
        event_kinds::SOLVE_CHECK,
        serde_json::to_value(SolveCheck {
            check_id: "chk-orphan".into(),
            claim_sha256: csha,
            claim_index: 0,
            entry_id: Some("e-1".into()),
            math_sha256: math_sha,
            name: "identity_symbolic".into(),
            registry_sha256: "reg-v1".into(),
            params: json!({}),
            outcome: CheckOutcome::Pass,
            asked_by: CheckRequester::Host,
            receipt: ReceiptRef { call_id: "no-such-call".into(), result_seq: 9999 },
            evidence: exact_pass_evidence(),
            evidence_sha256: "ev-sha".into(),
        })
        .unwrap(),
    );
    assert_eq!(h.state.tier("e-1").unwrap().own, Tier::Unchecked);
}
