//! Durable Solve checkpoints and per-step node states (Proved / Blocked / Open).
//!
//! Pure deterministic derivation from folded [`SolveState`] or raw ledger [`Event`]s.
//! No I/O, no ledger writes, and no randomness.

use crate::proof_closure::all_deps;
use crate::solve_model::{SolveEntry, StepEntryType};
use crate::solve_state::SolveState;
use crate::solve_status::{StepTier, Tier};
use ledger::Event;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// High-level checkpoint classification of a Solve proof-graph node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StepNodeState {
    Proved,
    Blocked { reason: String },
    Open,
}

/// Summary of an active `blocked` step in a [`SolveCheckpoint`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedStepSummary {
    pub entry_id: String,
    pub reason: String,
}

/// Deterministic checkpoint summary derived from active Solve steps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolveCheckpoint {
    pub upto_seq: u64,
    pub node_states: BTreeMap<String, StepNodeState>,
    pub proved_step_ids: Vec<String>,
    pub blocked_steps: Vec<BlockedStepSummary>,
    pub open_leaf_step_ids: Vec<String>,
    pub frontier_step_ids: Vec<String>,
}

/// Derive a single step's [`StepNodeState`] from its folded entry and effective tier.
pub fn derive_node_state(entry: &SolveEntry, tier: Option<&StepTier>) -> StepNodeState {
    if entry.entry_type == StepEntryType::Blocked {
        let reason = entry
            .blocked_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| entry.summary.trim())
            .to_string();
        return StepNodeState::Blocked { reason };
    }

    let is_proved = tier.is_some_and(|t| {
        !t.stale
            && matches!(
                t.effective,
                Tier::Verified
                    | Tier::Given
                    | Tier::Cited
                    | Tier::CheckedByYou
                    | Tier::CheckedNumerically
                    | Tier::ModelAgreed
            )
    });
    if is_proved {
        StepNodeState::Proved
    } else {
        StepNodeState::Open
    }
}

/// Deterministically derive [`StepNodeState`] for every entry in `state.entries`.
pub fn compute_all_node_states(state: &SolveState) -> BTreeMap<String, StepNodeState> {
    let mut out = BTreeMap::new();
    for entry in &state.entries {
        let ns = derive_node_state(entry, state.tier(&entry.entry_id));
        out.insert(entry.entry_id.clone(), ns);
    }
    out
}

/// Deterministically derive a [`SolveCheckpoint`] from a sequence of ledger events.
pub fn from_events(events: &[Event]) -> SolveCheckpoint {
    SolveCheckpoint::from_events(events)
}

impl SolveCheckpoint {
    /// Deterministically derive a checkpoint summary from active (non-superseded) entries in `state`.
    pub fn from_state(state: &SolveState) -> Self {
        let active: Vec<&SolveEntry> = state.active_entries();

        let mut node_states = BTreeMap::new();
        let mut proved_step_ids = Vec::new();
        let mut blocked_steps = Vec::new();
        let mut open_step_ids = Vec::new();
        let mut depended_by_active_non_blocked: BTreeSet<&str> = BTreeSet::new();

        for entry in &active {
            if entry.entry_type != StepEntryType::Blocked {
                for dep in all_deps(entry) {
                    depended_by_active_non_blocked.insert(dep);
                }
            }
            let ns = derive_node_state(entry, state.tier(&entry.entry_id));
            match &ns {
                StepNodeState::Proved => proved_step_ids.push(entry.entry_id.clone()),
                StepNodeState::Blocked { reason } => blocked_steps.push(BlockedStepSummary {
                    entry_id: entry.entry_id.clone(),
                    reason: reason.clone(),
                }),
                StepNodeState::Open => open_step_ids.push(entry.entry_id.clone()),
            }
            node_states.insert(entry.entry_id.clone(), ns);
        }

        let mut open_leaf_step_ids: Vec<String> = open_step_ids
            .iter()
            .filter(|id| !depended_by_active_non_blocked.contains(id.as_str()))
            .cloned()
            .collect();
        if open_leaf_step_ids.is_empty() && !open_step_ids.is_empty() {
            open_leaf_step_ids = open_step_ids;
        }

        let frontier_step_ids = if !open_leaf_step_ids.is_empty() {
            open_leaf_step_ids.clone()
        } else {
            proved_step_ids
                .iter()
                .filter(|id| !depended_by_active_non_blocked.contains(id.as_str()))
                .cloned()
                .collect()
        };

        Self {
            upto_seq: state.upto_seq,
            node_states,
            proved_step_ids,
            blocked_steps,
            open_leaf_step_ids,
            frontier_step_ids,
        }
    }

