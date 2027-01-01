//! The OpenAI Codex CLI (`codex`) as a [`VendorCli`]: how it is found, started and read.
//!
//! re:Search only starts the unmodified `codex` executable the user signed into. It never
//! reads login token files and leaves `CODEX_HOME` untouched so subscription auth works
//! (see [`check_env_auth`] for the refusal when env credentials would bypass it).
//!
//! Flag assumptions (Codex CLI 0.48.0; no captured `codex --help` fixture is checked in
//! yet): `exec --json --ephemeral --sandbox read-only --ask-for-approval never --model
//! <model> --color never -c mcp_servers.config_path="<path>" [-c
//! model_reasoning_effort="<level>"] -`. The prompt goes on stdin (never argv), and the
//! per-session MCP config is passed by path so `CORE_SESSION_TOKEN` stays out of argv.
//! Verify these flags against live `codex exec --help` when testing/upgrading. Built-in
//! tools (`command_execution`, `file_change`, `web_search`) are recorded honestly as
//! `vendor.builtin_tool` (which causes `turn.rs` to abort if one completes successfully).
//! Mapping and handshake checks are pure; raw lines are stored as blobs by `turn.rs`.

use crate::vendor::{CoreLaunch, VendorCli, VersionInfo};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Route label recorded in the ledger.
pub const ROUTE: &str = "codex-cli";
/// Codex CLI version this route targets.
pub const TESTED_CLI_VERSION: &str = "0.48.0";
/// Opt-in var (`1`/`true`/`yes`) allowing env credentials or non-subscription auth.
pub const ALLOW_CODEX_ENV_AUTH_VAR: &str = "RE_SEARCH_ALLOW_CODEX_ENV_AUTH";
/// Environment variables that make Codex bill an API key instead of subscription auth.
pub const CODEX_ENV_AUTH_VARS: &[&str] = &["OPENAI_API_KEY", "CODEX_API_KEY"];
/// MCP server name of `core` in the per-session Codex config.
pub const CORE_SERVER: &str = "core";
/// Longest wait for `codex --version`.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const RESULT_TEXT_LIMIT: usize = 4000;

/// Extract the semver token from `codex --version` output
/// (e.g. `"codex-cli 0.48.0"` -> `"0.48.0"`, `"0.48.0"` -> `"0.48.0"`).
pub fn parse_cli_version(raw: &str) -> &str {
    for tok in raw.split_whitespace() {
        if tok.starts_with(|c: char| c.is_ascii_digit()) {
            return tok;
        }
        if let Some(rest) = tok.strip_prefix('v').filter(|r| r.starts_with(|c: char| c.is_ascii_digit())) {
            return rest;
        }
    }
    raw.split_whitespace().next().unwrap_or("")
}

/// Refuse to start while any var in [`CODEX_ENV_AUTH_VARS`] is set (names only, never
/// values), unless [`ALLOW_CODEX_ENV_AUTH_VAR`] is set. `Ok(names)` lists allowed vars.
pub fn check_env_auth(env: &dyn Fn(&str) -> Option<OsString>) -> Result<Vec<&'static str>, String> {
    let found = crate::env_auth::detect(CODEX_ENV_AUTH_VARS, env);
    if found.is_empty() || crate::env_auth::flag_set(ALLOW_CODEX_ENV_AUTH_VAR, env) {
        return Ok(found);
    }
    let (list, verb) = if found.len() == 1 { (found[0].to_string(), "is") } else { (found.join(", "), "are") };
    Err(format!(
        "refusing to start Codex CLI: {list} {verb} set in re:Search's environment, and the Codex CLI \
         would bill an API key instead of your subscription login. Unset it, or set \
         {ALLOW_CODEX_ENV_AUTH_VAR}=1 to proceed anyway."
    ))
}

fn clip(text: &str) -> (String, bool) {
    if text.chars().count() <= RESULT_TEXT_LIMIT {
        (text.to_string(), false)
    } else {
        (text.chars().take(RESULT_TEXT_LIMIT).collect(), true)
    }
}

fn escape_toml_basic(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) <= 0x1F || (c as u32) == 0x7F => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn toml_key(key: &str) -> String {
    if !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        key.to_string()
    } else {
        format!("\"{}\"", escape_toml_basic(key))
    }
}

/// Render a valid per-session TOML config defining only the `core` stdio MCP server.
pub fn codex_mcp_toml(core: &CoreLaunch) -> String {
    let cmd = escape_toml_basic(&core.exe.to_string_lossy());
    let mut out = format!("[mcp_servers.{CORE_SERVER}]\ncommand = \"{cmd}\"\nargs = []\n\n[mcp_servers.{CORE_SERVER}.env]\n");
    for (k, v) in &core.env {
        out.push_str(&format!("{} = \"{}\"\n", toml_key(k), escape_toml_basic(v)));
    }
    out
}

