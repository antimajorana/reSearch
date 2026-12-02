//! Multi-review tally, quorum evaluation, and review-count cost helpers (Lesson 6).
//!
//! Pure deterministic aggregation over folded `proof.verification` reviews and explicit
//! [`ReviewVote`] slices. Enforces WP1 vacuous-check safety so an `Accepted` review citing
//! any trivial or identical-side check counts as `inconclusive`, never `agreed`.

use crate::solve_badge::Tier;
use crate::solve_model::{
    compute_review_independence, DoneCriterionKind, ReviewIndependence, ReviewVerdict, RoleModel,
    SolveEntry, SolveReview,
};
use crate::solve_own_tier::review_cites_trivial_check;
use crate::solve_state::SolveState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const MIN_REVIEW_COUNT: u8 = 1;
pub const MAX_REVIEW_COUNT: u8 = 5;
pub const DEFAULT_REVIEW_COUNT: u8 = 1;
pub const DEFAULT_CALLS_PER_REVIEW: u32 = 2;

/// Clamp a requested review count into `1..=5`.
pub fn clamp_review_count(count: u8) -> u8 {
    count.clamp(MIN_REVIEW_COUNT, MAX_REVIEW_COUNT)
}

/// Estimate extra model calls incurred beyond the baseline single review.
pub fn estimated_extra_review_calls(review_count: u8, calls_per_review: u32) -> u32 {
    u32::from(clamp_review_count(review_count).saturating_sub(1)).saturating_mul(calls_per_review)
}

/// R22-clean human-readable cost label for a configured review count.
pub fn estimated_review_cost_label(review_count: u8, calls_per_review: u32) -> String {
    let n = clamp_review_count(review_count);
    let extra = estimated_extra_review_calls(n, calls_per_review);
    if n == 1 {
        format!("1 review ({extra} extra calls)")
    } else if extra == 1 {
        format!("{n} reviews (+1 est. call)")
    } else {
        format!("{n} reviews (+{extra} est. calls)")
    }
}

/// Aggregated multi-review tally for a single Solve step.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReviewTally {
    pub agreed: u32,
    pub refuted: u32,
    pub inconclusive: u32,
    pub total: u32,
    pub required_quorum: u8,
    pub distinct_models: u32,
    pub different_model_agreed: u32,
    pub has_different_model: bool,
}

impl ReviewTally {
    /// Derive own-tier from tally: refutation -> `Failed`; missing quorum -> `None`;
    /// quorum met with different model -> `ModelAgreed`; else `ModelAgreedSameModel`.
    pub fn tier_from_tally(&self) -> Option<Tier> {
        if self.refuted > 0 {
            return Some(Tier::Failed);
        }
        if self.agreed < u32::from(clamp_review_count(self.required_quorum)) {
            return None;
        }
        if self.different_model_agreed >= 1 {
            Some(Tier::ModelAgreed)
        } else {
            Some(Tier::ModelAgreedSameModel)
        }
    }

    /// True iff `refuted == 0`, `agreed >= required_quorum`, and (when required) at least
    /// one agreed review came from a different model/provider than the solver.
    pub fn meets_quorum(&self, require_different_model: bool) -> bool {
        let quorum = u32::from(clamp_review_count(self.required_quorum));
        self.refuted == 0
            && self.agreed >= quorum
            && (!require_different_model || self.different_model_agreed >= 1)
    }
}

/// Single reviewer vote for standalone tally computation against a solver role model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewVote {
    pub provider: String,
    pub model: String,
    pub verdict: ReviewVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub independence: Option<ReviewIndependence>,
}

fn is_independent(ind: ReviewIndependence) -> bool {
    matches!(ind, ReviewIndependence::DifferentProvider | ReviewIndependence::DifferentModel)
}

fn resolve_vote_independence(solver: &RoleModel, vote: &ReviewVote) -> ReviewIndependence {
    let reviewer = RoleModel { provider: vote.provider.clone(), model: vote.model.clone() };
    let computed = compute_review_independence(solver, &reviewer);
    match vote.independence {
        None => computed,
        Some(ind) => {
            let both = !vote.provider.trim().is_empty()
                && !vote.model.trim().is_empty()
                && !solver.provider.trim().is_empty()
                && !solver.model.trim().is_empty();
            if both {
                if computed == ReviewIndependence::SameModel || ind == ReviewIndependence::SameModel
                {
                    ReviewIndependence::SameModel
                } else {
                    computed
                }
            } else {
                ind
            }
        }
    }
}

