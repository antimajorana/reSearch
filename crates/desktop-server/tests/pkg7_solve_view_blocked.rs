//! Tests for blocked Solve steps, durable checkpoint summaries, R22 badge wording,
//! and incremental `SolveViewProjection` parity (`H3`).

use desktop_server::solve_projection::SolveViewProjection;
use desktop_server::solve_view::{build_solve_view, build_solve_view_from_projection};
use ledger::{Ledger, SessionProjection};
use research_tools::solve_model::{compute_entry_sha256, event_kinds};
use serde_json::{json, Value};
use tempfile::TempDir;

fn seed_blocked_solve_session(ledger: &Ledger, sid: &str) {
    ledger
        .append_with_hash(
            sid,
            event_kinds::SOLVE_STARTED,
            1,
            &json!({ "mode": "solve", "tool_profile": event_kinds::SOLVE_TOOL_PROFILE_V1 }),
        )
        .unwrap();

    // e-1: given assumption -> effective Tier::Given -> StepNodeState::Proved
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-1",
                "entry_type": "assumption",
                "summary": "Hamiltonian is Hermitian on finite lattice",
                "details": "H = H^dagger",
                "depends_on": [],
                "origin": "setup",
                "entry_sha256": compute_entry_sha256(
                    None,
                    "Hamiltonian is Hermitian on finite lattice",
                    "H = H^dagger"
                ),
            }),
        )
        .unwrap();

    // e-2: open derivation depending on e-1 -> StepNodeState::Open
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-2",
                "entry_type": "derivation",
                "summary": "Construct variational trial state from ground sector",
                "details": "Draft bound pending check",
                "depends_on": ["e-1"],
                "origin": "solver",
                "entry_sha256": compute_entry_sha256(
                    None,
                    "Construct variational trial state from ground sector",
                    "Draft bound pending check"
                ),
            }),
        )
        .unwrap();

    // e-3: blocked step depending on e-1 -> StepNodeState::Blocked
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-3",
                "entry_type": "blocked",
                "summary": "Cannot bound adiabatic error term",
                "details": "Requires uniform lower bound on Delta(L)",
                "depends_on": ["e-1"],
                "origin": "solver",
                "blocked_reason": "Missing spectral gap bound",
                "entry_sha256": compute_entry_sha256(
                    None,
                    "Cannot bound adiabatic error term",
                    "Requires uniform lower bound on Delta(L)"
                ),
            }),
        )
        .unwrap();
}

#[test]
fn solve_view_exposes_blocked_node_checkpoint_r22_badges_and_projection_parity() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(&tmp.path().join("data")).unwrap();
    let sid = "s-pkg7-blocked";
    seed_blocked_solve_session(&ledger, sid);

    let events = ledger.read_session(sid).unwrap();
    let toolbox = json!({ "available": false });
    let grants = json!({ "auto_approve_tools": false, "pending_approvals": [] });

    let view = build_solve_view(&events, false, toolbox.clone(), grants.clone(), true);

    // 1. Verify steps payload includes blocked_reason and node_state.
    let steps = view["steps"].as_array().expect("steps array");
    let step_e1 = steps.iter().find(|s| s["entry_id"] == "e-1").expect("step e-1");
    let step_e2 = steps.iter().find(|s| s["entry_id"] == "e-2").expect("step e-2");
    let step_e3 = steps.iter().find(|s| s["entry_id"] == "e-3").expect("step e-3");

    assert_eq!(step_e1["node_state"], json!({ "state": "proved" }));
    assert!(step_e1["blocked_reason"].is_null());
    assert_eq!(step_e2["node_state"], json!({ "state": "open" }));
    assert!(step_e2["blocked_reason"].is_null());
    assert_eq!(step_e3["entry_type"], "blocked");
    assert_eq!(step_e3["blocked_reason"], "Missing spectral gap bound");
    assert_eq!(
        step_e3["node_state"],
        json!({ "state": "blocked", "reason": "Missing spectral gap bound" })
    );

    // 2. Verify graph nodes payload has Blocked badge (tone "warn"), blocked_reason,
    //    and obeys R22 wording (no "verified", "proved", "new", or "novel" in badges or graph JSON).
    let graph_str = view["graph"].to_string().to_ascii_lowercase();
    assert!(!graph_str.contains("proved"), "R22 violation: `proved` leaked into graph JSON: {graph_str}");
    let nodes = view["graph"]["nodes"].as_array().expect("graph nodes array");
    let node_e3 = nodes.iter().find(|n| n["id"] == "e-3").expect("graph node e-3");
    assert_eq!(node_e3["blocked_reason"], "Missing spectral gap bound");
    let e3_badges = node_e3["badges"].as_array().expect("e-3 badges");
    assert!(
        e3_badges.iter().any(|b| {
            b["text"] == "Blocked"
                && b["tone"] == "warn"
                && b["icon"] == "warn"
                && b["border"] == "dashed"
        }),
        "expected Blocked warn badge on e-3, got: {e3_badges:?}"
    );

    let forbidden_r22 = ["verified", "proved", "new", "novel"];
    for node in nodes {
        let badges = node["badges"].as_array().expect("node badges array");
        for badge in badges {
            let text = badge["text"].as_str().unwrap_or("").to_ascii_lowercase();
            for bad in forbidden_r22 {
                assert!(
                    !text.contains(bad),
                    "R22 violation: badge text `{text}` on node {} contains `{bad}`",
                    node["id"]
                );
            }
        }
    }

    // 3. Verify durable checkpoint summary on view.
    assert_eq!(view["checkpoint"]["proved_step_ids"], json!(["e-1"]));
    assert_eq!(view["checkpoint"]["open_leaf_step_ids"], json!(["e-2"]));
    assert_eq!(view["checkpoint"]["frontier_step_ids"], json!(["e-2"]));
    assert_eq!(
        view["checkpoint"]["blocked_steps"],
        json!([{ "entry_id": "e-3", "reason": "Missing spectral gap bound" }])
    );

    // 4. Verify H3 incremental SessionProjection parity (byte-identical JSON).
    let mut proj = SolveViewProjection::empty();
    for ev in &events {
        proj.apply(ev);
    }
    let view_from_proj: Value =
        build_solve_view_from_projection(&proj, None, false, toolbox, grants, true);
    assert_eq!(
        serde_json::to_string(&view_from_proj).unwrap(),
        serde_json::to_string(&view).unwrap(),
        "incremental SolveViewProjection must produce byte-identical JSON to build_solve_view"
    );
}
