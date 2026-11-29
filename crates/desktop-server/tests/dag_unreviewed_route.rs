//! HTTP integration test for #26: Direct/Research Proof DAG labels unreviewed entries
//! `"Not reviewed"` (never `"pending"`) while keeping `review_status == "pending"`.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::start_desktop_server;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use serde_json::{json, Value};
use tempfile::TempDir;

#[test]
fn direct_mode_dag_route_labels_unverified_entries_not_reviewed() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let ledger = Ledger::open(&data_dir).unwrap();
    let sid = "s-direct-dag";
    ledger
        .append_with_hash(sid, "session.start", 1, &json!({ "prompt": "Evaluate integral", "mode": "direct" }))
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-1",
                "entry_type": "derivation",
                "summary": "Integration by parts step",
                "details": "Detailed calculation",
                "depends_on": []
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_ENTRY,
            1,
            &json!({
                "entry_id": "e-2",
                "entry_type": "result",
                "summary": "Reviewed step",
                "details": "Detailed check",
                "depends_on": ["e-1"]
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::PROOF_VERIFICATION,
            1,
            &json!({ "target_entry_id": "e-2", "verdict": "accepted" }),
        )
        .unwrap();

    let srv = start_desktop_server(test_cfg(&data_dir, None, None, None)).unwrap();
    let auth = [("X-ReSearch-Token", srv.info.token.as_str())];
    let (st, _, raw) = raw_http(srv.addr.port(), "GET", &format!("/api/sessions/{sid}/dag"), &auth, b"");
    assert_eq!(st, 200);
    let dag: Value = serde_json::from_slice(&raw).unwrap();
    let entries = dag["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["entry_id"], "e-1");
    assert_eq!(entries[0]["status"], "Not reviewed");
    assert_eq!(entries[0]["review_status"], "pending");
    assert_ne!(entries[0]["status"], "pending");
    assert_eq!(entries[1]["entry_id"], "e-2");
    assert_eq!(entries[1]["status"], "accepted");
    srv.shutdown();
}
