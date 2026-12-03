//! F27: `re-search fork` writes the child's session meta, titled "Fork of <parent title>"
//! like the UI fork route, so the rail does not fall back to the copied first prompt.

use ledger::Ledger;
use serde_json::{json, Value};
use std::process::Command;

#[test]
fn cli_fork_writes_fork_of_parent_title_meta() {
    let dir = std::env::temp_dir().join(format!("cli-fork-meta-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.as_path();
    let parent = "s-0f0f0f0f0f0f0f0f";
    {
        let ledger = Ledger::open_readwrite(data).unwrap();
        ledger.append_with_hash(parent, "session.start", 1, &json!({ "prompt": "Compute the Basel sum" })).unwrap();
        ledger.append_with_hash(parent, "session.end", 1, &json!({ "outcome": "completed" })).unwrap();
    }

    let out = Command::new(env!("CARGO_BIN_EXE_re-search"))
        .args(["fork", parent, "--at-seq", "2", "--data-dir", data.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    let child = receipt["new_session"].as_str().unwrap();

    let meta_path = data.join("sessions").join(child).join("meta.json");
    let meta: Value = serde_json::from_slice(&std::fs::read(&meta_path).expect("CLI fork must write meta.json")).unwrap();
    assert_eq!(meta["title"], "Fork of Compute the Basel sum");
    assert_eq!(meta["allow_model_title"], false);
    assert_eq!(meta["fork_info"]["parent_session"], parent);
    assert_eq!(meta["fork_info"]["forked_at_seq"], 2);
    let _ = std::fs::remove_dir_all(&dir);
}
