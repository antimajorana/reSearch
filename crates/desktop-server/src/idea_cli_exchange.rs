//! Plain prompt-in, JSON-block-out Explore exchange transport over subscription CLIs
//! (`claude-cli`, `antigravity`; package X18 Checkpoint 1).
//!
//! Governance: `explore.md` 5.1, 6 (Rules P2, P3, C7), 9 (row X18), 10; `00-overview.md` 2.2, 3.1.
//!
//! Bridges `agent::exchange::run_exchange` to unmodified vendor CLIs without registering any
//! MCP tools. Extracted JSON objects are returned as a single `ContentBlock::ToolUse` for the
//! exchange's recorder so the exact same Rust validators, `<= 2` repair rounds, F9 budget checks
//! (Rule P3), and `idea.exchange` provenance audit events run identically to API routes.

#[path = "idea_cli_exchange_parse.rs"]
mod parse;

pub use parse::{
    check_claude_exchange_init, exchange_agy_args, exchange_agy_settings, exchange_claude_args,
    extract_json_object,
};

use crate::cli_turn_setup::{pick_model_for_turn, CliRouteKind};
use crate::state::DesktopState;
use agent::{
    ContentBlock, ModelRequest, ModelResponse, PreparedRequest, StopReason, StreamObserver,
    Transport, TransportError, TransportErrorKind, TransportInfo,
};
use cli_route::antigravity::{
    check_env_auth as agy_check_env_auth, user_event as agy_user_event, Antigravity,
    ALLOW_ENV_AUTH_VAR as AGY_ALLOW_ENV_AUTH_VAR,
};
use cli_route::claude::ClaudeCode;
use cli_route::codex::{
    check_env_auth as codex_check_env_auth, CodexCli,
    ALLOW_CODEX_ENV_AUTH_VAR as CODEX_ALLOW_ENV_AUTH_VAR,
};
use cli_route::env_auth::{
    check as claude_check_env_auth, flag_set, opted_in as claude_opted_in,
    ALLOW_ENV_AUTH_VAR as CLAUDE_ALLOW_ENV_AUTH_VAR,
};
use cli_route::vendor::VendorCli;
use parse::{render_plain_exchange_prompt, ExchangeStreamState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tools::canon::random_hex;

/// Default wall-clock ceiling for a single CLI exchange attempt.
const EXCHANGE_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(600);
/// Poll interval for checking cooperative cancellation while waiting for CLI output.
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// Upper bound on captured raw stdout bytes per attempt to prevent unbounded memory growth.
const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PreparedEnvelope {
    route: String,
    provenance: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    env_auth_vars_allowed: Vec<String>,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<String>,
    recorder: String,
    prompt: String,
}

/// Thread-safe [`Transport`] executing Explore structured exchanges over a subscription CLI
/// (`claude-cli` or `antigravity`). Safe for concurrent parallel passage readers (each attempt
/// gets its own isolated working directory cleaned up on drop).
pub struct CliExchangeTransport {
    kind: CliRouteKind,
    exe: PathBuf,
    work_root: PathBuf,
    allow_env_auth: bool,
    env_auth_vars_allowed: Vec<String>,
    version_cache: Mutex<Option<String>>,
    timeout: Duration,
}

impl CliExchangeTransport {
    pub fn new(
        kind: CliRouteKind,
        exe: PathBuf,
        work_root: PathBuf,
        allow_env_auth: bool,
    ) -> Self {
        Self {
            kind,
            exe,
            work_root,
            allow_env_auth,
            env_auth_vars_allowed: Vec::new(),
            version_cache: Mutex::new(None),
            timeout: EXCHANGE_ATTEMPT_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn with_provenance(
        mut self,
        env_auth_vars_allowed: Vec<String>,
        cached_version: Option<String>,
    ) -> Self {
        self.env_auth_vars_allowed = env_auth_vars_allowed;
        *self.version_cache.get_mut().unwrap_or_else(|e| e.into_inner()) = cached_version;
        self
    }

    fn route_label(&self) -> &'static str {
        self.kind.ledger_route()
    }

    fn resolve_version(&self, agy_vendor: &Antigravity) -> Result<String, TransportError> {
        let mut guard = self.version_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = guard.as_ref() {
            return Ok(v.clone());
        }
        let v = match self.kind {
            CliRouteKind::Claude => ClaudeCode.version(&self.exe),
            CliRouteKind::Antigravity => agy_vendor.version(&self.exe),
            CliRouteKind::Codex => CodexCli.version(&self.exe),
        }
        .map_err(|e| net_err(e, None))?
        .raw;
        *guard = Some(v.clone());
        Ok(v)
    }
}

/// Validate consent, billing safety, executable path, and model slug, then construct a
/// [`CliExchangeTransport`] for Explore exchanges on `kind`.
pub fn build_cli_exchange_transport(
    state: &DesktopState,
    session_id: &str,
    kind: CliRouteKind,
    req: Option<&Value>,
) -> Result<(Box<dyn Transport>, String), (u16, String)> {
    let env_lookup = |n: &str| state.env_var(n);
    // Opt-in env-auth bypass flags come strictly from the real process environment (matching cli_turn.rs).
    let auth_env = |n: &str| {
        if n == CLAUDE_ALLOW_ENV_AUTH_VAR || n == AGY_ALLOW_ENV_AUTH_VAR || n == CODEX_ALLOW_ENV_AUTH_VAR {
            std::env::var_os(n)
        } else {
            std::env::var_os(n).or_else(|| state.env_var(n))
        }
    };
    let (exe, allow_env_auth, allowed_vars, cached_version) = match kind {
        CliRouteKind::Claude => {
            let vars = claude_check_env_auth(ClaudeCode.env_auth_vars(), &auth_env).map_err(|e| (400, e))?;
            let exe = ClaudeCode.locate(state.cfg.claude_exe.as_deref(), &env_lookup).map_err(|e| (400, e))?;
            (exe, claude_opted_in(&auth_env), vars.into_iter().map(str::to_string).collect(), state.claude_version.get().cloned())
        }
        CliRouteKind::Antigravity => {
            let vars = agy_check_env_auth(&auth_env).map_err(|e| (400, e))?;
            let exe = Antigravity::new().locate(state.cfg.agy_exe.as_deref(), &env_lookup).map_err(|e| (400, e))?;
            (exe, flag_set(AGY_ALLOW_ENV_AUTH_VAR, &auth_env), vars.into_iter().map(str::to_string).collect(), state.agy_version.get().cloned())
        }
        CliRouteKind::Codex => {
            let vars = codex_check_env_auth(&auth_env).map_err(|e| (400, e))?;
            let exe = CodexCli.locate(state.cfg.codex_exe.as_deref(), &env_lookup).map_err(|e| (400, e))?;
            (exe, flag_set(CODEX_ALLOW_ENV_AUTH_VAR, &auth_env), vars.into_iter().map(str::to_string).collect(), state.codex_version.get().cloned())
        }
    };

    let meta = state.load_meta(session_id);
    let ui = state.load_ui_settings();
    let empty_req = json!({});
    let eff = req
        .and_then(|r| r.get("reasoning_effort"))
        .and_then(Value::as_str)
        .or_else(|| meta.as_ref().and_then(|m| m.reasoning_effort.as_deref()));
    let model = pick_model_for_turn(Some(state), req.unwrap_or(&empty_req), meta.as_ref(), &ui, kind, eff)
        .map_err(|e| (400, e))?;

    let sdir = state.session_dir(session_id).map_err(|e| (400, e))?;
    let work_root = sdir.join(match kind {
        CliRouteKind::Claude => "work",
        CliRouteKind::Antigravity => "agy",
        CliRouteKind::Codex => "codex",
    });
    std::fs::create_dir_all(&work_root)
        .map_err(|e| (500, format!("could not create {}: {e}", work_root.display())))?;

    let transport = CliExchangeTransport::new(kind, exe, work_root, allow_env_auth)
        .with_provenance(allowed_vars, cached_version);
    Ok((Box::new(transport), model))
}

struct AttemptDirGuard(PathBuf);
impl Drop for AttemptDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
struct ExchangeChild(worker::win::JobChild);
#[cfg(unix)]
struct ExchangeChild(worker::unix::UnixChild);
#[cfg(not(any(windows, unix)))]
struct ExchangeChild(std::process::Child);

impl ExchangeChild {
    #[cfg(any(windows, unix))]
    fn spawn(cmd: Command) -> std::io::Result<Self> { worker::sandbox::JobObjectSandbox.spawn_command(cmd).map(Self) }
    #[cfg(not(any(windows, unix)))]
    fn spawn(mut cmd: Command) -> std::io::Result<Self> { cmd.spawn().map(Self) }

    #[cfg(any(windows, unix))]
    fn child(&mut self) -> &mut std::process::Child { self.0.child() }
    #[cfg(not(any(windows, unix)))]
    fn child(&mut self) -> &mut std::process::Child { &mut self.0 }

    #[cfg(any(windows, unix))]
    fn kill_tree(&mut self) { self.0.kill_tree(); }
    #[cfg(not(any(windows, unix)))]
    fn kill_tree(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}

impl Drop for ExchangeChild {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

fn cfg_err(message: impl Into<String>) -> TransportError {
    TransportError {
        kind: TransportErrorKind::Config,
        status: None,
        message: message.into(),
        raw_body: None,
    }
}

fn net_err(message: impl Into<String>, raw_body: Option<Vec<u8>>) -> TransportError {
    TransportError {
        kind: TransportErrorKind::Network,
        status: None,
        message: message.into(),
        raw_body,
    }
}

fn cleanup_child(
    child: &mut ExchangeChild,
    writer: Option<std::thread::JoinHandle<()>>,
    reader: std::thread::JoinHandle<()>,
    wait_io: bool,
) {
    child.kill_tree();
    if wait_io {
        if let Some(w) = writer {
            let _ = w.join();
        }
        let _ = reader.join();
    }
}

impl Transport for CliExchangeTransport {
    fn info(&self) -> TransportInfo {
        let provider = self.route_label();
        TransportInfo {
            provider,
            endpoint: format!("cli://{provider}"),
            api_key_env: "none".into(),
        }
    }

    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        let (recorder, prompt) = render_plain_exchange_prompt(req)?;
        let envelope = PreparedEnvelope {
            route: self.route_label().to_string(),
            provenance: cli_route::PROVENANCE.to_string(),
            env_auth_vars_allowed: self.env_auth_vars_allowed.clone(),
            model: req.model.clone(),
            reasoning_effort: req.reasoning_effort.clone(),
            recorder,
            prompt,
        };
        let body = serde_json::to_vec(&envelope)
            .map_err(|e| cfg_err(format!("failed to encode CLI exchange envelope: {e}")))?;
        Ok(PreparedRequest { body })
    }

    fn send_prepared(&self, prepared: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        let mut noop = agent::NoopStreamObserver;
        self.send_prepared_streaming(prepared, &mut noop)
    }

    fn send_prepared_streaming(
        &self,
        prepared: &PreparedRequest,
        observer: &mut dyn StreamObserver,
    ) -> Result<ModelResponse, TransportError> {
        if observer.is_cancelled() {
            return Err(TransportError::cancelled());
        }
        let env: PreparedEnvelope = serde_json::from_slice(&prepared.body)
            .map_err(|e| cfg_err(format!("invalid prepared CLI exchange envelope: {e}")))?;

        let agy_vendor = Antigravity::new();
        let version = self.resolve_version(&agy_vendor)?;
        if observer.is_cancelled() {
            return Err(TransportError::cancelled());
        }

        let attempt_dir = self.work_root.join(format!("ex-{}", random_hex(6)));
        std::fs::create_dir_all(&attempt_dir)
            .map_err(|e| cfg_err(format!("could not create {}: {e}", attempt_dir.display())))?;
        let _dir_guard = AttemptDirGuard(attempt_dir.clone());

        let (args, stdin_bytes) = match self.kind {
            CliRouteKind::Claude => {
                let mcp_path = attempt_dir.join("mcp.json");
                write_empty_mcp_config(&mcp_path).map_err(|e| cfg_err(format!("could not write empty exchange mcp.json: {e}")))?;
                (exchange_claude_args(&env.model, &mcp_path, env.reasoning_effort.as_deref()), env.prompt.as_bytes().to_vec())
            }
            CliRouteKind::Antigravity => (exchange_agy_args(&env.model, env.reasoning_effort.as_deref()), agy_user_event(&env.prompt)),
            CliRouteKind::Codex => {
                let mcp_path = attempt_dir.join("codex-mcp.toml");
                crate::codex_cli::write_empty_codex_mcp_toml(&mcp_path).map_err(|e| cfg_err(format!("could not write empty codex-mcp.toml: {e}")))?;
                (crate::codex_cli::exchange_codex_args(&env.model, &mcp_path, env.reasoning_effort.as_deref()), env.prompt.as_bytes().to_vec())
            }
        };

        let mut cmd = Command::new(&self.exe);
        cmd.args(&args)
            .current_dir(&attempt_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        match self.kind {
            CliRouteKind::Claude => ClaudeCode.prepare(&mut cmd),
            CliRouteKind::Codex => CodexCli.prepare(&mut cmd),
            CliRouteKind::Antigravity => {}
        }

        let mut child = ExchangeChild::spawn(cmd)
            .map_err(|e| net_err(format!("could not start {}: {e}", self.kind.cli_name()), None))?;
        let stdin = child.child().stdin.take();
        let stdout = child
            .child()
            .stdout
            .take()
            .ok_or_else(|| net_err("CLI process has no stdout pipe", None))?;

        let writer = stdin.map(|mut pipe| {
            std::thread::spawn(move || {
                let _ = pipe.write_all(&stdin_bytes).and_then(|_| pipe.flush());
            })
        });

        let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
        let reader_thread = std::thread::spawn(move || {
            // Bound total bytes read from stdout (even on a single huge line without `\n`).
            let mut reader = BufReader::new(stdout.take((MAX_CAPTURE_BYTES + 1) as u64));
            let mut total = 0usize;
            loop {
                let mut line = Vec::new();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) => break,
                    Ok(n) => {
                        total = total.saturating_add(n);
                        if total > MAX_CAPTURE_BYTES {
                            let _ = tx.send(Err("CLI stdout exceeded 4 MiB safety ceiling".into()));
                            break;
                        }
                        if tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(format!("error reading CLI stdout: {e}")));
                        break;
                    }
                }
            }
        });

        let deadline = Instant::now() + self.timeout;
        let mut stream = ExchangeStreamState::new(&env.model);

        loop {
            if observer.is_cancelled() {
                drop(rx);
                cleanup_child(&mut child, writer, reader_thread, false);
                return Err(TransportError::cancelled());
            }
            if Instant::now() >= deadline {
                drop(rx);
                cleanup_child(&mut child, writer, reader_thread, false);
                return Err(net_err(
                    format!(
                        "{} exchange timed out after {} s",
                        self.kind.cli_name(),
                        self.timeout.as_secs()
                    ),
                    Some(build_raw_audit(
                        self.kind,
                        &version,
                        &self.env_auth_vars_allowed,
                        &stream,
                    )),
                ));
            }
            let raw_bytes = match rx.recv_timeout(CANCEL_POLL) {
                Ok(Ok(b)) => b,
                Ok(Err(e)) => {
                    stream.abort = Some(e);
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let trimmed = String::from_utf8_lossy(&raw_bytes)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            if trimmed.trim().is_empty() {
                continue;
            }
            stream.feed_line(self.kind, &agy_vendor, self.allow_env_auth, trimmed);
            if stream.abort.is_some() || stream.unexpected_tool.is_some() {
                break;
            }
        }
        drop(rx);

        let raw_body = build_raw_audit(self.kind, &version, &self.env_auth_vars_allowed, &stream);
        if let Some(reason) = stream.abort {
            cleanup_child(&mut child, writer, reader_thread, false);
            return Err(net_err(reason, Some(raw_body)));
        }

        // Rule P2 immediate containment: kill the CLI right away if it emitted an unauthorized
        // tool call mid-stream, and surface it so `run_exchange` records `UnexpectedToolCall`.
        if let Some((id, name, input)) = stream.unexpected_tool.take() {
            cleanup_child(&mut child, writer, reader_thread, false);
            return Ok(ModelResponse {
                raw_body,
                id: None,
                model: stream.observed_model,
                stop_reason: StopReason::ToolUse,
                content: vec![ContentBlock::ToolUse { id, name, input }],
                usage: stream.usage,
            });
        }

        let exit_code = loop {
            if observer.is_cancelled() {
                cleanup_child(&mut child, writer, reader_thread, false);
                return Err(TransportError::cancelled());
            }
            match child.child().try_wait() {
                Ok(Some(st)) => break st.code(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(None) => {
                    cleanup_child(&mut child, writer, reader_thread, false);
                    return Err(net_err("CLI process did not exit after stream closed", Some(raw_body)));
                }
                Err(e) => {
                    cleanup_child(&mut child, writer, reader_thread, false);
                    return Err(net_err(e.to_string(), Some(raw_body)));
                }
            }
        };
        cleanup_child(&mut child, writer, reader_thread, true);

        if !stream.init_ok {
            return Err(net_err(
                format!("{} exited without a verified init handshake", self.kind.cli_name()),
                Some(raw_body),
            ));
        }
        if !stream.result_received {
            return Err(net_err(
                format!("{} exited without a terminal result event", self.kind.cli_name()),
                Some(raw_body),
            ));
        }
        if exit_code != Some(0) {
            return Err(net_err(
                format!("{} exited with code {exit_code:?}", self.kind.cli_name()),
                Some(raw_body),
            ));
        }

        // Rule P2: catch any unresolved Antigravity built-in tool step that never reported denial.
        if let Some((id, name, input)) = stream.take_unexpected_tool() {
            return Ok(ModelResponse {
                raw_body,
                id: None,
                model: stream.observed_model,
                stop_reason: StopReason::ToolUse,
                content: vec![ContentBlock::ToolUse { id, name, input }],
                usage: stream.usage,
            });
        }

        let final_text = stream.final_text();
        let (stop_reason, content) = match extract_json_object(&final_text) {
            Ok(obj) => (
                StopReason::ToolUse,
                vec![ContentBlock::ToolUse {
                    id: format!("cli-json-{}", random_hex(4)),
                    name: env.recorder,
                    input: obj,
                }],
            ),
            Err(parse_err) => (
                // This is a repairable protocol error, never a public Sharpen note.
                StopReason::Other("cli_json_extraction_failed".into()),
                vec![ContentBlock::Text {
                    text: format!("{final_text}\n\n[CLI JSON extraction fault: {parse_err}]"),
                }],
            ),
        };

        Ok(ModelResponse {
            raw_body,
            id: None,
            model: stream.observed_model,
            stop_reason,
            content,
            usage: stream.usage,
        })
    }
}

fn build_raw_audit(
    kind: CliRouteKind,
    cli_version: &str,
    env_auth_vars_allowed: &[String],
    stream: &ExchangeStreamState,
) -> Vec<u8> {
    let route = kind.ledger_route();
    let mut obj = json!({
        "route": route,
        "provenance": cli_route::PROVENANCE,
        "cli_version": cli_version,
        "init_verified": stream.init_ok,
        "model": stream.observed_model,
        "text": stream.final_text(),
        "raw_ndjson_lines": stream.raw_lines,
    });
    if !env_auth_vars_allowed.is_empty() {
        obj["env_auth_vars_allowed"] = json!(env_auth_vars_allowed);
    }
    serde_json::to_vec(&obj).unwrap_or_default()
}

fn write_empty_mcp_config(path: &Path) -> Result<(), String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    file.write_all(br#"{"mcpServers":{}}"#)
        .map_err(|e| e.to_string())
}
