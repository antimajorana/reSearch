//! One turn on the vendor-CLI route.
//!
//! Write the tool config, check and record the CLI version, record the start event, start
//! the CLI in a kill-on-close job object with the prompt on stdin, verify the handshake
//! before the model may act, map every output line to ledger events, and end with
//! `session.end` or `session.abort`. The tool config is deleted and the process tree is
//! killed on every exit path.

use crate::recorder::{EventSink, Recorder, ToolConfigGuard};
use crate::vendor::{CoreLaunch, VendorCli};
use crate::PROVENANCE;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tools::ToolDef;
use worker::sandbox::JobObjectSandbox;

#[cfg(windows)]
type JobProc = worker::win::JobChild;
#[cfg(not(windows))]
type JobProc = worker::sandbox::StubJobChild;

/// Lets another thread stop a running turn: sets the flag and kills the CLI's process tree.
#[derive(Clone, Default)]
pub struct StopHandle(Arc<StopInner>);

#[derive(Default)]
struct StopInner {
    stopped: AtomicBool,
    proc: Mutex<Option<Arc<Mutex<JobProc>>>>,
    /// Set by [`StopHandle::stop_at_cap`]: the host stopped the turn at a budget cap, not the
    /// user. A user [`StopHandle::stop`] clears it, so a user stop always wins.
    cap_reason: Mutex<Option<String>>,
}