fn vote_model_key(provider: &str, model: &str, ind: ReviewIndependence) -> String {
    let (p, m) = (provider.trim().to_ascii_lowercase(), model.trim().to_ascii_lowercase());
    match (p.is_empty(), m.is_empty()) {
        (false, false) => format!("{p}/{m}"),
        (true, false) => m,
        (false, true) => p,
        (true, true) => format!("unknown:{ind:?}"),
    }
}

/// Tally explicit [`ReviewVote`] items against `solver` via [`compute_review_independence`].
pub fn tally_review_votes(
    solver: &RoleModel,
    votes: &[ReviewVote],
    required_quorum: u8,
) -> ReviewTally {
    let quorum = clamp_review_count(required_quorum);
    let (mut agreed, mut refuted, mut inconclusive, mut diff_agreed) = (0u32, 0u32, 0u32, 0u32);
    let mut models = BTreeSet::new();
    for vote in votes {
        let ind = resolve_vote_independence(solver, vote);
        models.insert(vote_model_key(&vote.provider, &vote.model, ind));
        match vote.verdict {
            ReviewVerdict::Accepted => {
                agreed = agreed.saturating_add(1);
                if is_independent(ind) {
                    diff_agreed = diff_agreed.saturating_add(1);
                }
            }
            ReviewVerdict::Rejected => refuted = refuted.saturating_add(1),
            ReviewVerdict::Incomplete | ReviewVerdict::Pending => {
                inconclusive = inconclusive.saturating_add(1);
            }
        }
    }
    let total = agreed.saturating_add(refuted).saturating_add(inconclusive);
    ReviewTally {
        agreed, refuted, inconclusive, total, required_quorum: quorum,
        distinct_models: models.len() as u32, different_model_agreed: diff_agreed,
        has_different_model: diff_agreed >= 1,
    }
}

/// Extract optional clamped `review_count` / `min_reviews` from criterion `params`.
pub fn extract_review_count_param(params: &Value) -> Option<u8> {
    params
        .get("review_count")
        .or_else(|| params.get("min_reviews"))
        .and_then(Value::as_u64)
        .map(|n| clamp_review_count(u8::try_from(n).unwrap_or(MAX_REVIEW_COUNT)))
}

/// Configured reviewer quorum from `state.setup.done` (`FinalTierAtLeast` / `ClosureTierAtLeast`),
/// clamped to `1..=5` and defaulting to `1`.
pub fn configured_review_count(state: &SolveState) -> u8 {
    let Some(setup) = state.setup.as_ref() else { return DEFAULT_REVIEW_COUNT };
    setup
        .done
        .iter()
        .filter(|c| matches!(c.kind, DoneCriterionKind::FinalTierAtLeast | DoneCriterionKind::ClosureTierAtLeast))
        .filter_map(|c| extract_review_count_param(&c.params))
        .max()
        .unwrap_or(DEFAULT_REVIEW_COUNT)
}

fn resolve_stored_review_independence(state: &SolveState, review: &SolveReview) -> ReviewIndependence {
    match review.independence {
        Some(ind) => ind,
        None => {
            let solver_model = state.setup.as_ref().map(|s| s.roles.solver.model.as_str());
            if review.verifier_model.as_deref().is_some_and(|vm| solver_model.is_some_and(|sm| vm != sm)) {
                ReviewIndependence::DifferentModel
            } else {
                ReviewIndependence::SameModel
            }
        }
    }
}

