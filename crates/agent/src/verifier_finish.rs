//! Finish-time batching, `review_steps` host seam, and review-loop counting for
//! Solve verification (`solve.md` 5.2–5.3, D3; package S14).

pub use research_tools::solve_verifier_core::{
    batch_review_targets, count_review_loops, select_finish_review_targets,
    select_finish_review_targets_for,
};

use crate::verifier_loop::{run_solve_verifier_loop, SolveReviewOutcome, SolveVerifierRunCtx};
use research_tools::solve_state::SolveState;
use serde::Serialize;
use serde_json::Value;

/// Result of finish-time batched review (`review: prose_only | all | final_only | off`).
#[derive(Debug, Clone, Serialize)]
pub struct FinishReviewSummary {
    pub batches_run: u32,
    pub skipped_due_to_cap: usize,
    pub outcomes: Vec<SolveReviewOutcome>,
    pub verification_stuck: Option<Value>,
}

/// Host-handled `review_steps { entry_ids: [1..5] }` seam for `solve_loop.rs` (S12 + S14).
pub fn handle_review_steps(ctx: &SolveVerifierRunCtx<'_>, args: &Value) -> Result<Value, String> {
    let raw_ids = args
        .get("entry_ids")
        .and_then(Value::as_array)
        .ok_or("`entry_ids` must be an array of 1 to 5 step IDs")?;
    let mut entry_ids = Vec::with_capacity(raw_ids.len());
    for v in raw_ids {
        let s = v
            .as_str()
            .ok_or("each item in `entry_ids` must be a string")?
            .trim();
        entry_ids.push(s.to_string());
    }
    let events = ctx.ledger.read_session(ctx.session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let max_loops = state.setup.as_ref().map(|s| s.budgets.max_review_loops).unwrap_or(6);
    let used_loops = count_review_loops(&events);
    if used_loops >= max_loops {
        return Err(format!(
            "review loop cap reached ({used_loops} / {max_loops}); cannot run another `review_steps` batch"
        ));
    }
    let outcome = run_solve_verifier_loop(ctx, &entry_ids)?;
    serde_json::to_value(&outcome).map_err(|e| e.to_string())
}

/// Run finish-time review batches according to `solve.setup.review` (`prose_only` default,
/// `all`, `final_only`, `off`), stopping early on `max_review_loops` or G6 `verification_stuck`.
pub fn run_finish_review_batches(
    ctx: &SolveVerifierRunCtx<'_>,
    final_entry_id: &str,
) -> Result<FinishReviewSummary, String> {
    let events = ctx.ledger.read_session(ctx.session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let max_loops = state.setup.as_ref().map(|s| s.budgets.max_review_loops).unwrap_or(6);
    let mut used_loops = count_review_loops(&events);
    let targets = select_finish_review_targets_for(
        &state,
        final_entry_id,
        Some(&ctx.config.verifier_role),
    );
    let batches = batch_review_targets(&targets);

    let mut outcomes = Vec::new();
    let mut skipped_due_to_cap = 0usize;
    let mut verification_stuck = None;

    for batch in batches {
        if used_loops >= max_loops {
            skipped_due_to_cap += batch.len();
            continue;
        }
        let outcome = run_solve_verifier_loop(ctx, &batch)?;
        used_loops += 1;
        if let SolveReviewOutcome::Completed {
            verification_stuck: Some(ref stuck),
            ..
        } = outcome
        {
            verification_stuck = Some(stuck.clone());
            outcomes.push(outcome);
            break;
        }
        outcomes.push(outcome);
    }

    Ok(FinishReviewSummary {
        batches_run: u32::try_from(outcomes.len()).unwrap_or(u32::MAX),
        skipped_due_to_cap,
        outcomes,
        verification_stuck,
    })
}
