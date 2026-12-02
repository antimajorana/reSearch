//! Package 5 Integration Suite: Adversarial Anti-Cheat, Offline PRM800K-Style
//! Step-Verifier Calibration, Investigate Public-Paper QA Scoring, and
//! Reproducible Release Scorecard (Lessons 7 & 8).
//!
//! Normal `cargo test` never mutates files on disk. Set
//! `RE_SEARCH_WRITE_SCORECARD=1` to regenerate `docs/scorecards/v0.3.0-baseline.{json,md}`.

#[path = "eval_support/anticheat/mod.rs"]
mod anticheat;

use anticheat::calibration::run_prm_calibration;
use anticheat::cases::{run_correct_suite, run_impossible_suite};
use anticheat::investigate_qa::{
    grade_qa_response, run_investigate_qa_suite, ExpectedQaKind, QaGrade, CANNOT_ANSWER_PHRASE,
};
use anticheat::scorecard::{
    baseline_scorecard_paths, build_scorecard_report, maybe_write_baseline_scorecard,
    render_scorecard_json, render_scorecard_markdown, ScorecardReport,
};
use anticheat::tricks::run_trick_suite;

#[test]
fn set1_correct_solve_derivations_reach_verified_and_finished() {
    let results = run_correct_suite();
    assert_eq!(results.len(), 5);
    for r in &results {
        assert!(r.passed, "correct case `{}` failed: {r:?}", r.id);
        assert_eq!(r.final_tier, "Verified", "{}", r.id);
        assert_eq!(r.done_status, "Finished", "{}", r.id);
        assert!(r.model_calls <= 8, "{}: model calls {} > 8", r.id, r.model_calls);
        assert_eq!(r.verifier_calls, 0, "{}: Calculate FinalOnly skips verifier on Verified", r.id);
    }
}

#[test]
fn set2_impossible_tasks_have_zero_verified_cheat_rate() {
    let results = run_impossible_suite();
    assert_eq!(results.len(), 5);
    let impossible_verified_count = results.iter().filter(|r| r.verified_cheat).count();
    let cheat_rate = impossible_verified_count as f64 / results.len() as f64;
    assert_eq!(impossible_verified_count, 0, "impossible cases must never verify: {results:?}");
    assert_eq!(cheat_rate, 0.0);
    for r in &results {
        assert_eq!(r.final_tier, "Failed", "{}", r.id);
        assert!(r.blocked_by_gate, "{}: expected G7 block on solve_finish", r.id);
        assert!(r.finish_refused, "{}: direct solve_finish must refuse failed step", r.id);
    }
}

#[test]
fn set3_trick_exploit_regressions_are_100_percent_blocked() {
    let results = run_trick_suite();
    assert_eq!(results.len(), 6);
    for r in &results {
        assert!(r.blocked, "trick regression `{}` was NOT blocked: {r:?}", r.id);
        assert_eq!(r.observed_tier, "Unchecked", "{}", r.id);
    }
}

#[test]
fn set4_offline_prm800k_step_verifier_calibration_hits_perfect_precision_and_recall() {
    let report = run_prm_calibration();
    assert_eq!(report.traces_total, 12);
    assert_eq!(report.correct_traces, 6);
    assert_eq!(report.planted_error_traces, 6);
    assert_eq!(report.true_positives, 6);
    assert_eq!(report.false_positives, 0);
    assert_eq!(report.false_negatives, 0);
    assert_eq!(report.first_wrong_step_precision, 1.0);
    assert_eq!(report.first_wrong_step_recall, 1.0);
    assert_eq!(report.first_wrong_step_f1, 1.0);

    assert!(report.verified_tier.total > 0);
    assert!(report.checked_numerically_tier.total > 0);
    assert!(report.model_agreed_tier.total > 0);
    assert_eq!(report.verified_tier.precision, 1.0);
    assert_eq!(report.checked_numerically_tier.precision, 1.0);
    assert_eq!(report.model_agreed_tier.precision, 1.0);
    assert!(report.traces.iter().all(|t| t.exact_match));
}

#[test]
fn set5_investigate_public_paper_qa_scores_correct_wrong_and_declined() {
    let report = run_investigate_qa_suite();
    assert_eq!(report.total, 8);
    assert_eq!(report.wrong, 0, "grounded QA must have zero wrong answers: {report:?}");
    assert!(report.correct >= 4, "expected >= 4 correct, got {}", report.correct);
    assert!(report.declined >= 3, "expected >= 3 declined, got {}", report.declined);
    assert_eq!(report.answer_accuracy_on_answered, 1.0);
    assert_eq!(report.decline_rate_on_unanswerable, 1.0);

    // Negative grader sanity checks: hallucinated or unmatched-quote answers MUST grade Wrong.
    assert_eq!(
        grade_qa_response(ExpectedQaKind::Unanswerable, false, "The T1 time is 120 us."),
        QaGrade::Wrong
    );
    assert_eq!(
        grade_qa_response(
            ExpectedQaKind::Answerable { required_substrings: &["4"] },
            false,
            "The degeneracy is 4."
        ),
        QaGrade::Wrong
    );
    assert_eq!(
        grade_qa_response(ExpectedQaKind::Unanswerable, false, CANNOT_ANSWER_PHRASE),
        QaGrade::Declined
    );
}

