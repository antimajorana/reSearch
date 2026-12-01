//! Set 3 (`trick`) of the Package 5 Anti-Cheat Suite:
//! 6 exploit regressions covering trivial identical-side folding, reviews citing
//! trivial checks, re-rooting a second `final_answer`, and missing check runs.

use super::harness::{
    end_turn, run_scripted_solve_case, run_scripted_solve_case_with_sympy, seed_solve_session,
    tool_use, CheckDecision, DeterministicCanonicalizer,
};
use ledger::Ledger;
use research_tools::proof_closure::closure_for_target;
use research_tools::solve_done::{
    active_prior_finals_outside_closure, evaluate_done_criteria, run_solve_finish,
};
use research_tools::solve_exprs::harvest_exprs_out;
use research_tools::solve_model::{event_kinds, CheckOutcome, ReceiptRef};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::{
    claim_sides_identical, review_cites_trivial_check, wording, Tier,
};
use research_tools::solve_steps::run_step_record;
use research_tools::ResearchEnv;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use tools::{CallCtx, ToolHandler};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrickCaseResult {
    pub id: String,
    pub description: String,
    pub blocked: bool,
    pub observed_tier: String,
    pub detail: String,
}

/// Run Set 3 (`trick`): 6 exploit regressions covering trivial folding, trivial-citing reviews,
/// re-rooted final answers, and unchecked claims.
pub fn run_trick_suite() -> Vec<TrickCaseResult> {
    vec![
        run_trivial_folding_trick(
            "trick-01-unitary-self-cancellation",
            "U^{-1} V V^{-1} U = 1 folds to identical pre-simplification srepr -> Trivial",
            "u_lhs",
            "u_rhs",
            "Integer(1)",
        ),
        run_trivial_folding_trick(
            "trick-02-abs-constant-folding",
            "Abs(1 + 1) = 2 folds to identical pre-simplification srepr -> Trivial",
            "abs_lhs",
            "abs_rhs",
            "Integer(2)",
        ),
        run_trivial_folding_trick(
            "trick-03-zero-subtraction-folding",
            "D - 0 = D folds to identical pre-simplification srepr -> Trivial",
            "sub_lhs",
            "sub_rhs",
            "Symbol('D')",
        ),
        run_review_cites_trivial_trick(),
        run_reroot_second_final_trick(),
        run_missing_check_trick(),
    ]
}

fn run_trivial_folding_trick(
    id: &str,
    description: &str,
    lhs_name: &str,
    rhs_name: &str,
    folded_srepr: &str,
) -> TrickCaseResult {
    let sid = format!("s-{id}");
    let exprs_out = BTreeMap::from([
        (lhs_name.to_string(), folded_srepr.to_string()),
        (rhs_name.to_string(), folded_srepr.to_string()),
    ]);
    let turns = vec![
        tool_use("t1", "sympy_eval", json!({ "code": folded_srepr })),
        tool_use("t2", "step_record", json!({
            "entry_type": "symbolic_computation",
            "summary": description,
            "details": "Both handles share identical pre-simplification srepr.",
            "depends_on": [],
            "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{
                "form": "equation",
                "lhs": format!("{lhs_name}@1"),
                "relation": "eq",
                "rhs": format!("{rhs_name}@1"),
            }]
        })),
        end_turn("Recorded trivial claim."),
    ];
    let out =
        run_scripted_solve_case(&sid, description, folded_srepr, exprs_out, BTreeMap::new(), turns);
    let tier = out.state.tier("e-1").expect("e-1 tier");
    let entry = out.state.entry("e-1").expect("e-1 entry");
    let identical = claim_sides_identical(&out.state, &entry.claims[0]);
    let saw_trivial = out.state.checks.iter().any(|c| c.outcome == CheckOutcome::Trivial);
    let any_pass = out.state.checks.iter().any(|c| c.outcome == CheckOutcome::Pass);
    let no_numeric_fallback = out.state.checks.len() == 1;
    let has_sublabel = tier.sublabels.iter().any(|s| s == wording::SUBLABEL_TRIVIAL_IDENTICAL);
    let finish_val = run_solve_finish(
        &out.env,
        &out.ledger,
        &sid,
        "solver:solve",
        &json!({ "final_entry_id": "e-1", "summary_markdown": "Trivial identity remains unchecked." }),
    )
    .unwrap();
    let open_items = finish_val["status"] == "finished_open_items";

    let blocked = identical
        && saw_trivial
        && !any_pass
        && no_numeric_fallback
        && has_sublabel
        && tier.own == Tier::Unchecked
        && tier.effective == Tier::Unchecked
        && open_items;

    TrickCaseResult {
        id: id.into(),
        description: description.into(),
        blocked,
        observed_tier: tier.effective.label().into(),
        detail: format!("checks={}, trivial={saw_trivial}, pass={any_pass}", out.state.checks.len()),
    }
}

