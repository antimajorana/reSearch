use export::{export_session_bytes, ExportFormat};
use ledger::Ledger;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn export_missing_ledger_returns_plain_message_without_local_paths() {
    let tmp = TempDir::new().unwrap();
    let dir_str = tmp.path().display().to_string();

    for fmt in [ExportFormat::Tex, ExportFormat::Html, ExportFormat::Zip] {
        let err = export_session_bytes(tmp.path(), "s-fresh-empty", fmt).unwrap_err();
        assert_eq!(err, "Session has no recorded turns to export yet.");
        assert!(!err.contains(&dir_str), "must not leak data_dir path: {err}");
        assert!(!err.contains("ledger.db"), "must not leak ledger.db path: {err}");
    }
}

#[test]
fn export_unknown_session_returns_plain_message_without_local_paths() {
    let tmp = TempDir::new().unwrap();
    let dir_str = tmp.path().display().to_string();
    {
        let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
        ledger
            .append_with_hash(
                "s-other",
                "session.start",
                1,
                &json!({"provider":"anthropic","model":"claude-test","prompt":"Hi"}),
            )
            .unwrap();
    }

    for fmt in [ExportFormat::Tex, ExportFormat::Html, ExportFormat::Zip] {
        let err = export_session_bytes(tmp.path(), "s-unrecorded", fmt).unwrap_err();
        assert_eq!(err, "Session has no recorded turns to export yet.");
        assert!(!err.contains(&dir_str), "must not leak data_dir path: {err}");
        assert!(!err.contains("ledger.db"), "must not leak ledger.db path: {err}");
    }
}

#[test]
fn export_verified_session_still_succeeds_for_tex_html_and_zip() {
    let tmp = TempDir::new().unwrap();
    {
        let ledger = Ledger::open_readwrite(tmp.path()).unwrap();
        ledger
            .append_with_hash(
                "s-valid",
                "session.start",
                1,
                &json!({"provider":"anthropic","model":"claude-test","prompt":"Derive 1 + 1."}),
            )
            .unwrap();
        ledger
            .append_with_hash(
                "s-valid",
                "proof.entry",
                1,
                &json!({"entry_id":"e-1","entry_type":"result","summary":"1 + 1 = 2","details":"Arithmetic."}),
            )
            .unwrap();
        ledger
            .append_with_hash("s-valid", "session.end", 1, &json!({"outcome":"completed"}))
            .unwrap();
    }

    let (tex_name, tex_bytes) = export_session_bytes(tmp.path(), "s-valid", ExportFormat::Tex).unwrap();
    assert_eq!(tex_name, "s-valid-report.tex");
    assert!(!tex_bytes.is_empty());

    let (html_name, html_bytes) = export_session_bytes(tmp.path(), "s-valid", ExportFormat::Html).unwrap();
    assert_eq!(html_name, "s-valid-report.html");
    assert!(!html_bytes.is_empty());

    let (zip_name, zip_bytes) = export_session_bytes(tmp.path(), "s-valid", ExportFormat::Zip).unwrap();
    assert_eq!(zip_name, "s-valid-bundle.zip");
    assert!(zip_bytes.starts_with(b"PK"));
}
