//! F1 regression: a cited receipt's derived dependency is its owner step (the first active
//! entry that cited it), never a superseded citer or a later sibling co-citer.

use super::*;
use crate::solve_model::StepEntryType;

fn citing_entry(id: &str, refs: &[&str], superseded_by: Option<&str>) -> SolveEntry {
    SolveEntry {
        entry_id: id.into(),
        seq: 1,
        entry_type: StepEntryType::SymbolicComputation,
        summary: String::new(),
        details: String::new(),
        latex: None,
        depends_on: Vec::new(),
        derived_depends_on: Vec::new(),
        tool_call_ref: None,
        tool_call_refs: refs.iter().map(|s| (*s).into()).collect(),
        claims: Vec::new(),
        claim_sha256: None,
        entry_sha256: None,
        origin: None,
        source_ref: None,
        transcription: None,
        superseded_by: superseded_by.map(Into::into),
        blocked_reason: None,
    }
}

#[test]
fn compute_derived_deps_skips_superseded_receipt_cocitations() {
    // Session shape of ledger s-3153aa56dbfc8896: e-2 and e-3 cite call-A and were both
    // superseded by e-4, which cites call-B.
    let entries = vec![
        citing_entry("e-2", &["call-A"], Some("e-4")),
        citing_entry("e-3", &["call-X", "call-A"], Some("e-4")),
        citing_entry("e-4", &["call-B"], None),
    ];
    let derived = compute_derived_deps(
        &[],
        &["call-B".into(), "call-A".into()],
        &BTreeMap::new(),
        &entries,
        Some("e-6"),
    );
    assert_eq!(derived, vec!["e-4"]);
}

#[test]
fn compute_derived_deps_takes_only_the_first_active_citer_as_receipt_owner() {
    // e-4 first cited call-B; e-5 and e-6 later co-cited it. A correction e-7 citing call-B
    // depends on the owner e-4 only, not on e-6 (the predecessor it is about to replace).
    let entries = vec![
        citing_entry("e-4", &["call-B"], None),
        citing_entry("e-5", &["call-B"], None),
        citing_entry("e-6", &["call-B", "call-A"], None),
    ];
    let derived =
        compute_derived_deps(&[], &["call-B".into()], &BTreeMap::new(), &entries, Some("e-7"));
    assert_eq!(derived, vec!["e-4"]);
}

#[test]
fn compute_derived_deps_keeps_live_owner_after_superseded_first_citer() {
    // The first citer e-2 is superseded; the next active citer e-5 is the live owner, so a
    // genuine dependency on a live step is kept (and can still turn the new step Stale).
    let entries = vec![
        citing_entry("e-2", &[" call-A "], Some("e-4")),
        citing_entry("e-4", &["call-B"], None),
        citing_entry("e-5", &["call-A"], None),
    ];
    let derived =
        compute_derived_deps(&[], &["call-A".into()], &BTreeMap::new(), &entries, Some("e-6"));
    assert_eq!(derived, vec!["e-5"]);
}