/// Command-line arguments for `codex exec`. Prompt goes on stdin (trailing `"-"`).
pub fn codex_args(model: &str, tool_config: &Path, effort: Option<&str>) -> Vec<String> {
    let escaped_cfg = escape_toml_basic(&tool_config.to_string_lossy());
    let mut args = [
        "exec", "--json", "--ephemeral", "--sandbox", "read-only",
        "--ask-for-approval", "never", "--model", model, "--color", "never",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    args.extend(["-c".into(), format!("mcp_servers.config_path=\"{escaped_cfg}\"")]);
    if let Some(level) = crate::vendor::normalize_effort(effort) {
        args.extend(["-c".into(), format!("model_reasoning_effort=\"{level}\"")]);
    }
    args.push("-".into());
    args
}

/// Normalize `core` tool names (`mcp__core__<id>`, `core/<id>`, `mcp_core_<id>`) to `mcp__core__<id>`.
pub fn normalize_tool_name(raw: &str) -> String {
    let prefix = format!("mcp__{CORE_SERVER}__");
    if raw.starts_with(&prefix) {
        raw.to_string()
    } else if let Some(id) = raw.strip_prefix(&format!("{CORE_SERVER}/")) {
        format!("{prefix}{id}")
    } else if let Some(id) = raw.strip_prefix(&format!("mcp_{CORE_SERVER}_")) {
        format!("{prefix}{id}")
    } else {
        raw.to_string()
    }
}

/// Strict handshake validation for `thread.started` and `init` events.
///
/// Fails closed on non-handshake events, unexpected MCP servers, non-connected `core`,
/// malformed `tools`/`mcp_servers`, or tool-list mismatches. `init` requires both `tools`
/// and `mcp_servers`; a bare `thread.started` (without either) is accepted for standard
/// `codex exec --json` streams.
pub fn check_handshake(line: &Value, expected_tools: &[String]) -> Result<(), String> {
    let ty = line["type"].as_str().unwrap_or("");
    if !matches!(ty, "thread.started" | "init") {
        return Err("not a thread.started or init handshake event".into());
    }
    if ty == "init" {
        if line.get("tools").is_none() {
            return Err("init event has no `tools` list".into());
        }
        if line.get("mcp_servers").is_none() {
            return Err("init event has no `mcp_servers` list".into());
        }
    }
    if let Some(servers_val) = line.get("mcp_servers") {
        let servers = servers_val.as_array().ok_or("handshake `mcp_servers` must be an array")?;
        if servers.len() != 1 || servers[0]["name"] != CORE_SERVER || servers[0]["status"] != "connected" {
            return Err(format!("MCP servers mismatch: {servers_val}, expected only `{CORE_SERVER}`, connected"));
        }
    }
    if let Some(tools_val) = line.get("tools") {
        let tools = tools_val.as_array().ok_or("handshake `tools` must be an array")?;
        let mut seen: Vec<String> = tools
            .iter()
            .map(|t| t.as_str().map(normalize_tool_name).ok_or_else(|| "handshake `tools` contains a non-string entry".to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        seen.sort();
        let mut expected: Vec<String> = expected_tools.iter().map(|t| normalize_tool_name(t)).collect();
        expected.sort();
        if seen != expected {
            return Err(format!("tool list mismatch: the CLI offers {seen:?}, expected exactly {expected:?}"));
        }
    }
    Ok(())
}

fn sanitize_auth_label(s: &str) -> String {
    if s.len() > 32 || s.starts_with("sk-") {
        return "<redacted>".to_string();
    }
    let filtered: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).collect();
    if filtered.is_empty() { "<redacted>".to_string() } else { filtered }
}

/// Billing check on handshake auth metadata (`api_key_source` or `auth_source`).
pub fn check_auth_source(line: &Value, allow_env_auth: bool) -> Result<(), String> {
    let (field, val) = match line.get("api_key_source").filter(|v| !v.is_null()) {
        Some(v) => ("api_key_source", Some(v)),
        None => ("auth_source", line.get("auth_source")),
    };
    match val {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if matches!(s.to_ascii_lowercase().as_str(), "none" | "chatgpt" | "subscription") => Ok(()),
        Some(_) if allow_env_auth => Ok(()),
        Some(other) => {
            let shown = other.as_str().map_or_else(|| "<not a string>".to_string(), sanitize_auth_label);
            Err(format!(
                "Codex CLI reports {field} `{shown}`: it would bill an API key instead of your \
                 subscription. Remove that credential from Codex configuration, or set \
                 {ALLOW_CODEX_ENV_AUTH_VAR}=1 to proceed anyway."
            ))
        }
    }
}

fn is_failed_status(status: &str) -> bool {
    matches!(status.to_ascii_lowercase().as_str(), "failed" | "error" | "denied" | "declined" | "cancelled" | "canceled")
}

fn content_blocks_text(obj: &Value) -> Option<String> {
    obj.get("content")
        .and_then(Value::as_array)
        .map(|blocks| blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"))
}

fn extract_item_text(item: &Value) -> String {
    item.get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| content_blocks_text(item))
        .or_else(|| item.get("summary").and_then(Value::as_array).map(|s| s.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")))
        .unwrap_or_default()
}

fn value_to_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Object(m) => m.get("message").and_then(Value::as_str).map(str::to_string).or_else(|| content_blocks_text(v)).unwrap_or_else(|| v.to_string()),
        other => other.to_string(),
    }
}

fn mcp_call_name(item: &Value) -> String {
    if let Some(name) = item.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return normalize_tool_name(name);
    }
    let server = item.get("server").and_then(Value::as_str).unwrap_or("");
    let tool = item.get("tool").and_then(Value::as_str).unwrap_or("");
    if !server.is_empty() && !tool.is_empty() {
        format!("mcp__{server}__{tool}")
    } else {
        tool.to_string()
    }
}

fn map_item_completed(item: &Value) -> Vec<(String, Value)> {
    match item["type"].as_str().unwrap_or("") {
        "agent_message" => vec![("model.text".into(), json!({ "text": extract_item_text(item), "id": item["id"] }))],
        "reasoning" => vec![("model.thinking".into(), json!({ "chars": extract_item_text(item).chars().count() }))],
        "mcp_tool_call" => {
            let id = item["id"].clone();
            let input = item.get("arguments").or_else(|| item.get("input")).cloned().unwrap_or(Value::Null);
            let error = item.get("error").filter(|e| !e.is_null());
            let is_error = error.is_some() || item["status"].as_str().is_some_and(is_failed_status);
            let (text, truncated) = clip(&value_to_text(error.unwrap_or(&item["result"])));
            vec![
                ("model.tool_use".into(), json!({ "id": id, "name": mcp_call_name(item), "input": input })),
                ("model.tool_result".into(), json!({ "tool_use_id": id, "is_error": is_error, "text": text, "truncated": truncated })),
            ]
        }
        builtin @ ("command_execution" | "file_change" | "web_search") => {
            let failed = item["status"].as_str().is_some_and(is_failed_status)
                || item.get("exit_code").and_then(Value::as_i64).is_some_and(|c| c != 0)
                || item.get("error").is_some_and(|e| !e.is_null());
            let detail = item.get("command").or_else(|| item.get("changes")).or_else(|| item.get("query")).unwrap_or(item);
            let (parameters, parameters_truncated) = clip(&value_to_text(detail));
            vec![(
                "vendor.builtin_tool".into(),
                json!({
                    "item_id": item["id"], "tool_name": builtin, "state": if failed { "FAILED" } else { "COMPLETED" },
                    "status": item["status"], "exit_code": item["exit_code"], "parameters": parameters,
                    "parameters_truncated": parameters_truncated, "error": item.get("error").cloned().unwrap_or(Value::Null),
                    "denied_or_failed": failed,
                }),
            )]
        }
        other => vec![("cli.other".into(), json!({ "type": "item.completed", "item_type": other }))],
    }
}

/// Map one parsed Codex `--json` line to zero or more `(kind, data)` ledger events.
pub fn map_line(line: &Value) -> Vec<(String, Value)> {
    match line["type"].as_str().unwrap_or("") {
        "thread.started" | "init" => vec![(
            "cli.init".into(),
            json!({
                "thread_id": line["thread_id"], "model": line["model"], "tools": line["tools"], "mcp_servers": line["mcp_servers"],
                "cli_version": line.get("cli_version").or_else(|| line.get("version")).cloned().unwrap_or(Value::Null),
                "auth_source": line.get("api_key_source").filter(|v| !v.is_null()).or_else(|| line.get("auth_source")).cloned().unwrap_or(Value::Null),
            }),
        )],
        "item.completed" => map_item_completed(&line["item"]),
        "turn.completed" => vec![("cli.result".into(), json!({ "is_error": false, "result": line["result"], "usage": line["usage"] }))],
        "turn.failed" | "error" => {
            let msg = line.get("error").and_then(|e| e.get("message").or(Some(e))).filter(|v| !v.is_null()).or_else(|| line.get("message")).cloned().unwrap_or(Value::Null);
            let msg_text = if msg.is_null() { Value::Null } else { json!(value_to_text(&msg)) };
            vec![("cli.result".into(), json!({ "is_error": true, "result": msg_text, "error": msg_text, "usage": line["usage"] }))]
        }
        other => vec![("cli.other".into(), json!({ "type": other }))],
    }
}

/// Run `<exe> --version` with a deadline, stdin closed, stderr discarded, and stdout capped.
pub fn probe_version(exe: &Path, timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    CodexCli.prepare(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not run it: {e}"))?;
    let mut out = child.stdout.take().ok_or("no output pipe")?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let (mut buf, mut chunk) = (Vec::new(), [0u8; 512]);
        while buf.len() < 4096 && !buf.contains(&b'\n') {
            match out.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match other {
                    Err(e) => e.to_string(),
                    _ => format!("no answer within {} s", timeout.as_secs()),
                });
            }
        }
    };
    let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(500));
    let buf = rx.recv_timeout(left).map_err(|_| "its output did not arrive in time".to_string())?;
    if !status.success() {
        return Err(format!("exited with {status}"));
    }
    Ok(String::from_utf8_lossy(&buf).lines().next().unwrap_or("").trim().to_string())
}

