//! Finish-time batching, `review_steps` host seam, and review-loop counting for
//! Solve verification (`solve.md` 5.2–5.3, D3; package S14).

pub use research_tools::solve_verifier_core::{
    batch_review_targets, count_review_loops, select_finish_review_targets,
    select_finish_review_targets_for,
};

use crate::verifier_loop::support::{compute_target_tallies, review_role_for_run};
use crate::verifier_loop::{run_solve_verifier_loop, SolveReviewOutcome, SolveVerifierRunCtx};
use research_tools::solve_model::{compute_review_independence, ReviewIndependence, RoleModel};
use research_tools::solve_state::SolveState;
use research_tools::solve_tally::{clamp_review_count, ReviewTally};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Result of finish-time batched review (`review: prose_only | all | final_only | off`).
#[derive(Debug, Clone, Serialize)]
pub struct FinishReviewSummary {
    pub batches_run: u32,
    pub skipped_due_to_cap: usize,
    pub outcomes: Vec<SolveReviewOutcome>,
    pub verification_stuck: Option<Value>,
}

/// Result of finish-time multi-review tallying (`review_count: 1..=5`, Lesson 6).
#[derive(Debug, Clone, Serialize)]
pub struct FinishReviewTallyReport {
    pub summary: FinishReviewSummary,
    pub review_count: u8,
    pub estimated_extra_review_calls: u32,
    pub tallies: BTreeMap<String, ReviewTally>,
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

fn selection_role<'a>(
    state: &SolveState,
    primary: &'a RoleModel,
    extra_roles: &'a [RoleModel],
) -> &'a RoleModel {
    if extra_roles.is_empty() {
        return primary;
    }
    let Some(solver) = state.setup.as_ref().map(|s| &s.roles.solver) else {
        return primary;
    };
    std::iter::once(primary)
        .chain(extra_roles.iter())
        .max_by_key(|r| match compute_review_independence(solver, r) {
            ReviewIndependence::SameModel => 1u8,
            ReviewIndependence::DifferentModel => 2,
            ReviewIndependence::DifferentProvider => 3,
        })
        .unwrap_or(primary)
}

fn run_finish_batches_inner(
    ctx: &SolveVerifierRunCtx<'_>,
    final_entry_id: &str,
    extra_roles: &[RoleModel],
) -> Result<(FinishReviewSummary, Vec<String>, u8), String> {
    let events = ctx.ledger.read_session(ctx.session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let max_loops = state.setup.as_ref().map(|s| s.budgets.max_review_loops).unwrap_or(6);
    let mut used_loops = count_review_loops(&events);
    let role_for_selection = selection_role(&state, &ctx.config.verifier_role, extra_roles);
    let targets = select_finish_review_targets_for(
        &state,
        final_entry_id,
        Some(role_for_selection),
    );
    let batches = batch_review_targets(&targets);
    let review_count = clamp_review_count(ctx.config.review_count);

    let mut outcomes = Vec::new();
    let mut skipped_due_to_cap = 0usize;
    let mut verification_stuck = None;

    'batches: for batch in batches {
        for run_idx in 0..usize::from(review_count) {
            if used_loops >= max_loops {
                skipped_due_to_cap += batch.len();
                break;
            }
            let mut run_cfg = ctx.config.clone();
            run_cfg.verifier_role =
                review_role_for_run(&ctx.config.verifier_role, extra_roles, run_idx).clone();
            let run_ctx = SolveVerifierRunCtx {
                transport: ctx.transport,
                ledger: ctx.ledger,
                env: Arc::clone(&ctx.env),
                session: ctx.session,
                config: &run_cfg,
                approver: Arc::clone(&ctx.approver),
                factory: ctx.factory,
                cancel: ctx.cancel,
            };
            let outcome = run_solve_verifier_loop(&run_ctx, &batch)?;
            used_loops += 1;
            if let SolveReviewOutcome::Completed {
                verification_stuck: Some(ref stuck),
                ..
            } = outcome
            {
                verification_stuck = Some(stuck.clone());
                outcomes.push(outcome);
                break 'batches;
            }
            outcomes.push(outcome);
        }
    }

    let summary = FinishReviewSummary {
        batches_run: u32::try_from(outcomes.len()).unwrap_or(u32::MAX),
        skipped_due_to_cap,
        outcomes,
        verification_stuck,
    };
    Ok((summary, targets, review_count))
}

/// Run finish-time review batches according to `solve.setup.review` (`prose_only` default,
/// `all`, `final_only`, `off`), running `review_count` passes per batch and stopping early
/// on `max_review_loops` or G6 `verification_stuck`.
pub fn run_finish_review_batches(
    ctx: &SolveVerifierRunCtx<'_>,
    final_entry_id: &str,
) -> Result<FinishReviewSummary, String> {
    run_finish_batches_inner(ctx, final_entry_id, &[]).map(|(summary, _, _)| summary)
}

/// Run finish-time review batches across `review_count` passes cycling `[primary, extra_roles...]`
/// and return per-target [`ReviewTally`] values alongside the [`FinishReviewSummary`].
pub fn run_finish_review_batches_with_tally(
    ctx: &SolveVerifierRunCtx<'_>,
    final_entry_id: &str,
    extra_roles: &[RoleModel],
) -> Result<FinishReviewTallyReport, String> {
    let (summary, targets, review_count) =
        run_finish_batches_inner(ctx, final_entry_id, extra_roles)?;
    let tallies = compute_target_tallies(ctx.ledger, ctx.session, &targets, review_count)?;
    Ok(FinishReviewTallyReport {
        summary,
        review_count,
        estimated_extra_review_calls: ctx.config.estimated_extra_review_calls(),
        tallies,
    })
}

