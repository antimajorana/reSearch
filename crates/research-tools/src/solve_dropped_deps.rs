//! Dropped-dependency diff across earlier final answers (`solve.done` / `final_answer`, Lesson 1).
//!
//! Detects when a new final answer closure `C_new` omits steps that were part of an earlier
//! final answer's transitive closure `C_prev`, and flags unreplaced unverified/failed/stale
//! dependencies so explicit supersession of the old final step cannot silently shed work.

use crate::proof_closure::closure_ids;
use crate::solve_badge::Tier;
use crate::solve_model::StepEntryType;
use crate::solve_state::SolveState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One step present in an earlier final answer's closure `C_prev` but absent from `C_new`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedDependency {
    pub entry_id: String,
    pub from_final_id: String,
    pub entry_type: StepEntryType,
    pub summary: String,
    pub effective_tier: Tier,
    pub replaced_in_new_closure: bool,
    pub requires_verification: bool,
}

/// Compute steps dropped from any earlier `final_answer` or prior `solve.done.final_entry_id`
/// closure relative to `final_entry_id`'s `new_closure_ids`.
pub fn compute_dropped_dependencies(
    state: &SolveState,
    final_entry_id: &str,
    new_closure_ids: &[String],
) -> Vec<DroppedDependency> {
    let closure_set: BTreeSet<&str> = new_closure_ids.iter().map(String::as_str).collect();
    let final_seq = state.entry(final_entry_id).map(|e| e.seq).unwrap_or(u64::MAX);

    let mut prior_done_ids: BTreeSet<&str> = state
        .done_history
        .iter()
        .map(|d| d.final_entry_id.as_str())
        .collect();
    if let Some(d) = state.done.as_ref() {
        prior_done_ids.insert(d.final_entry_id.as_str());
    }

    let mut prior_finals: Vec<&str> = Vec::new();
    for entry in &state.entries {
        if entry.entry_id == final_entry_id {
            continue;
        }
        let is_earlier_final =
            entry.entry_type == StepEntryType::FinalAnswer && entry.seq < final_seq;
        let is_prior_done = prior_done_ids.contains(entry.entry_id.as_str());
        if is_earlier_final || is_prior_done {
            prior_finals.push(entry.entry_id.as_str());
        }
    }

    let final_only: BTreeSet<&str> = BTreeSet::from([final_entry_id]);
    let mut seen_dropped: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();

    for prev_final_id in prior_finals {
        let prev_closure = closure_ids(&state.entries, &[prev_final_id]);
        let prev_superseded_by_final = superseded_into_set(state, prev_final_id, &final_only);

        for dep_id in prev_closure {
            if closure_set.contains(dep_id.as_str()) {
                continue;
            }
            if dep_id == prev_final_id && prev_superseded_by_final {
                continue;
            }
            if !seen_dropped.insert(dep_id.clone()) {
                continue;
            }
            let Some(entry) = state.entry(&dep_id) else {
                continue;
            };
            let replaced_in_new_closure = superseded_into_set(state, &dep_id, &closure_set);
            let effective_tier = state
                .tier(&dep_id)
                .map(|t| t.effective)
                .unwrap_or(Tier::Unchecked);
            let requires_verification = !replaced_in_new_closure
                && matches!(
                    effective_tier,
                    Tier::Failed | Tier::Unchecked | Tier::AssumedByModel | Tier::Stale
                );
            out.push(DroppedDependency {
                entry_id: entry.entry_id.clone(),
                from_final_id: prev_final_id.to_string(),
                entry_type: entry.entry_type,
                summary: entry.summary.clone(),
                effective_tier,
                replaced_in_new_closure,
                requires_verification,
            });
        }
    }

    out
}

/// Follow `superseded_by` edges from `start_id` (cycle-safe) to check whether any
/// replacement in the supersession chain lies inside `targets`.
fn superseded_into_set(state: &SolveState, start_id: &str, targets: &BTreeSet<&str>) -> bool {
    let mut cur = start_id;
    let mut visited = BTreeSet::new();
    while visited.insert(cur) {
        let Some(entry) = state.entry(cur) else {
            break;
        };
        let Some(next) = entry.superseded_by.as_deref() else {
            break;
        };
        if targets.contains(next) {
            return true;
        }
        cur = next;
    }
    false
}
