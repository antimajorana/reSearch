//! Main sweep 2 CLI regressions: integrity exit codes (C2), unknown-session wording (C7),
//! help/version (C4), unknown flags (C5), a missing data directory (C6), `verify` progress
//! (C8) and the `sessions` header (C9).

use ledger::Ledger;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("cli-sweep2-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bare(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_re-search")).args(args).output().unwrap()
}

fn cli(data: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_re-search"))
        .args(args)
        .args(["--data-dir", data.to_str().unwrap()])
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const GOOD: &str = "s-1a1a1a1a1a1a1a1a";
const BAD: &str = "s-2b2b2b2b2b2b2b2b";
const UNKNOWN: &str = "s-ffffffffffffffff";

/// Two sessions; BAD references a blob whose bytes are then overwritten.
fn tampered_ledger(dir: &Path) {
    let ledger = Ledger::open_readwrite(dir).unwrap();
    ledger.append(GOOD, "session.start", 1, &json!({ "prompt": "good" })).unwrap();
    ledger.append(BAD, "session.start", 1, &json!({ "prompt": "bad" })).unwrap();
    let h = ledger.put_blob(b"raw model bytes").unwrap();
    ledger.append(BAD, "model.text", 1, &json!({ "text": "x", "raw_blob": h })).unwrap();
    drop(ledger);
    std::fs::write(dir.join("blobs").join(&h[..2]).join(&h), b"tampered").unwrap();
}

#[test]
fn integrity_failures_exit_1_in_every_command_and_show_warns() {
    let dir = TempDir::new("tamper");
    tampered_ledger(&dir.0);
    let out_path = dir.0.join("out.html");
    let out_s = out_path.to_str().unwrap();
    let cases: [&[&str]; 6] = [
        &["verify", BAD],
        &["diff", BAD, GOOD],
        &["diff", GOOD, BAD],
        &["fork", BAD, "--at-seq", "1"],
        &["export", BAD, "--format", "html", "--out", out_s],
        &["writeup", BAD, "--format", "md", "--out", out_s],
    ];
    for args in cases {
        let out = cli(&dir.0, args);
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
        assert!(err.contains("ledger tamper detected"), "{args:?}: {err}");
        assert!(err.contains(&format!("re-search {}: session `{BAD}` failed verification", args[0])), "{args:?}: {err}");
    }
    // `show` still prints the events, but says on stderr that they failed verification.
    let out = cli(&dir.0, &["show", BAD]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(text(&out.stdout).contains("model.text"));
    assert!(err.contains("warning") && err.contains("failed verification"), "{err}");
    // A clean session shows without a warning.
    let out = cli(&dir.0, &["show", GOOD]);
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
}

#[test]
fn unknown_session_message_is_the_same_everywhere() {
    let dir = TempDir::new("unknown");
    Ledger::open_readwrite(&dir.0).unwrap().append(GOOD, "session.start", 1, &json!({ "prompt": "p" })).unwrap();
    let out_path = dir.0.join("out.tex");
    let out_s = out_path.to_str().unwrap();
    let cases: [&[&str]; 7] = [
        &["show", UNKNOWN],
        &["verify", UNKNOWN],
        &["fork", UNKNOWN, "--at-seq", "1"],
        &["diff", GOOD, UNKNOWN],
        &["diff", UNKNOWN, GOOD],
        &["export", UNKNOWN, "--format", "tex", "--out", out_s],
        &["writeup", UNKNOWN, "--format", "md", "--out", out_s],
    ];
    for args in cases {
        let out = cli(&dir.0, args);
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {err}");
        assert!(err.starts_with(&format!("re-search: unknown session `{UNKNOWN}`")), "{args:?}: {err}");
    }
}

#[test]
fn help_and_version_exit_0() {
    for args in [&["--help"][..], &["-h"], &["help"], &["show", "--help"], &["export", "s-1", "--help"]] {
        let out = bare(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", text(&out.stderr));
        assert!(text(&out.stdout).starts_with("usage:"), "{args:?}");
        assert!(out.stderr.is_empty(), "{args:?}: {}", text(&out.stderr));
    }
    for flag in ["--version", "-V", "version"] {
        let out = bare(&[flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        assert_eq!(text(&out.stdout).trim(), format!("re-search {}", env!("CARGO_PKG_VERSION")));
    }
}

#[test]
fn unknown_flag_without_value_is_reported_as_unknown() {
    let dir = TempDir::new("flags");
    Ledger::open_readwrite(&dir.0).unwrap().append(GOOD, "session.start", 1, &json!({ "prompt": "p" })).unwrap();
    let d = dir.0.to_str().unwrap();
    for args in [&["show", GOOD, "--data-dir", d, "--bogus"][..], &["sessions", "--data-dir", d, "--bogus"]] {
        let out = bare(args);
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(err.starts_with("re-search: unknown flag --bogus"), "{args:?}: {err}");
    }
    // A known flag without its value still says so.
    let out = bare(&["show", GOOD, "--data-dir"]);
    assert!(text(&out.stderr).starts_with("re-search: --data-dir needs a value"), "{}", text(&out.stderr));
}

#[test]
fn sessions_on_a_missing_data_dir_is_a_usage_error() {
    let dir = TempDir::new("missing");
    let missing = dir.0.join("nope");
    for cmd in ["sessions", "verify"] {
        let out = cli(&missing, &[cmd]);
        assert_eq!(out.status.code(), Some(2), "{cmd}");
        assert!(text(&out.stderr).contains("no ledger database found at"), "{cmd}: {}", text(&out.stderr));
    }
    assert!(!missing.exists());
}

#[test]
fn verify_all_reports_progress_on_stderr_only() {
    let clean = TempDir::new("progress-clean");
    {
        let ledger = Ledger::open_readwrite(&clean.0).unwrap();
        for i in 0..12 {
            ledger.append(&format!("s-{i:016x}"), "session.start", 1, &json!({ "prompt": "p" })).unwrap();
        }
    }
    let out = cli(&clean.0, &["verify"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    assert!(stdout.starts_with("verified ledger: 12 sessions"), "{stdout}");
    let err = text(&out.stderr);
    assert!(err.contains("verifying 12 sessions"), "{err}");
    assert!(err.contains("verify finished in"), "{err}");
}

#[test]
fn sessions_has_a_header_and_aligned_columns() {
    let dir = TempDir::new("header");
    let long = "verifier:s-836d7cc00c090723-vrf";
    {
        let ledger = Ledger::open_readwrite(&dir.0).unwrap();
        let t = 1_796_309_844_057i64;
        ledger.append_with_ts(GOOD, "session.start", 1, &json!({ "prompt": "short id" }), t).unwrap();
        ledger.append_with_ts(long, "model.text", 1, &json!({ "text": "x" }), t - 1000).unwrap();
    }
    let out = cli(&dir.0, &["sessions"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{stdout}");
    assert!(lines[0].starts_with("SESSION"), "{stdout}");
    for col in ["EVENTS", "UPDATED", "MODE", "TITLE"] {
        assert!(lines[0].contains(col), "{col}: {stdout}");
    }
    // The date column starts at the same offset in every row, long ids included.
    let at = |l: &str| l.find("2026-12-03").unwrap();
    assert_eq!(at(lines[1]), at(lines[2]), "{stdout}");
    assert_eq!(lines[0].find("UPDATED").unwrap(), at(lines[1]), "{stdout}");
    assert!(lines[2].starts_with(long), "{stdout}");
}
