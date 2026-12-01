use super::annotate_blind_symbolic_evidence;
use serde_json::json;

#[test]
fn trivial_across_distinct_independent_handles_replaces_misleading_reason() {
    let raw = json!({
        "identical_sides": true,
        "reason": "both sides are structurally identical before simplification; nothing was checked",
    });
    let out = annotate_blind_symbolic_evidence(Some("trivial"), true, raw);
    assert_eq!(out["identical_sides"], true);
    assert_eq!(
        out["reason"],
        "both independent computations produced identical simplified SymPy expressions"
    );
    assert!(
        !out["reason"]
            .as_str()
            .unwrap()
            .contains("nothing was checked")
    );
}

#[test]
fn trivial_for_same_handle_or_non_trivial_outcome_preserves_original_evidence() {
    let raw_trivial = json!({
        "identical_sides": true,
        "reason": "both sides are structurally identical before simplification; nothing was checked",
    });
    let same_handle = annotate_blind_symbolic_evidence(Some("trivial"), false, raw_trivial.clone());
    assert_eq!(same_handle, raw_trivial);

    let raw_pass = json!({ "exact": true, "residual_latex": "0" });
    let pass_out = annotate_blind_symbolic_evidence(Some("pass"), true, raw_pass.clone());
    assert_eq!(pass_out, raw_pass);
}
