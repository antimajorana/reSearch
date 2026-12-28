use ledger::Ledger;
use serde_json::json;

#[test]
fn legacy_research_objects_are_verified_and_backed_up_but_uncommitted_bytes_are_retained() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Ledger::open(tmp.path()).unwrap();
    let mut hashes = vec![];
    for (kind, slot) in [
        ("solve.expr", "srepr_blob"),
        ("solve.artifact", "blob"),
        ("investigation.skeleton", "blob"),
    ] {
        let hash = db.put_blob(kind.as_bytes()).unwrap();
        db.append("history", kind, 1, &json!({(slot):hash}))
            .unwrap();
        hashes.push(hash);
    }
    db.append(
        "history",
        "solve.expr",
        1,
        &json!({"srepr_blob":"","portable":false}),
    )
    .unwrap();
    let partial = db.put_blob(b"write before a crash").unwrap();
    drop(db);
    let db = Ledger::open(tmp.path()).unwrap();
    let (_, refs) = db.backup_session("history").unwrap();
    for h in &hashes {
        assert!(refs.contains(h));
    }
    assert_eq!(db.verify_all().unwrap().unreferenced_blobs, 1);
    assert_eq!(db.get_blob(&partial).unwrap(), b"write before a crash");
    db.append("next", "model.request", 1, &json!({"raw_blob":partial}))
        .unwrap();
    assert_eq!(db.verify_all().unwrap().unreferenced_blobs, 0);
}