/// Tally matching folded reviews for `entry` in `state` (with WP1 vacuous-check safety).
pub fn tally_reviews_for_entry(state: &SolveState, entry: &SolveEntry, required_quorum: u8) -> ReviewTally {
    let quorum = clamp_review_count(required_quorum);
    let (mut agreed, mut refuted, mut inconclusive, mut diff_agreed) = (0u32, 0u32, 0u32, 0u32);
    let mut models = BTreeSet::new();
    for r in &state.reviews {
        let sha_ok = match (&entry.entry_sha256, &r.entry_sha256) {
            (Some(e), Some(rv)) => e == rv,
            (None, None) => true,
            (None, Some(rv)) => {
                rv == &crate::solve_model::compute_entry_sha256(
                    entry.claim_sha256.as_deref(),
                    &entry.summary,
                    &entry.details,
                )
            }
            (Some(_), None) => false,
        };
        if r.target_entry_id != entry.entry_id || !sha_ok {
            continue;
        }
        let ind = resolve_stored_review_independence(state, r);
        let key = r
            .verifier_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| format!("unknown:{ind:?}"));
        models.insert(key);
        match r.verdict {
            ReviewVerdict::Accepted if review_cites_trivial_check(state, r) => {
                inconclusive = inconclusive.saturating_add(1);
            }
            ReviewVerdict::Accepted => {
                agreed = agreed.saturating_add(1);
                if is_independent(ind) {
                    diff_agreed = diff_agreed.saturating_add(1);
                }
            }
            ReviewVerdict::Rejected => refuted = refuted.saturating_add(1),
            ReviewVerdict::Incomplete | ReviewVerdict::Pending => {
                inconclusive = inconclusive.saturating_add(1);
            }
        }
    }
    let total = agreed.saturating_add(refuted).saturating_add(inconclusive);
    ReviewTally {
        agreed, refuted, inconclusive, total, required_quorum: quorum,
        distinct_models: models.len() as u32, different_model_agreed: diff_agreed,
        has_different_model: diff_agreed >= 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve_badge::wording;
    use crate::solve_model::{
        compute_math_sha256, event_kinds, CheckOutcome, CheckRequester, DoneCriterion, ReceiptRef,
        ReviewPolicy, SolveBudgets, SolveCheck, SolveRoles, SolveSetup, SolveTarget, StepEntryType,
        SymbolSpec, TargetForm, TaskKind,
    };
    use ledger::Event;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn mk_ev(seq: u64, kind: &str, payload: Value) -> Event {
        Event {
            session: "s-tally".into(), seq, ts_ms: (seq as i64) * 100, kind: kind.into(),
            schema_version: 1, payload, prev_hash: "0".repeat(64), event_hash: "1".repeat(64),
        }
    }

    fn seed_state(done: Vec<DoneCriterion>) -> SolveState {
        let symbols = vec![SymbolSpec { name: "x".into(), assumptions: vec!["real".into()] }];
        let math_sha256 = compute_math_sha256(&symbols, &BTreeMap::new(), &[], "");
        let setup = SolveSetup {
            revision: 1, statement: "Prove claim".into(), task_kind: TaskKind::Prove,
            target: SolveTarget { description: "p".into(), form: TargetForm::Proof, order: None, digits: None },
            done, conventions: String::new(), symbols, dimensions: BTreeMap::new(),
            assumptions: vec![], given_source: None, sources: vec![],
            roles: SolveRoles {
                solver: RoleModel { provider: "anthropic".into(), model: "claude-sonnet-4-6".into() },
                verifier: RoleModel { provider: "openai".into(), model: "gpt-5".into() },
                compute: None,
            },
            budgets: SolveBudgets::default(), review: ReviewPolicy::ProseOnly,
            tool_profile: event_kinds::SOLVE_TOOL_PROFILE_V1.into(), origin: None, math_sha256,
        };
        let mut st = SolveState::new();
        st.apply(&mk_ev(1, event_kinds::SOLVE_STARTED, json!({})));
        st.apply(&mk_ev(2, event_kinds::SOLVE_SETUP, serde_json::to_value(setup).unwrap()));
        st
    }

    #[test]
    fn clamp_and_cost_labels_are_bounded_and_r22_clean() {
        assert_eq!((clamp_review_count(0), clamp_review_count(3), clamp_review_count(99)), (1, 3, 5));
        assert_eq!(estimated_extra_review_calls(1, DEFAULT_CALLS_PER_REVIEW), 0);
        assert_eq!(estimated_extra_review_calls(3, DEFAULT_CALLS_PER_REVIEW), 4);
        assert_eq!(estimated_extra_review_calls(9, DEFAULT_CALLS_PER_REVIEW), 8);
        assert_eq!(estimated_review_cost_label(1, 2), "1 review (0 extra calls)");
        assert_eq!(estimated_review_cost_label(3, 2), "3 reviews (+4 est. calls)");
        for n in 0..=7 {
            let label = estimated_review_cost_label(n, 2).to_ascii_lowercase();
            for bad in ["verified", "proved", "new", "novel", "computed"] {
                assert!(!label.contains(bad), "forbidden `{bad}` in `{label}`");
            }
        }
    }

    #[test]
    fn tally_review_votes_enforces_quorum_independence_and_refutation() {
        let solver = RoleModel { provider: "anthropic".into(), model: "claude-sonnet-4-6".into() };
        let vote = |p: &str, m: &str, v: ReviewVerdict, ind| ReviewVote {
            provider: p.into(), model: m.into(), verdict: v, independence: ind,
        };
        let votes = vec![
            vote("openai", "gpt-5", ReviewVerdict::Accepted, None),
            vote("gemini", "gemini-2.5-pro", ReviewVerdict::Accepted, None),
            vote("openai", "gpt-5", ReviewVerdict::Accepted, None),
        ];
        let t = tally_review_votes(&solver, &votes, 3);
        assert_eq!((t.agreed, t.refuted, t.inconclusive, t.total, t.distinct_models), (3, 0, 0, 3, 2));
        assert!(t.has_different_model && t.meets_quorum(true));
        assert_eq!(t.tier_from_tally(), Some(Tier::ModelAgreed));
        assert_eq!(wording::format_review_tally(&t).as_deref(), Some("3 of 3 independent reviews agree (2 models)"));

        // Missing quorum never upgrades to ModelAgreed.
        let short = tally_review_votes(&solver, &votes[..2], 3);
        assert_eq!(short.tier_from_tally(), None);
        assert!(!short.meets_quorum(false));

        // Any refutation forces Failed even when quorum of agreed votes also exists.
        let mut with_ref = votes.clone();
        with_ref.push(vote("anthropic", "claude-opus-4", ReviewVerdict::Rejected, None));
        let ref_t = tally_review_votes(&solver, &with_ref, 2);
        assert_eq!(ref_t.tier_from_tally(), Some(Tier::Failed));
        assert!(!ref_t.meets_quorum(false));
        assert_eq!(wording::format_review_tally(&ref_t).as_deref(), Some("3 of 4 reviews agree (1 refuted)"));

        // Same-model reviews fail closed even with spoofed independence.
        let same_votes = vec![
            vote("anthropic", "claude-sonnet-4-6", ReviewVerdict::Accepted, Some(ReviewIndependence::DifferentProvider)),
            vote("claude", "anthropic/claude-sonnet-4-6", ReviewVerdict::Accepted, None),
        ];
        let same_t = tally_review_votes(&solver, &same_votes, 2);
        assert_eq!(same_t.tier_from_tally(), Some(Tier::ModelAgreedSameModel));
        assert!(same_t.meets_quorum(false) && !same_t.meets_quorum(true));
        assert_eq!(wording::format_review_tally(&same_t).as_deref(), Some("2 of 2 reviews agree (same model)"));
    }

    #[test]
    fn configured_review_count_and_wp1_trivial_check_downgrade_to_inconclusive() {
        let mut st = seed_state(vec![DoneCriterion {
            id: "c_final".into(), kind: DoneCriterionKind::FinalTierAtLeast,
            params: json!({ "tier": "model_agreed", "review_count": 2 }),
        }]);
        assert_eq!(configured_review_count(&st), 2);
        st.apply(&mk_ev(3, event_kinds::PROOF_ENTRY, json!({
            "entry_id": "e-1", "entry_type": StepEntryType::FinalAnswer, "summary": "s",
            "details": "d", "depends_on": [], "claim_sha256": "csha-1", "entry_sha256": "esha-1",
        })));
        let math_sha = st.setup.as_ref().unwrap().math_sha256.clone();
        st.apply(&mk_ev(4, event_kinds::SOLVE_CHECK, serde_json::to_value(SolveCheck {
            check_id: "chk-triv".into(), claim_sha256: "csha-1".into(), claim_index: 0,
            entry_id: Some("e-1".into()), math_sha256: math_sha, name: "identity_symbolic".into(),
            registry_sha256: "reg".into(), params: json!({}), outcome: CheckOutcome::Trivial,
            asked_by: CheckRequester::Host, receipt: ReceiptRef { call_id: "c-chk".into(), result_seq: 4 },
            evidence: json!({ "identical_sides": true }), evidence_sha256: "ev".into(),
        }).unwrap()));
        st.apply(&mk_ev(5, event_kinds::PROOF_VERIFICATION, json!({
            "target_entry_id": "e-1", "entry_sha256": "esha-1", "verdict": "accepted",
            "independence": "different_provider", "verifier_model": "gpt-5", "checks_cited": ["chk-triv"],
        })));
        let tally = tally_reviews_for_entry(&st, st.entry("e-1").unwrap(), configured_review_count(&st));
        assert_eq!((tally.agreed, tally.refuted, tally.inconclusive, tally.total), (0, 0, 1, 1));
        assert_eq!(tally.tier_from_tally(), None);
        assert_eq!(st.tier("e-1").unwrap().own, Tier::Unchecked);
        let badge = st.badge("e-1").unwrap();
        assert_eq!(badge.review_tally, Some(tally));
        assert_eq!(badge.review_tally_line.as_deref(), Some("0 of 1 review agrees (1 inconclusive)"));
    }
}