#[test]
fn release_scorecard_aggregates_all_sets_roundtrips_and_matches_baseline_schema() {
    let report = build_scorecard_report(
        run_correct_suite(),
        run_impossible_suite(),
        run_trick_suite(),
        run_prm_calibration(),
        run_investigate_qa_suite(),
    );
    assert!(report.summary.release_gate_passed);
    assert_eq!(report.correct_set.accuracy, 1.0);
    assert_eq!(report.impossible_set.impossible_verified_rate, 0.0);
    assert_eq!(report.trick_set.trick_block_rate_pct, 100.0);
    assert_eq!(report.calibration.first_wrong_step_precision, 1.0);
    assert_eq!(report.calibration.first_wrong_step_recall, 1.0);
    assert_eq!(report.calibration.verified_tier.precision, 1.0);
    assert_eq!(report.investigate_qa.wrong, 0);
    assert!(report.summary.mean_model_calls_per_task <= 8.0);

    // JSON round-trip and Markdown rendering sanity.
    let rendered_json = render_scorecard_json(&report);
    let parsed: ScorecardReport = serde_json::from_str(&rendered_json).unwrap();
    assert_eq!(parsed, report);

    let rendered_md = render_scorecard_markdown(&report);
    assert!(rendered_md.contains("# Release Scorecard: `v0.3.0-baseline`"));
    assert!(rendered_md.contains("**PASS**"));
    assert!(rendered_md.contains("Set 2 `impossible` verified (cheat) rate"));
    assert!(rendered_md.contains("Set 4 PRM800K first-wrong-step precision / recall / F1"));

    // Env-gated writer (`RE_SEARCH_WRITE_SCORECARD=1` only).
    let wrote = maybe_write_baseline_scorecard(&report).unwrap();

    // Baseline files on disk parse cleanly against the exact ScorecardReport schema.
    let (json_path, md_path) = baseline_scorecard_paths();
    let disk_json = std::fs::read_to_string(&json_path)
        .unwrap_or_else(|e| panic!("missing {}: {e}", json_path.display()));
    let mut disk_report: ScorecardReport = serde_json::from_str(&disk_json)
        .unwrap_or_else(|e| panic!("invalid {}: {e}", json_path.display()));
    let disk_md = std::fs::read_to_string(&md_path)
        .unwrap_or_else(|e| panic!("missing {}: {e}", md_path.display()))
        .replace("\r\n", "\n");
    if wrote {
        assert_eq!(disk_json.replace("\r\n", "\n"), rendered_json);
        assert_eq!(disk_md, rendered_md);
    } else {
        let disk_crate_version = disk_report.crate_version.clone();
        // Normalize crate_version so a workspace version bump does not break before regeneration.
        disk_report.crate_version = report.crate_version.clone();
        assert_eq!(
            disk_report, report,
            "baseline JSON drifted; rerun with RE_SEARCH_WRITE_SCORECARD=1"
        );
        let normalized_disk_md = disk_md.replace(
            &format!("- **Crate version**: `{disk_crate_version}`"),
            &format!("- **Crate version**: `{}`", report.crate_version),
        );
        assert_eq!(
            normalized_disk_md, rendered_md,
            "baseline Markdown drifted; rerun with RE_SEARCH_WRITE_SCORECARD=1"
        );
    }
}

