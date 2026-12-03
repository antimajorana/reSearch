//! Read-only subcommands: closed stdout pipes (N8), fork timestamps (N9), argument and
//! exit-code consistency (N10), and the `sessions` columns (N11/F16).

use ledger::Ledger;
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("cli-output-{tag}-{}", std::process::id()));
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

fn cli(data: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_re-search"))
        .args(args)
        .args(["--data-dir", data.to_str().unwrap()])
        .output()
        .unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn closed_stdout_pipe_exits_quietly() {
    let dir = TempDir::new("pipe");
    let sid = "s-0a0a0a0a0a0a0a0a";
    let text = "x".repeat(300);
    let payloads: Vec<Value> = (0..1000).map(|i| json!({ "i": i, "text": text })).collect();
    let batch: Vec<_> = payloads.iter().map(|p| ("model.text", 1, p)).collect();
    Ledger::open_readwrite(&dir.0).unwrap().append_new_session(sid, &batch).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_re-search"))
        .args(["show", sid, "--data-dir", dir.0.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut first).unwrap();
    assert!(first.contains("model.text"), "{first}");
    // The reader is dropped here, like `| head -1`; about 250 KB remain to be written.
    let out = child.wait_with_output().unwrap();
    let err = stderr(&out);
    assert!(!err.contains("panicked"), "stderr: {err}");
    assert_eq!(out.status.code(), Some(0), "stderr: {err}");
}

#[test]
fn fork_keeps_the_parent_timestamps_of_copied_events() {
    let dir = TempDir::new("fork-ts");
    let parent = "s-1b1b1b1b1b1b1b1b";
    let t0 = 1_700_000_000_000i64;
    {
        let ledger = Ledger::open_readwrite(&dir.0).unwrap();
        for (i, dt) in [0i64, 5_000, 70_000, 90_000].into_iter().enumerate() {
            ledger.append_with_ts(parent, "model.text", 1, &json!({ "text": format!("step {i}") }), t0 + dt).unwrap();
        }
    }
    let out = cli(&dir.0, &["fork", parent, "--at-seq", "3"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    let child = receipt["new_session"].as_str().unwrap();

    let ledger = Ledger::open_readonly(&dir.0).unwrap().unwrap();
    let events = ledger.read_session(child).unwrap();
    let ts: Vec<i64> = events.iter().map(|e| e.ts_ms).collect();
    assert_eq!(&ts[..3], &[t0, t0 + 5_000, t0 + 70_000], "copied events keep their time");
    assert_eq!(events[3].kind, "session.fork");
    assert!(events[3].ts_ms > t0 + 90_000, "the fork event is stamped at fork time");
    assert_eq!(cli(&dir.0, &["verify", child]).status.code(), Some(0));

    let show = String::from_utf8(cli(&dir.0, &["show", child]).stdout).unwrap();
    let third = show.lines().nth(2).unwrap();
    assert!(third.contains("+  70.00s"), "{show}");
}

#[test]
fn argument_errors_are_consistent() {
    let dir = TempDir::new("args");
    let sid = "s-2c2c2c2c2c2c2c2c";
    Ledger::open_readwrite(&dir.0).unwrap().append(sid, "session.start", 1, &json!({ "prompt": "hi" })).unwrap();

    for args in [&["show", sid, "extra"][..], &["sessions", "extra"], &["verify", sid, "extra"]] {
        let out = cli(&dir.0, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(stderr(&out).contains("unexpected positional argument `extra`"), "{args:?}: {}", stderr(&out));
    }
    let unknown = "s-ffffffffffffffff";
    for args in [&["show", unknown][..], &["verify", unknown], &["diff", sid, unknown], &["fork", unknown, "--at-seq", "1"]] {
        assert_eq!(cli(&dir.0, args).status.code(), Some(2), "{args:?}");
    }
    let out = cli(&dir.0, &["bogus-cmd"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("unknown command `bogus-cmd`"), "{}", stderr(&out));
}

#[test]
fn sessions_lists_date_mode_and_title() {
    let dir = TempDir::new("list");
    let (research, solve, untitled) = ("s-3d3d3d3d3d3d3d3d", "s-4e4e4e4e4e4e4e4e", "s-5f5f5f5f5f5f5f5f");
    {
        let ledger = Ledger::open_readwrite(&dir.0).unwrap();
        let t = 1_796_309_844_057i64; // 2026-12-03 14:57:24 UTC
        ledger.append_with_ts(research, "session.start", 1, &json!({ "prompt": "Compute the Basel sum" }), t).unwrap();
        ledger.append_with_ts(solve, "solve.started", 1, &json!({}), t + 60_000).unwrap();
        ledger.append_with_ts(solve, "solve.setup", 1, &json!({ "statement": "Show that 1+1=2" }), t + 120_000).unwrap();
        ledger.append_with_ts(untitled, "model.text", 1, &json!({ "text": "x" }), t - 86_400_000).unwrap();
    }
    let deleted = "s-6a6a6a6a6a6a6a6a";
    {
        let ledger = Ledger::open_readwrite(&dir.0).unwrap();
        ledger.append_with_ts(deleted, "session.start", 1, &json!({ "prompt": "Gone" }), 1_796_309_844_057 + 600_000).unwrap();
    }
    let write_meta = |id: &str, meta: serde_json::Value| {
        let meta_dir = dir.0.join("sessions").join(id);
        std::fs::create_dir_all(&meta_dir).unwrap();
        std::fs::write(meta_dir.join("meta.json"), meta.to_string()).unwrap();
    };
    write_meta(research, json!({ "id": research, "title": "Basel problem" }));
    // A UI-created Solve session keeps the default title, so the setup statement names it.
    write_meta(solve, json!({ "id": solve, "title": "Research Session" }));
    // Deleted in the UI: its events stay in the ledger, but `sessions` hides it as the rail does.
    write_meta(deleted, json!({ "id": deleted, "title": "Gone", "deleted": true }));

    let out = cli(&dir.0, &["sessions"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().skip(1).collect();
    assert!(text.starts_with("SESSION"), "header row missing:
{text}");
    assert_eq!(lines.len(), 3, "{text}");
    assert!(!text.contains(deleted), "deleted session listed:
{text}");
    // Most recently updated first.
    assert!(lines[0].starts_with(solve), "{text}");
    for (line, want) in [
        (lines[0], ["     2  ", "2026-12-03 14:59 UTC", "solve", "Show that 1+1=2"]),
        (lines[1], ["     1  ", "2026-12-03 14:57 UTC", "research", "Basel problem"]),
        (lines[2], ["     1  ", "2026-12-02 14:57 UTC", "research", "-"]),
    ] {
        for w in want {
            assert!(line.contains(w), "`{w}` missing from `{line}`");
        }
    }
}