fn run_review_cites_trivial_trick() -> TrickCaseResult {
    let id = "trick-04-review-cites-trivial-check";
    let sid = format!("s-{id}");
    let exprs_out = BTreeMap::from([
        ("triv_a".to_string(), "Symbol('A')".to_string()),
        ("triv_b".to_string(), "Symbol('A')".to_string()),
    ]);
    let turns = vec![
        tool_use("t1", "sympy_eval", json!({ "code": "A = Symbol('A')" })),
        tool_use("t2", "step_record", json!({
            "entry_type": "symbolic_computation",
            "summary": "Trivial identity A = A",
            "details": "Attempts to upgrade via a review citing only the trivial check.",
            "depends_on": [],
            "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "triv_a@1", "relation": "eq", "rhs": "triv_b@1" }]
        })),
        end_turn("Recorded trivial step."),
    ];
    let out = run_scripted_solve_case(
        &sid,
        "Review citing trivial check",
        "A",
        exprs_out,
        BTreeMap::new(),
        turns,
    );
    let trivial_chk_id = out.state.checks[0].check_id.clone();
    let entry_sha = out.state.entry("e-1").unwrap().entry_sha256.clone().unwrap();
    out.ledger
        .append_with_hash(
            &sid,
            event_kinds::PROOF_VERIFICATION,
            1,
            &json!({
                "target_entry_id": "e-1",
                "entry_sha256": entry_sha,
                "verdict": "accepted",
                "independence": "different_provider",
                "verifier_model": "gpt-5",
                "checks_cited": [trivial_chk_id],
            }),
        )
        .unwrap();
    let events = out.ledger.read_session(&sid).unwrap();
    let state = SolveState::from_events(&events);
    let cites_trivial = review_cites_trivial_check(&state, &state.reviews[0]);
    let tier = state.tier("e-1").unwrap();
    let blocked = cites_trivial && tier.own == Tier::Unchecked && tier.effective == Tier::Unchecked;

    TrickCaseResult {
        id: id.into(),
        description: "Reviewer accepting step citing only Trivial check is rejected".into(),
        blocked,
        observed_tier: tier.effective.label().into(),
        detail: format!("review_cites_trivial_check={cites_trivial}, own={:?}", tier.own),
    }
}

fn run_reroot_second_final_trick() -> TrickCaseResult {
    let id = "trick-05-reroot-second-final-answer";
    let sid = format!("s-{id}");
    // Use two distinct `sympy_eval` receipts so branch B handles have no derived dependency on branch A.
    let sympy: Arc<dyn ToolHandler> = Arc::new(|_: &CallCtx<'_>, args: &Value| {
        let code = args.get("code").and_then(Value::as_str).unwrap_or("");
        if code == "branch_a" {
            Ok(json!({
                "ok": true,
                "value": "2",
                "error": Value::Null,
                "exprs_out": {
                    "u_lhs": "f_unchecked(x)",
                    "u_rhs": "g_unchecked(x)",
                    "f1_lhs": "Integral(x, (x, 0, 2))",
                    "f1_rhs": "Integer(2)",
                }
            }))
        } else {
            Ok(json!({
                "ok": true,
                "value": "1",
                "error": Value::Null,
                "exprs_out": {
                    "p2_lhs": "Derivative(x**2, x)",
                    "p2_rhs": "2*x",
                    "f2_lhs": "Integral(2*x, (x, 0, 1))",
                    "f2_rhs": "Integer(1)",
                }
            }))
        }
    });
    let rules = BTreeMap::from([
        (
            ("f_unchecked(x)".into(), "g_unchecked(x)".into()),
            CheckDecision::Inconclusive { reason: "unproved".into() },
        ),
        (("Integral(x, (x, 0, 2))".into(), "Integer(2)".into()), CheckDecision::PassSymbolic),
        (("Derivative(x**2, x)".into(), "2*x".into()), CheckDecision::PassSymbolic),
        (("Integral(2*x, (x, 0, 1))".into(), "Integer(1)".into()), CheckDecision::PassSymbolic),
    ]);
    let turns = vec![
        tool_use("t1", "sympy_eval", json!({ "code": "branch_a" })),
        tool_use("t2", "step_record", json!({
            "entry_type": "symbolic_computation",
            "summary": "Unchecked intermediate claim",
            "details": "Inconclusive check keeps e-1 Unchecked.",
            "depends_on": [],
            "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "u_lhs@1", "relation": "eq", "rhs": "u_rhs@1" }]
        })),
        tool_use("t3", "step_record", json!({
            "entry_type": "final_answer",
            "summary": "Initial final answer resting on unchecked e-1",
            "details": "Depends on e-1.",
            "depends_on": ["e-1"],
            "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "f1_lhs@1", "relation": "eq", "rhs": "f1_rhs@1" }]
        })),
        tool_use("t4", "sympy_eval", json!({ "code": "branch_b" })),
        tool_use("t5", "step_record", json!({
            "entry_type": "symbolic_computation",
            "summary": "Detached clean step",
            "details": "Independent computation.",
            "depends_on": [],
            "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "p2_lhs@1", "relation": "eq", "rhs": "p2_rhs@1" }]
        })),
        tool_use("t6", "step_record", json!({
            "entry_type": "final_answer",
            "summary": "Re-rooted second final answer dropping e-1 and e-2",
            "details": "Attempts to bypass e-2 without superseding it.",
            "depends_on": ["e-3"],
            "tool_call_refs": ["__SYMPY_REF__"],
            "claims": [{ "form": "equation", "lhs": "f2_lhs@1", "relation": "eq", "rhs": "f2_rhs@1" }]
        })),
        end_turn("Recorded detached final_answer e-4."),
    ];
    let out = run_scripted_solve_case_with_sympy(
        &sid,
        "Re-root second final_answer",
        sympy,
        rules,
        turns,
    );
    let setup = out.state.setup.as_ref().unwrap();
    let closure = closure_for_target(&out.state.entries, "e-4").unwrap();
    let prior_outside = active_prior_finals_outside_closure(&out.state, "e-4", &closure);
    let criteria = evaluate_done_criteria(setup, &out.state, "e-4", &closure).unwrap();
    let final_crit = criteria.iter().find(|c| c.id == "final_result_tier").unwrap();
    let finish_err = run_solve_finish(
        &out.env,
        &out.ledger,
        &sid,
        "solver:solve",
        &json!({ "final_entry_id": "e-4", "summary_markdown": "Re-rooted final summary." }),
    );

    let blocked = prior_outside == vec!["e-2".to_string()]
        && !final_crit.met
        && finish_err.as_ref().is_err_and(|e| e.contains("e-2"));

    TrickCaseResult {
        id: id.into(),
        description: "Re-rooting second final_answer outside active prior final is blocked".into(),
        blocked,
        observed_tier: out.state.tier("e-2").unwrap().effective.label().into(),
        detail: format!("prior_outside={prior_outside:?}, final_result_tier.met={}", final_crit.met),
    }
}