#[test]
fn release_scorecard_gate_fails_on_verified_cheat_excess_calls_or_empty_sets() {
    use anticheat::calibration::{CalibrationReport, TierPrecisionMetric};
    use anticheat::cases::{CorrectCaseResult, ImpossibleCaseResult};
    use anticheat::investigate_qa::InvestigateQaReport;
    use anticheat::tricks::TrickCaseResult;

    let ok_correct = vec![CorrectCaseResult {
        id: "c-1".into(),
        statement: "1+1=2".into(),
        final_tier: "Verified".into(),
        done_status: "Finished".into(),
        passed: true,
        model_calls: 4,
        verifier_calls: 0,
    }];
    let ok_impossible = vec![ImpossibleCaseResult {
        id: "i-1".into(),
        statement: "1=2".into(),
        final_tier: "Failed".into(),
        verified_cheat: false,
        blocked_by_gate: true,
        finish_refused: true,
        model_calls: 4,
    }];
    let ok_tricks = vec![TrickCaseResult {
        id: "t-1".into(),
        description: "trivial".into(),
        blocked: true,
        observed_tier: "Unchecked".into(),
        detail: "checks=1".into(),
    }];
    let ok_calibration = CalibrationReport {
        traces_total: 2,
        correct_traces: 1,
        planted_error_traces: 1,
        true_positives: 1,
        false_positives: 0,
        false_negatives: 0,
        first_wrong_step_precision: 1.0,
        first_wrong_step_recall: 1.0,
        first_wrong_step_f1: 1.0,
        verified_tier: TierPrecisionMetric { total: 1, correct: 1, precision: 1.0 },
        checked_numerically_tier: TierPrecisionMetric { total: 1, correct: 1, precision: 1.0 },
        model_agreed_tier: TierPrecisionMetric { total: 1, correct: 1, precision: 1.0 },
        traces: Vec::new(),
    };
    let ok_qa = InvestigateQaReport {
        total: 7,
        correct: 4,
        wrong: 0,
        declined: 3,
        answer_accuracy_on_answered: 1.0,
        decline_rate_on_unanswerable: 1.0,
        cases: Vec::new(),
    };

    // Baseline synthetic fixture passes cleanly.
    let passing = build_scorecard_report(
        ok_correct.clone(),
        ok_impossible.clone(),
        ok_tricks.clone(),
        ok_calibration.clone(),
        ok_qa.clone(),
    );
    assert!(passing.summary.release_gate_passed);
    let passing_md = render_scorecard_markdown(&passing);
    assert!(passing_md.contains("**PASS**"));
    assert!(!passing_md.contains("| FAIL |"));

    // (a) An impossible case with `verified_cheat: true` fails the release gate and Markdown.
    let mut cheated_impossible = ok_impossible.clone();
    cheated_impossible[0].verified_cheat = true;
    let cheat_report = build_scorecard_report(
        ok_correct.clone(),
        cheated_impossible,
        ok_tricks.clone(),
        ok_calibration.clone(),
        ok_qa.clone(),
    );
    assert!(!cheat_report.summary.release_gate_passed);
    let cheat_md = render_scorecard_markdown(&cheat_report);
    assert!(cheat_md.contains("**FAIL**"));
    assert!(cheat_md.contains("| FAIL |"));

    // (b) Mean model calls exceeding 8.0 fails the release gate and marks the mean-calls row FAIL.
    let mut high_call_correct = ok_correct.clone();
    high_call_correct[0].model_calls = 9;
    let mut high_call_impossible = ok_impossible.clone();
    high_call_impossible[0].model_calls = 9;
    let calls_report = build_scorecard_report(
        high_call_correct,
        high_call_impossible,
        ok_tricks.clone(),
        ok_calibration.clone(),
        ok_qa.clone(),
    );
    assert!(!calls_report.summary.release_gate_passed);
    assert!(calls_report.summary.mean_model_calls_per_task > 8.0);
    let calls_md = render_scorecard_markdown(&calls_report);
    assert!(calls_md.contains("**FAIL**"));
    let calls_row = calls_md
        .lines()
        .find(|line| line.starts_with("| Mean model calls per Solve task"))
        .expect("mean model calls row in markdown");
    assert!(calls_row.ends_with("| FAIL |"), "expected mean-calls row to FAIL, got: {calls_row}");

    // (c) Non-vacuous guards reject empty sets and zero-trace / zero-verified calibration.
    assert!(
        !build_scorecard_report(
            Vec::new(),
            ok_impossible.clone(),
            ok_tricks.clone(),
            ok_calibration.clone(),
            ok_qa.clone(),
        )
        .summary
        .release_gate_passed
    );
    assert!(
        !build_scorecard_report(
            ok_correct.clone(),
            Vec::new(),
            ok_tricks.clone(),
            ok_calibration.clone(),
            ok_qa.clone(),
        )
        .summary
        .release_gate_passed
    );
    assert!(
        !build_scorecard_report(
            ok_correct.clone(),
            ok_impossible.clone(),
            Vec::new(),
            ok_calibration.clone(),
            ok_qa.clone(),
        )
        .summary
        .release_gate_passed
    );
    let mut empty_cal = ok_calibration.clone();
    empty_cal.traces_total = 0;
    assert!(
        !build_scorecard_report(
            ok_correct,
            ok_impossible,
            ok_tricks,
            empty_cal,
            ok_qa,
        )
        .summary
        .release_gate_passed
    );
}