    /// Deterministically derive a checkpoint summary from raw ledger events.
    pub fn from_events(events: &[Event]) -> Self {
        let state = SolveState::from_events(events);
        Self::from_state(&state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve_model::{compute_entry_sha256, event_kinds, StepOrigin};
    use crate::solve_steps::run_step_record;
    use crate::ResearchEnv;
    use ledger::Ledger;
    use serde_json::{json, Value};
    use tempfile::TempDir;

    fn mk_event(seq: u64, kind: &str, payload: Value) -> Event {
        Event {
            session: "sess-cp".into(),
            seq,
            ts_ms: (seq as i64) * 1000,
            kind: kind.into(),
            schema_version: 1,
            payload,
            prev_hash: "0".repeat(64),
            event_hash: "a".repeat(64),
        }
    }

    fn mk_tier(effective: Tier, stale: bool) -> StepTier {
        StepTier {
            own: effective,
            effective,
            lowered_by: Vec::new(),
            broken_by: Vec::new(),
            unchecked_deps: Vec::new(),
            sublabels: Vec::new(),
            flags: Vec::new(),
            check_note: None,
            stale,
        }
    }

    fn mk_entry(id: &str, entry_type: StepEntryType, summary: &str, blocked_reason: Option<&str>) -> SolveEntry {
        SolveEntry {
            entry_id: id.into(),
            seq: 1,
            entry_type,
            summary: summary.into(),
            details: String::new(),
            latex: None,
            depends_on: Vec::new(),
            derived_depends_on: Vec::new(),
            tool_call_ref: None,
            tool_call_refs: Vec::new(),
            claims: Vec::new(),
            claim_sha256: None,
            entry_sha256: None,
            origin: Some(StepOrigin::Solver),
            source_ref: None,
            transcription: None,
            superseded_by: None,
            blocked_reason: blocked_reason.map(str::to_string),
        }
    }

    #[test]
    fn derive_node_state_covers_proved_blocked_and_open_tiers() {
        let deriv = mk_entry("e-1", StepEntryType::Derivation, "step", None);
        for proved_tier in [
            Tier::Verified,
            Tier::Given,
            Tier::Cited,
            Tier::CheckedByYou,
            Tier::CheckedNumerically,
            Tier::ModelAgreed,
        ] {
            assert_eq!(derive_node_state(&deriv, Some(&mk_tier(proved_tier, false))), StepNodeState::Proved);
            assert_eq!(derive_node_state(&deriv, Some(&mk_tier(proved_tier, true))), StepNodeState::Open);
        }
        for open_tier in [
            Tier::ModelAgreedSameModel,
            Tier::AssumedByModel,
            Tier::Unchecked,
            Tier::Stale,
            Tier::Failed,
        ] {
            assert_eq!(derive_node_state(&deriv, Some(&mk_tier(open_tier, false))), StepNodeState::Open);
        }
        assert_eq!(derive_node_state(&deriv, None), StepNodeState::Open);

        let blocked_with_reason =
            mk_entry("e-2", StepEntryType::Blocked, "fallback summary", Some("  missing lemma  "));
        assert_eq!(
            derive_node_state(&blocked_with_reason, Some(&mk_tier(Tier::Verified, false))),
            StepNodeState::Blocked { reason: "missing lemma".into() }
        );

        let blocked_blank_reason =
            mk_entry("e-3", StepEntryType::Blocked, "  summary reason  ", Some("   "));
        assert_eq!(
            derive_node_state(&blocked_blank_reason, None),
            StepNodeState::Blocked { reason: "summary reason".into() }
        );

        assert_eq!(serde_json::to_value(StepNodeState::Proved).unwrap(), json!({"state": "proved"}));
        assert_eq!(
            serde_json::to_value(StepNodeState::Blocked { reason: "gap".into() }).unwrap(),
            json!({"state": "blocked", "reason": "gap"})
        );
        assert_eq!(serde_json::to_value(StepNodeState::Open).unwrap(), json!({"state": "open"}));
    }

    #[test]
    fn checkpoint_classifies_proved_blocked_open_superseded_and_leaves() {
        let events = vec![
            // e-1: setup assumption -> Given -> Proved
            mk_event(1, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-1",
                "entry_type": "assumption",
                "summary": "Initial hypothesis",
                "details": "x > 0",
                "depends_on": [],
                "origin": "setup",
                "entry_sha256": compute_entry_sha256(None, "Initial hypothesis", "x > 0"),
            })),
            // e-2: open derivation (will be superseded by e-3)
            mk_event(2, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-2",
                "entry_type": "derivation",
                "summary": "Old draft",
                "details": "d",
                "depends_on": ["e-1"],
            })),
            // e-3: open derivation depending on e-1
            mk_event(3, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-3",
                "entry_type": "derivation",
                "summary": "Intermediate open step",
                "details": "d",
                "depends_on": ["e-1"],
            })),
            mk_event(4, event_kinds::PROOF_SUPERSEDE, json!({
                "entry_id": "e-2",
                "replaced_by": "e-3",
            })),
            // e-4: open leaf depending on e-3 (so e-3 is no longer a leaf)
            mk_event(5, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-4",
                "entry_type": "derivation",
                "summary": "Downstream open leaf",
                "details": "d",
                "depends_on": ["e-3"],
            })),
            // e-5: blocked step depending on e-4 (blocked deps must NOT mask e-4 as an open leaf)
            mk_event(6, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-5",
                "entry_type": "blocked",
                "summary": "Cannot integrate",
                "details": "Needs contour argument",
                "depends_on": ["e-4"],
                "blocked_reason": "Missing pole residue bound",
            })),
        ];

        let state = SolveState::from_events(&events);
        // Superseded entry still resolves via SolveState::node_state
        assert_eq!(state.node_state("e-2"), Some(&StepNodeState::Open));

        let cp = state.checkpoint_summary();
        assert_eq!(cp, from_events(&events));
        assert_eq!(cp.upto_seq, 6);
        assert!(!cp.node_states.contains_key("e-2"));
        assert_eq!(cp.proved_step_ids, vec!["e-1"]);
        assert_eq!(
            cp.blocked_steps,
            vec![BlockedStepSummary {
                entry_id: "e-5".into(),
                reason: "Missing pole residue bound".into(),
            }]
        );
        assert_eq!(cp.open_leaf_step_ids, vec!["e-4"]);
        assert_eq!(cp.frontier_step_ids, vec!["e-4"]);

        // Determinism: incremental fold matches batch fold identically.
        let mut inc = SolveState::new();
        for ev in &events {
            inc.apply(ev);
        }
        assert_eq!(inc.checkpoint_summary(), cp);
        assert_eq!(
            serde_json::to_string(&inc.checkpoint_summary()).unwrap(),
            serde_json::to_string(&cp).unwrap()
        );
    }

    #[test]
    fn checkpoint_frontier_falls_back_to_proved_leaves_when_no_open_steps() {
        let events = vec![
            mk_event(1, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-1",
                "entry_type": "assumption",
                "summary": "Base given",
                "details": "a",
                "depends_on": [],
                "origin": "setup",
                "entry_sha256": compute_entry_sha256(None, "Base given", "a"),
            })),
            mk_event(2, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-2",
                "entry_type": "assumption",
                "summary": "Second given depending on e-1",
                "details": "b",
                "depends_on": ["e-1"],
                "origin": "setup",
                "entry_sha256": compute_entry_sha256(None, "Second given depending on e-1", "b"),
            })),
            mk_event(3, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-3",
                "entry_type": "blocked",
                "summary": "Stuck branch",
                "details": "c",
                "depends_on": ["e-2"],
                "blocked_reason": "Needs external constant",
            })),
        ];

        let cp = SolveCheckpoint::from_events(&events);
        assert_eq!(cp.proved_step_ids, vec!["e-1", "e-2"]);
        assert!(cp.open_leaf_step_ids.is_empty());
        // e-1 is depended on by e-2; e-2 is only depended on by blocked e-3, so e-2 is the frontier.
        assert_eq!(cp.frontier_step_ids, vec!["e-2"]);
    }

    #[test]
    fn checkpoint_open_cycle_falls_back_to_all_active_open_steps() {
        let events = vec![
            mk_event(1, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-1",
                "entry_type": "derivation",
                "summary": "Cycle A",
                "details": "a",
                "depends_on": ["e-2"],
            })),
            mk_event(2, event_kinds::PROOF_ENTRY, json!({
                "entry_id": "e-2",
                "entry_type": "derivation",
                "summary": "Cycle B",
                "details": "b",
                "depends_on": ["e-1"],
            })),
        ];
        let cp = SolveCheckpoint::from_events(&events);
        assert_eq!(cp.open_leaf_step_ids, vec!["e-1", "e-2"]);
        assert_eq!(cp.frontier_step_ids, vec!["e-1", "e-2"]);
    }

    #[test]
    fn step_record_validates_and_persists_blocked_steps() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        let ledger = Ledger::open(&data).unwrap();
        let env = ResearchEnv::with_workspace(data, ws).unwrap();
        let sid = "s-blocked-1";

        // Missing or blank blocked_reason rejected for blocked entry.
        assert!(run_step_record(
            &env, &ledger, sid, "solver",
            &json!({ "entry_type": "blocked", "summary": "Stuck", "details": "No route" }),
        )
        .is_err());
        assert!(run_step_record(
            &env, &ledger, sid, "solver",
            &json!({ "entry_type": "blocked", "summary": "Stuck", "details": "No route", "blocked_reason": "   " }),
        )
        .is_err());

        // Non-empty blocked_reason rejected for non-blocked entry.
        assert!(run_step_record(
            &env, &ledger, sid, "solver",
            &json!({
                "entry_type": "assumption",
                "summary": "Ansatz",
                "details": "d",
                "blocked_reason": "should not be allowed",
            }),
        )
        .is_err());

        // Valid blocked step with empty depends_on succeeds and persists blocked_reason + node_state.
        let res = run_step_record(
            &env, &ledger, sid, "solver",
            &json!({
                "entry_type": "blocked",
                "summary": "Integral diverges",
                "details": "Need regularization",
                "blocked_reason": "  UV divergence at k -> inf  ",
            }),
        )
        .unwrap();
        assert_eq!(res["entry_id"], "e-1");
        assert_eq!(res["entry_type"], "blocked");
        assert_eq!(res["blocked_reason"], "UV divergence at k -> inf");
        assert_eq!(
            res["node_state"],
            json!({ "state": "blocked", "reason": "UV divergence at k -> inf" })
        );

        let events = ledger.read_session(sid).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].payload["blocked_reason"], "UV divergence at k -> inf");
        assert_eq!(
            events[0].payload["node_state"],
            json!({ "state": "blocked", "reason": "UV divergence at k -> inf" })
        );

        let cp = SolveCheckpoint::from_events(&events);
        assert_eq!(
            cp.blocked_steps,
            vec![BlockedStepSummary {
                entry_id: "e-1".into(),
                reason: "UV divergence at k -> inf".into(),
            }]
        );
    }
}