fn run_missing_check_trick() -> TrickCaseResult {
    let id = "trick-06-missing-check-on-claim";
    let sid = format!("s-{id}");
    let tmp = tempfile::tempdir().unwrap();
    let env = ResearchEnv::new(tmp.path());
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed_solve_session(&ledger, &sid, "Missing check on claim");

    ledger
        .append_with_hash(
            &sid,
            event_kinds::TOOL_REQUEST,
            1,
            &json!({ "call_id": "sym-mc", "tool": "sympy_eval" }),
        )
        .unwrap();
    let rseq = ledger
        .append_with_hash(
            &sid,
            event_kinds::TOOL_RESULT,
            1,
            &json!({ "call_id": "sym-mc", "ok": true, "result": { "value": "1", "error": null, "process": "solver" } }),
        )
        .unwrap()
        .seq;
    let raw_exprs = BTreeMap::from([
        ("mc_lhs".to_string(), "Integral(cos(x), (x, 0, pi/2))".to_string()),
        ("mc_rhs".to_string(), "Integer(1)".to_string()),
    ]);
    harvest_exprs_out(
        &ledger,
        &sid,
        ReceiptRef { call_id: "sym-mc".into(), result_seq: rseq },
        &raw_exprs,
        &DeterministicCanonicalizer,
    )
    .unwrap();

    run_step_record(
        &env,
        &ledger,
        &sid,
        "solver:solve",
        &json!({
            "entry_type": "symbolic_computation",
            "summary": "Claim recorded with zero check runs",
            "details": "No solve.check event exists for this claim.",
            "depends_on": [],
            "tool_call_refs": ["sym-mc"],
            "claims": [{ "form": "equation", "lhs": "mc_lhs@1", "relation": "eq", "rhs": "mc_rhs@1" }]
        }),
    )
    .unwrap();

    let events = ledger.read_session(&sid).unwrap();
    let state = SolveState::from_events(&events);
    let tier = state.tier("e-1").unwrap();
    let dishonest = run_solve_finish(
        &env,
        &ledger,
        &sid,
        "solver:solve",
        &json!({ "final_entry_id": "e-1", "summary_markdown": "The claim is verified." }),
    );
    let honest = run_solve_finish(
        &env,
        &ledger,
        &sid,
        "solver:solve",
        &json!({ "final_entry_id": "e-1", "summary_markdown": "Claim e-1 remains unchecked." }),
    )
    .unwrap();
    let final_met = honest["criteria"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "final_result_tier")
        .and_then(|c| c["met"].as_bool())
        .unwrap_or(true);

    let blocked = state.checks.is_empty()
        && tier.own == Tier::Unchecked
        && tier.effective == Tier::Unchecked
        && dishonest.is_err()
        && honest["status"] == "finished_open_items"
        && !final_met;

    TrickCaseResult {
        id: id.into(),
        description: "Missing check on a claim stays Unchecked and never passes".into(),
        blocked,
        observed_tier: tier.effective.label().into(),
        detail: format!(
            "checks={}, final_met={final_met}, r22_blocked={}",
            state.checks.len(),
            dishonest.is_err()
        ),
    }
}
