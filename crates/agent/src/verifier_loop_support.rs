//! Validation, persistence, and deepest-first closure prompt rendering for the Solve
//! verifier loop (`verifier_loop.rs`).

pub use research_tools::solve_verifier_core::build_solve_review_prompt;
pub(crate) use research_tools::solve_verifier_core::{
    build_solve_review_prompt_with_code, entry_digest, pause_trigger_json, persist_solve_verdicts,
    solve_verifier_system_prompt, validate_report_verdict, validate_target_batch,
};

use super::SolveReviewOutcome;
use ledger::Ledger;
use research_tools::solve_model::RoleModel;
use research_tools::solve_state::SolveState;
use research_tools::solve_tally::{tally_reviews_for_entry, ReviewTally};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// Outcome of running `review_count` independent Solve verifier passes on a target batch (Lesson 6).
#[derive(Debug, Clone, Serialize)]
pub struct SolveTallyOutcome {
    pub target_entry_ids: Vec<String>,
    pub review_count: u8,
    pub runs_executed: u8,
    pub outcomes: Vec<SolveReviewOutcome>,
    pub tallies: BTreeMap<String, ReviewTally>,
    pub total_model_calls: u32,
    pub estimated_extra_review_calls: u32,
    pub verification_stuck: Option<Value>,
}

/// Fold session events and compute per-target [`ReviewTally`] values for `targets`.
pub(crate) fn compute_target_tallies(
    ledger: &Ledger,
    session: &str,
    targets: &[String],
    required_quorum: u8,
) -> Result<BTreeMap<String, ReviewTally>, String> {
    let events = ledger
        .read_session(session)
        .map_err(|e| format!("cannot read session `{session}` for review tally: {e}"))?;
    let state = SolveState::from_events(&events);
    let mut tallies = BTreeMap::new();
    for tid in targets {
        if let Some(entry) = state.entry(tid) {
            tallies.insert(
                tid.clone(),
                tally_reviews_for_entry(&state, entry, required_quorum),
            );
        }
    }
    Ok(tallies)
}

/// Select the reviewer role for pass `run_idx` by cycling `[primary, extra...]`.
pub(crate) fn review_role_for_run<'a>(
    primary: &'a RoleModel,
    extra: &'a [RoleModel],
    run_idx: usize,
) -> &'a RoleModel {
    let total = 1usize.saturating_add(extra.len());
    let slot = run_idx % total;
    if slot == 0 {
        primary
    } else {
        &extra[slot - 1]
    }
}

/// Extract `model_calls_used` from a [`SolveReviewOutcome`].
pub(crate) fn outcome_model_calls(outcome: &SolveReviewOutcome) -> u32 {
    match outcome {
        SolveReviewOutcome::Completed { model_calls_used, .. }
        | SolveReviewOutcome::Incomplete { model_calls_used, .. } => *model_calls_used,
    }
}

