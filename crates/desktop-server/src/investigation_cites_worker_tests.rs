use super::*;

fn mk_ev(seq: u64, kind: &str, payload: Value) -> Event {
    Event {
        session: "s-worker".to_string(),
        seq,
        ts_ms: (seq * 1000) as i64,
        kind: kind.to_string(),
        schema_version: 1,
        payload,
        prev_hash: String::new(),
        event_hash: String::new(),
    }
}

#[test]
fn worker_caller_read_yields_unconfirmed_read_false_cite() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ledger = Ledger::open(dir.path()).expect("open ledger");
    let path = "src-1/paper.tex";
    let events = vec![
        mk_ev(10, "investigation.question_requested", json!({ "source_id": "src-1" })),
        // Worker caller read lines 368..=370 -> caller_allowed must reject worker:* callers.
        mk_ev(
            11,
            "tool.request",
            json!({ "call_id": "w1", "tool": "read_paper_lines", "caller": "worker:reader-1" }),
        ),
        mk_ev(
            12,
            "tool.result",
            json!({
                "call_id": "w1",
                "ok": true,
                "result": {
                    "inline": serde_json::to_string(&json!({
                        "a_meta": {
                            "path": path,
                            "start_line": 365,
                            "end_line": 375,
                            "total_lines": 500
                        },
                        "text": "365\tdelegated"
                    })).unwrap()
                }
            }),
        ),
        // Primary non-worker caller read lines 10..=15 -> read: true.
        mk_ev(
            13,
            "tool.request",
            json!({ "call_id": "m1", "tool": "read_paper_lines", "caller": "investigator" }),
        ),
        mk_ev(
            14,
            "tool.result",
            json!({
                "call_id": "m1",
                "ok": true,
                "result": {
                    "inline": serde_json::to_string(&json!({
                        "a_meta": {
                            "path": path,
                            "start_line": 10,
                            "end_line": 15,
                            "total_lines": 500
                        },
                        "text": "10\tconfirmed"
                    })).unwrap()
                }
            }),
        ),
    ];

    let cites = answer_cites_with_bytes_and_sha(
        Some(&ledger),
        &events,
        10,
        path,
        None,
        Some(500),
        None,
        "Confirmed [L12] vs delegated [L368–370].",
    );
    assert_eq!(cites.len(), 2, "both cites within total_lines must be kept: {cites:?}");
    let c12 = cites.iter().find(|c| c["start"] == 12).expect("L12 cite");
    assert_eq!(c12["read"], true);
    let c368 = cites.iter().find(|c| c["start"] == 368 && c["end"] == 370).expect("L368-370 cite");
    assert_eq!(c368["read"], false, "delegated worker read must remain read:false");
}