impl StopHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Request a stop (the user, or shutdown); kills the CLI tree now if it is running.
    pub fn stop(&self) {
        {
            let mut cap = self.0.cap_reason.lock().unwrap_or_else(|e| e.into_inner());
            *cap = None;
            self.0.stopped.store(true, Ordering::Release);
        }
        self.kill_attached();
    }

    /// Stop the turn because the host reached a model-call cap (`reason` is recorded in
    /// `session.abort` instead of "stopped by the user"). No-op when already stopped.
    pub fn stop_at_cap(&self, reason: &str) {
        {
            let mut cap = self.0.cap_reason.lock().unwrap_or_else(|e| e.into_inner());
            if self.is_stopped() {
                return;
            }
            *cap = Some(reason.to_string());
            self.0.stopped.store(true, Ordering::Release);
        }
        self.kill_attached();
    }

    /// The cap reason of a [`StopHandle::stop_at_cap`] stop that no user stop overrode.
    pub fn cap_reason(&self) -> Option<String> {
        self.0.cap_reason.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Re-arm a handle stopped only by [`StopHandle::stop_at_cap`], so post-turn work (review,
    /// repair, pause) still runs and a later user stop still reaches it; returns the cap reason.
    /// A user stop is never undone (`None`).
    pub fn clear_cap_stop(&self) -> Option<String> {
        let mut cap = self.0.cap_reason.lock().unwrap_or_else(|e| e.into_inner());
        let reason = cap.take()?;
        self.0.stopped.store(false, Ordering::Release);
        Some(reason)
    }

    fn kill_attached(&self) {
        let proc = self.0.proc.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(p) = proc {
            p.lock().unwrap_or_else(|e| e.into_inner()).kill_tree();
        }
    }

    /// `session.abort` payload for a stopped turn: the cap reason, or a user stop.
    fn abort_payload(&self) -> Value {
        match self.cap_reason() {
            Some(reason) => json!({ "reason": reason, "cap_stop": true }),
            None => json!({ "reason": "stopped by the user", "stopped": true }),
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.0.stopped.load(Ordering::Acquire)
    }

    fn attach(&self, proc: Arc<Mutex<JobProc>>) {
        *self.0.proc.lock().unwrap_or_else(|e| e.into_inner()) = Some(proc);
    }

    fn detach(&self) {
        *self.0.proc.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Kills the tree and forgets it, whichever way the turn ends.
struct ProcGuard {
    proc: Arc<Mutex<JobProc>>,
    stop: StopHandle,
}

impl Drop for ProcGuard {
    fn drop(&mut self) {
        self.stop.detach();
        self.proc.lock().unwrap_or_else(|e| e.into_inner()).kill_tree();
    }
}

/// What one turn needs.
pub struct TurnSpec<'a> {
    pub session: &'a str,
    /// The vendor CLI executable.
    pub exe: &'a Path,
    /// Working directory of the CLI (an empty per-session folder).
    pub work_dir: &'a Path,
    /// Where the per-turn tool config is written; deleted when the turn ends.
    pub tool_config: &'a Path,
    pub core: &'a CoreLaunch,
    pub model: &'a str,
    pub reasoning_effort: Option<&'a str>,
    /// Written to the CLI's stdin (framed by [`VendorCli::stdin_payload`]), then stdin is
    /// closed. Never put in argv.
    pub prompt: &'a str,
    /// The tools `core.exe` serves (see [`crate::core_tools::core_tool_set`]).
    pub tool_defs: &'a [ToolDef],
    pub policy_version: &'a str,
    /// `session.start` for a session's first turn, `session.resume` afterwards.
    pub start_kind: &'a str,
    /// Extra fields for the start event (for example `prompt`, history replay counts).
    pub start_fields: Value,
    /// Pass the CLI's stderr through (console) or discard it (desktop).
    pub inherit_stderr: bool,
    /// The person opted in to non-subscription credentials
    /// ([`crate::env_auth::opted_in`]); otherwise a handshake that reports one aborts.
    pub allow_env_auth: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEnd {
    /// The CLI exited on its own after the line stream ended.
    Completed { exit_code: Option<i32>, init_verified: bool },
    /// The supervisor aborted the turn (handshake mismatch, model activity before it).
    Aborted(String),
    /// Stopped through a [`StopHandle`].
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnReport {
    pub end: TurnEnd,
    /// The last `model.text`, or the CLI's final result text when there was none.
    pub final_text: String,
}

fn spawn_err(e: std::io::Error) -> String {
    format!("could not start the CLI: {e}")
}

/// Run one turn. Errors are returned for failures before the start event and for ledger
/// failures; everything after the start event (including a failure to write the tool
/// configuration or to start the CLI) ends in `session.end` or `session.abort` unless the
/// ledger itself fails. A stop that arrives before the start event ends the
/// turn as [`TurnEnd::Stopped`] with nothing recorded and nothing started.
pub fn run_turn(
    vendor: &dyn VendorCli,
    rec: &Recorder,
    sink: &mut dyn EventSink,
    spec: &TurnSpec<'_>,
    stop: &StopHandle,
) -> Result<TurnReport, String> {
    if stop.is_stopped() {
        // Pre-admission cancellation: nothing was recorded or started.
        return Ok(TurnReport { end: TurnEnd::Stopped, final_text: String::new() });
    }
    if spec.model.trim().is_empty() {
        return Err("model name is empty".to_string());
    }
    if spec.prompt.trim().is_empty() {
        return Err("prompt must not be empty".to_string());
    }
    // Bounded (see `ClaudeCode::version`), so a stop during it takes effect right after.
    let version = vendor.version(spec.exe)?;
    if stop.is_stopped() {
        // Nothing was recorded or started yet.
        return Ok(TurnReport { end: TurnEnd::Stopped, final_text: String::new() });
    }

    let expected: Vec<String> = spec.tool_defs.iter().map(|d| vendor.tool_name(&d.id)).collect();
    let args = vendor.args_with_effort(spec.model, spec.tool_config, spec.reasoning_effort);
    let mut start = json!({
        "route": vendor.route(),
        "provenance": PROVENANCE,
        "cli_version": version.raw,
        "cli_version_detected": version.detected,
        "tested_cli_version": version.tested,
        "cli_version_matches_tested": version.matches_tested(),
        "cli_flags": args,
        "prompt_via": vendor.prompt_via(),
        "caller": vendor.caller(spec.session),
        "core_exe": spec.core.exe.to_string_lossy(),
        "model_requested": spec.model,
        "policy_version": spec.policy_version,
        "expected_tools": expected,
        "tool_defs": spec.tool_defs.iter().map(|d| json!({
            "id": d.id, "effect": d.effect.as_str(), "approval_scope": d.approval_scope.as_str(), "def_hash": d.def_hash(),
        })).collect::<Vec<_>>(),
    });
    if let (Some(map), Some(extra)) = (start.as_object_mut(), spec.start_fields.as_object()) {
        for (k, v) in extra {
            map.insert(k.clone(), v.clone());
        }
    }
    // The start event's `raw_blob` is the exact text written to the CLI's stdin.
    start["stdin_prompt_chars"] = json!(spec.prompt.chars().count());
    let stdin_bytes = vendor.stdin_payload(spec.prompt);
    let prompt_blob = rec.ledger.put_blob(&stdin_bytes).map_err(|e| e.to_string())?;
    rec.emit_into(sink, spec.start_kind, start, Some(&prompt_blob))?;
    if !version.matches_tested() {
        let warn = json!({ "source": "version-flag", "detected": version.detected, "raw": version.raw, "tested": version.tested });
        rec.emit_into(sink, "cli.version_warning", warn, None)?;
    }
    if stop.is_stopped() {
        rec.emit_into(sink, "session.abort", stop.abort_payload(), None)?;
        return Ok(TurnReport { end: TurnEnd::Stopped, final_text: String::new() });
    }

    // Write the per-turn tool config (carrying `CORE_SESSION_TOKEN`) only right before
    // spawning the CLI, after `version()` and stop checks have passed. Declared before
    // `ProcGuard` so the process tree is killed before the config file is deleted on drop.
    // A failure from here on happens after the start event: record `session.abort` so the
    // ledger never keeps a start without an end (fail closed), then report the abort.
    let abort = |sink: &mut dyn EventSink, reason: String| -> Result<TurnReport, String> {
        rec.emit_into(sink, "session.abort", json!({ "reason": reason }), None)?;
        Ok(TurnReport { end: TurnEnd::Aborted(reason), final_text: String::new() })
    };
    let _config_guard = ToolConfigGuard::new(spec.tool_config);
    if let Err(e) = vendor.write_tool_config(spec.tool_config, spec.core) {
        return abort(sink, format!("could not write the CLI's tool configuration: {e}"));
    }

    let mut command = Command::new(spec.exe);
    command
        .args(&args)
        .current_dir(spec.work_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if spec.inherit_stderr { Stdio::inherit() } else { Stdio::null() });
    vendor.prepare(&mut command);
    // Job object: if the supervisor dies, aborts or is stopped, the CLI and everything it
    // started (core.exe, the worker) die with it.
    let mut proc = match JobObjectSandbox.spawn_command(command) {
        Ok(p) => p,
        Err(e) => return abort(sink, spawn_err(e)),
    };
    let stdin = proc.child().stdin.take();
    let stdout = proc.child().stdout.take();
    let proc = Arc::new(Mutex::new(proc));
    stop.attach(Arc::clone(&proc));
    let guard = ProcGuard { proc: Arc::clone(&proc), stop: stop.clone() };
    if stop.is_stopped() {
        guard.proc.lock().unwrap_or_else(|e| e.into_inner()).kill_tree();
    }
    let Some(stdout) = stdout else {
        drop(guard);
        return abort(sink, "the CLI has no stdout pipe".to_string());
    };

    // The prompt goes on stdin (not visible in the process list, no argv length limit).
    // A separate thread, so a CLI that does not read stdin cannot block the line loop.
    let writer = stdin.map(|mut pipe| {
        std::thread::spawn(move || {
            let _ = pipe.write_all(&stdin_bytes).and_then(|_| pipe.flush());
            // Dropping `pipe` closes stdin: end of prompt.
        })
    });

    let mut reader = BufReader::new(stdout);
    let mut child = LiveTurnProcess { guard: Some(guard), writer };
    drive_turn_stream(
        vendor,
        rec,
        sink,
        &version,
        &expected,
        spec.allow_env_auth,
        stop,
        &mut reader,
        &mut child,
    )
}

trait TurnProcess {
    fn kill(&mut self);
    fn wait(&mut self) -> Result<Option<i32>, String>;
}

struct LiveTurnProcess {
    guard: Option<ProcGuard>,
    writer: Option<std::thread::JoinHandle<()>>,
}

impl TurnProcess for LiveTurnProcess {
    fn kill(&mut self) {
        drop(self.guard.take());
        join(self.writer.take());
    }

    fn wait(&mut self) -> Result<Option<i32>, String> {
        let status = loop {
            let polled = self
                .guard
                .as_ref()
                .expect("proc guard active")
                .proc
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .child()
                .try_wait()
                .map_err(|e| e.to_string())?;
            match polled {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(25)),
            }
        };
        self.kill(); // nothing the CLI started may outlive the turn
        Ok(status.code())
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_turn_stream<R: BufRead>(
    vendor: &dyn VendorCli,
    rec: &Recorder,
    sink: &mut dyn EventSink,
    version: &crate::vendor::VersionInfo,
    expected: &[String],
    allow_env_auth: bool,
    stop: &StopHandle,
    reader: &mut R,
    proc: &mut dyn TurnProcess,
) -> Result<TurnReport, String> {
    let mut init_ok = false;
    let mut result_received = false;
    let mut abort: Option<String> = None;
    let (mut last_text, mut result_text) = (String::new(), String::new());
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                // A killed tree (stop) closes the pipe; anything else is a gap in the record.
                if !stop.is_stopped() {
                    abort = Some(format!("could not read the CLI's output: {e}"));
                }
                break;
            }
        }
        while matches!(bytes.last(), Some(b'\n' | b'\r')) {
            bytes.pop();
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        // The exact bytes the CLI printed are kept, decodable or not.
        let raw = rec.ledger.put_blob(&bytes).map_err(|e| e.to_string())?;
        let Ok(line) = std::str::from_utf8(&bytes) else {
            rec.emit_into(sink, "cli.unparsed", json!({ "reason": "not valid UTF-8", "bytes": bytes.len() }), Some(&raw))?;
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            rec.emit_into(sink, "cli.unparsed", json!({}), Some(&raw))?;
            continue;
        };
        if vendor.is_handshake(&value) {
            if let Some(init_ver) = vendor.handshake_version(&value) {
                if init_ver != version.tested && init_ver != version.detected {
                    let warn = json!({ "source": "system-init", "detected": init_ver, "tested": version.tested });
                    rec.emit_into(sink, "cli.version_warning", warn, Some(&raw))?;
                }
            }
            match vendor.check_handshake(&value, expected).and_then(|()| vendor.check_auth(&value, allow_env_auth)) {
                Ok(()) => init_ok = true,
                Err(e) => abort = Some(e),
            }
        } else if !init_ok && vendor.is_model_activity(&value) {
            let kind = value["type"].as_str().or_else(|| value["event"].as_str()).unwrap_or("");
            abort = Some(format!("`{kind}` event before a verified init handshake"));
        }
        // The offending line itself is still recorded (it is what the CLI printed).
        let mapped = vendor.map_line(&value);
        // Some incremental tool updates deliberately produce no UI event. Keep
        // their exact bytes reachable through the audit chain and backups too.
        if mapped.is_empty() {
            rec.emit_into(sink, "cli.frame", json!({"bytes":bytes.len()}), Some(&raw))?;
        }
        for (kind, data) in mapped {
            match kind.as_str() {
                "model.text" => last_text = data["text"].as_str().unwrap_or("").to_string(),
                "cli.core_tool_unavailable" if abort.is_none() => {
                    let tool = data["tool"].as_str().unwrap_or("?");
                    abort = Some(format!(
                        "Antigravity did not load core tool `{tool}`; this Solve run cannot record steps"
                    ));
                }
                "vendor.builtin_tool" if abort.is_none() => {
                    let state_upper = data["state"].as_str().unwrap_or("").to_ascii_uppercase();
                    if data["denied_or_failed"].as_bool() == Some(false)
                        && matches!(state_upper.as_str(), "DONE" | "COMPLETED")
                    {
                        let tool = data["tool_name"].as_str().unwrap_or("?");
                        abort = Some(format!(
                            "Vendor built-in tool `{tool}` executed unexpectedly during a confined turn"
                        ));
                    }
                }
                "cli.result" => {
                    result_received = true;
                    result_text = data["result"].as_str().unwrap_or("").to_string();
                    if data["is_error"].as_bool() == Some(true) && abort.is_none() {
                        let raw_err = data["error"]
                            .as_str()
                            .filter(|e| !e.trim().is_empty())
                            .or_else(|| data["result"].as_str().filter(|r| !r.trim().is_empty()));
                        abort = Some(format_cli_result_error(vendor.route(), raw_err));
                    }
                }
                _ => {}
            }
            rec.emit_into(sink, &kind, data, Some(&raw))?;
        }
        if abort.is_some() {
            break;
        }
    }
    let final_text = if last_text.is_empty() { result_text } else { last_text };

    if let Some(reason) = abort {
        proc.kill();
        rec.emit_into(sink, "session.abort", json!({ "reason": reason }), None)?;
        return Ok(TurnReport { end: TurnEnd::Aborted(reason), final_text });
    }
    if stop.is_stopped() {
        proc.kill();
        rec.emit_into(sink, "session.abort", stop.abort_payload(), None)?;
        return Ok(TurnReport { end: TurnEnd::Stopped, final_text });
    }
    let exit_code = proc.wait()?;
    if stop.is_stopped() && (exit_code != Some(0) || !init_ok || !result_received) {
        rec.emit_into(sink, "session.abort", stop.abort_payload(), None)?;
        return Ok(TurnReport { end: TurnEnd::Stopped, final_text });
    }
    let incomplete = match (init_ok, exit_code, result_received) {
        (false, _, _) => Some("CLI exited without a verified init handshake".to_string()),
        (true, Some(0), false) => Some("CLI exited without a terminal result".to_string()),
        (true, Some(0), true) => None,
        (true, Some(code), _) => Some(format!("CLI exited with code {code}")),
        (true, None, _) => Some("CLI exited without an exit code".to_string()),
    };
    if let Some(reason) = incomplete {
        rec.emit_into(sink, "session.abort", json!({ "reason": reason, "cli_exit_code": exit_code }), None)?;
        return Ok(TurnReport { end: TurnEnd::Aborted(reason), final_text });
    }
    rec.emit_into(sink, "session.end", json!({ "cli_exit_code": exit_code, "init_verified": true }), None)?;
    Ok(TurnReport { end: TurnEnd::Completed { exit_code, init_verified: true }, final_text })
}

fn format_cli_result_error(route: &str, raw: Option<&str>) -> String {
    let Some(msg) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "CLI reported a failed turn".to_string();
    };
    let clipped: String = msg.chars().take(500).collect();
    let lower = clipped.to_ascii_lowercase();
    let is_auth = lower.contains("failed to authenticate")
        || lower.contains("oauth")
        || lower.contains("not logged in")
        || lower.contains("/login")
        || lower.contains("authentication required")
        || lower.contains("you are not logged into");
    if is_auth && route == "claude-code-cli" {
        return format!("Claude Code: sign-in expired — run `claude` in a terminal to sign in again ({clipped})");
    }
    if is_auth && route == "antigravity" {
        return format!("Antigravity CLI: sign-in required — run `agy` in a terminal to sign in again ({clipped})");
    }
    clipped
}

fn join(writer: Option<std::thread::JoinHandle<()>>) {
    if let Some(w) = writer {
        let _ = w.join();
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
