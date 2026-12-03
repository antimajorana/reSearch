//! F27: a fork made by the CLI gets the same "Fork of <parent title>" meta as the UI route.

use super::*;
use serde_json::json;

#[test]
fn cli_fork_meta_is_titled_fork_of_parent_title() {
    let tmp = tempfile::TempDir::new().unwrap();
    let data = tmp.path();
    let parent = "s-0123456789abcdef";
    let child = "s-fedcba9876543210";
    {
        let ledger = ledger::Ledger::open_readwrite(data).unwrap();
        ledger.append_with_hash(parent, "solve.setup", 1, &json!({ "statement": "Compute S" })).unwrap();
        ledger
            .append_with_hash(parent, "session.start", 1, &json!({ "prompt": "Continue Solve derivation." }))
            .unwrap();
        ledger.append_with_hash(parent, "session.title", 1, &json!({ "title": "Basel" })).unwrap();
    }
    let parent_meta = SessionMeta {
        id: parent.to_string(),
        title: DEFAULT_SESSION_TITLE.to_string(),
        route: Some("claude-cli".to_string()),
        ..SessionMeta::default()
    };
    let parent_dir = data.join("sessions").join(parent);
    std::fs::create_dir_all(&parent_dir).unwrap();
    std::fs::write(parent_dir.join("meta.json"), serde_json::to_vec(&parent_meta).unwrap()).unwrap();

    write_cli_fork_meta(data, parent, child, 3, Some("n starts at 2".to_string())).unwrap();

    let bytes = std::fs::read(data.join("sessions").join(child).join("meta.json")).unwrap();
    let meta: SessionMeta = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(meta.id, child);
    assert_eq!(meta.title, "Fork of Basel");
    assert_eq!(meta.allow_model_title, Some(false));
    assert_eq!(meta.route.as_deref(), Some("claude-cli"));
    let fork = meta.fork_info.as_ref().expect("fork info recorded");
    assert_eq!((fork.parent_session.as_str(), fork.forked_at_seq), (parent, 3));
    // The listed title is the meta title, not the copied kick prompt or the parent's own title.
    assert_eq!(session_title(Some(&meta), &[], child), "Fork of Basel");
}