/// The OpenAI Codex CLI.
pub struct CodexCli;

impl VendorCli for CodexCli {
    fn route(&self) -> &'static str { ROUTE }
    fn caller(&self, session: &str) -> String { format!("{ROUTE}:{session}") }

    fn locate(&self, explicit: Option<&Path>, env: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
        if let Some(p) = explicit {
            return Ok(p.to_path_buf());
        }
        if let Some(p) = env("RE_SEARCH_CODEX").filter(|v| !v.is_empty()).map(PathBuf::from) {
            return Ok(p);
        }
        #[cfg(windows)]
        let names: &[&str] = &["codex.exe", "codex.cmd", "codex"];
        #[cfg(not(windows))]
        let names: &[&str] = &["codex"];
        env("PATH")
            .into_iter()
            .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
            .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
            .find(|p| p.is_file())
            .ok_or_else(|| "codex not found: pass --codex or set RE_SEARCH_CODEX".to_string())
    }

    fn version(&self, exe: &Path) -> Result<VersionInfo, String> {
        let raw = probe_version(exe, VERSION_TIMEOUT).map_err(|e| format!("`{} --version`: {e}", exe.display()))?;
        let detected = parse_cli_version(&raw).to_string();
        Ok(VersionInfo { raw, detected, tested: TESTED_CLI_VERSION.to_string() })
    }

    fn env_auth_vars(&self) -> &'static [&'static str] { CODEX_ENV_AUTH_VARS }
    fn tool_name(&self, tool_id: &str) -> String { format!("mcp__{CORE_SERVER}__{tool_id}") }

    fn write_tool_config(&self, path: &Path, core: &CoreLaunch) -> Result<(), String> {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        }
        let is_json = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let bytes = if is_json {
            let cfg = json!({ "mcp_servers": { CORE_SERVER: { "command": core.exe.to_string_lossy(), "args": [], "env": core.env } } });
            serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?
        } else {
            codex_mcp_toml(core).into_bytes()
        };
        crate::recorder::write_private_file(path, &bytes)
    }

    fn args(&self, model: &str, tool_config: &Path) -> Vec<String> { codex_args(model, tool_config, None) }
    fn args_with_effort(&self, model: &str, tool_config: &Path, effort: Option<&str>) -> Vec<String> { codex_args(model, tool_config, effort) }

    fn prepare(&self, cmd: &mut Command) {
        // Keep `CODEX_HOME` untouched so the user's subscription login works; only strip nesting markers.
        cmd.env_remove("CODEX_THREAD_ID").env_remove("CODEX_MANAGED_BY_NPM");
    }

    fn is_handshake(&self, line: &Value) -> bool { matches!(line["type"].as_str(), Some("thread.started" | "init")) }
    fn check_handshake(&self, line: &Value, expected_tools: &[String]) -> Result<(), String> { check_handshake(line, expected_tools) }
    fn check_auth(&self, line: &Value, allow_env_auth: bool) -> Result<(), String> { check_auth_source(line, allow_env_auth) }

    fn handshake_version(&self, line: &Value) -> Option<String> {
        line.get("cli_version").or_else(|| line.get("version")).and_then(Value::as_str).map(str::to_string)
    }

    fn is_model_activity(&self, line: &Value) -> bool {
        matches!(line["type"].as_str().unwrap_or(""), "item.started" | "item.completed" | "turn.completed" | "message")
    }

    fn map_line(&self, line: &Value) -> Vec<(String, Value)> { map_line(line) }
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
