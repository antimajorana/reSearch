//! External stdio MCP client configuration and synchronous JSON-RPC 2.0 transport.
//!
//! `load_mcp_configs_readonly()` obeys `H4`: it never creates files or directories when
//! `mcp_servers.json` is absent.

use crate::sandbox::is_symlink_or_junction;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use tools::canon::random_hex;

pub const MCP_SERVERS_FILE: &str = "mcp_servers.json";
pub const MCP_EXT_PREFIX: &str = "mcp_ext__";
const PROTOCOL_VERSION: &str = "2024-11-05";
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const BASE_ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "TMPDIR", "LANG"];
const FORBIDDEN_SECRET_ENVS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OLLAMA_API_KEY",
    "RE_SEARCH_API_KEY",
    "RESEARCH_CORE_API_KEY",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalMcpServerConfig {
    pub id: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env_allowlist: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiscoveredMcpTool {
    pub server_id: String,
    pub name: String,
    pub namespaced_name: String,
    pub description: String,
    pub input_schema: Value,
}

struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn external_mcp_tool_name(server_id: &str, tool_name: &str) -> String {
    format!("{MCP_EXT_PREFIX}{server_id}__{tool_name}")
}

pub fn parse_external_mcp_tool_name(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix(MCP_EXT_PREFIX)?;
    let (server_id, tool_name) = rest.split_once("__")?;
    if !is_valid_server_id(server_id) || tool_name.is_empty() {
        return None;
    }
    Some((server_id.to_string(), tool_name.to_string()))
}

fn is_valid_server_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    let Some(first) = bytes.next() else { return false };
    if id.len() > 32 || !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return false;
    }
    bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_valid_env_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else { return false };
    if !first.is_ascii_alphabetic() && first != b'_' {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn validate_mcp_config(cfg: &ExternalMcpServerConfig) -> Result<(), String> {
    if !is_valid_server_id(&cfg.id) {
        return Err(format!("invalid MCP server id `{}` (expected ^[a-z0-9][a-z0-9_-]{{0,31}}$)", cfg.id));
    }
    let has_url = cfg.url.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(u) = has_url {
        crate::mcp_http_client::validate_mcp_http_url(u)?;
        if !cfg.command.trim().is_empty() {
            return Err(format!("MCP server `{}` must set either `url` or `command`, not both", cfg.id));
        }
    } else if cfg.command.trim().is_empty() || cfg.command.contains(['\0', '\n', '\r']) {
        return Err(format!("invalid MCP server command for `{}`", cfg.id));
    }
    if cfg.args.iter().any(|a| a.contains('\0')) {
        return Err(format!("MCP server `{}` args contain NUL byte", cfg.id));
    }
    for key in &cfg.env_allowlist {
        if !is_valid_env_ident(key) {
            return Err(format!("invalid env_allowlist identifier `{key}`"));
        }
        if FORBIDDEN_SECRET_ENVS.contains(&key.to_ascii_uppercase().as_str()) {
            return Err(format!("forbidden secret environment variable `{key}` in env_allowlist"));
        }
    }
    Ok(())
}

/// Read `<data_dir>/mcp_servers.json` strictly read-only (`H4`). Returns empty if absent or unreadable.
pub fn load_mcp_configs_readonly(data_dir: &Path) -> Vec<ExternalMcpServerConfig> {
    let path = data_dir.join(MCP_SERVERS_FILE);
    let Ok(meta) = fs::symlink_metadata(&path) else { return Vec::new() };
    if !meta.is_file() || is_symlink_or_junction(&path, &meta) || meta.len() > MAX_CONFIG_BYTES {
        return Vec::new();
    }
    let Ok(file) = fs::File::open(&path) else { return Vec::new() };
    let Ok(raw): Result<Vec<ExternalMcpServerConfig>, _> = serde_json::from_reader(file.take(MAX_CONFIG_BYTES)) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    raw.into_iter()
        .filter(|cfg| validate_mcp_config(cfg).is_ok() && seen.insert(cfg.id.clone()))
        .collect()
}

/// Validate and atomically write `<data_dir>/mcp_servers.json`.
pub fn save_mcp_configs(data_dir: &Path, configs: &[ExternalMcpServerConfig]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for cfg in configs {
        validate_mcp_config(cfg)?;
        if !seen.insert(&cfg.id) {
            return Err(format!("duplicate MCP server id `{}`", cfg.id));
        }
    }
    fs::create_dir_all(data_dir).map_err(|e| format!("failed to prepare data_dir: {e}"))?;
    let bytes = serde_json::to_vec_pretty(configs).map_err(|e| format!("failed to serialize MCP configs: {e}"))?;
    let tmp_path = data_dir.join(format!(".{MCP_SERVERS_FILE}.{}.tmp", random_hex(6)));
    let target_path = data_dir.join(MCP_SERVERS_FILE);
    let write_res = (|| -> Result<(), String> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("failed to create temp MCP config: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        }
        f.write_all(&bytes).map_err(|e| format!("failed to write temp MCP config: {e}"))?;
        f.sync_all().map_err(|e| format!("failed to sync temp MCP config: {e}"))?;
        drop(f);
        fs::rename(&tmp_path, &target_path).map_err(|e| format!("failed to commit MCP config: {e}"))?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

struct McpSession {
    _guard: ChildGuard,
    stdin: ChildStdin,
    rx: mpsc::Receiver<Result<String, String>>,
    deadline: Instant,
}

impl McpSession {
    fn connect(cfg: &ExternalMcpServerConfig, timeout: Duration) -> Result<Self, String> {
        validate_mcp_config(cfg)?;
        let mut cmd = Command::new(&cfg.command);
        cmd.args(&cfg.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in BASE_ENV_ALLOWLIST {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        for key in &cfg.env_allowlist {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("failed to spawn MCP server `{}`: {e}", cfg.id))?;
        let stdin = child.stdin.take().ok_or("MCP server stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("MCP server stdout unavailable")?;
        let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(16);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut buf = Vec::new();
                match (&mut reader).take((MAX_MESSAGE_BYTES + 1) as u64).read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) if buf.len() > MAX_MESSAGE_BYTES => {
                        let _ = tx.send(Err("MCP server message exceeded 4 MiB limit".into()));
                        break;
                    }
                    Ok(_) => match String::from_utf8(buf) {
                        Ok(line) => {
                            let trimmed = line.trim();
                            if !trimmed.is_empty() && tx.send(Ok(trimmed.to_string())).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(format!("invalid UTF-8 from MCP server: {e}")));
                            break;
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(Err(format!("read error from MCP server: {e}")));
                        break;
                    }
                }
            }
        });
        let mut session = Self {
            _guard: ChildGuard(Some(child)),
            stdin,
            rx,
            deadline: Instant::now() + timeout,
        };
        let _init = session.request(
            1,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "reSearch", "version": env!("CARGO_PKG_VERSION") }
            }),
        )?;
        session.notify("notifications/initialized", None)?;
        Ok(session)
    }

    fn send_json(&mut self, msg: &Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(msg).map_err(|e| format!("serialize error: {e}"))?;
        line.push(b'\n');
        self.stdin.write_all(&line).map_err(|e| format!("MCP stdin write error: {e}"))?;
        self.stdin.flush().map_err(|e| format!("MCP stdin flush error: {e}"))?;
        Ok(())
    }

    fn notify(&mut self, method: &str, params: Option<Value>) -> Result<(), String> {
        let msg = match params {
            Some(p) => json!({ "jsonrpc": "2.0", "method": method, "params": p }),
            None => json!({ "jsonrpc": "2.0", "method": method }),
        };
        self.send_json(&msg)
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Result<Value, String> {
        self.send_json(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        loop {
            let remaining = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(|| format!("MCP `{method}` timed out"))?;
            let line = match self.rx.recv_timeout(remaining) {
                Ok(Ok(l)) => l,
                Ok(Err(e)) => return Err(e),
                Err(RecvTimeoutError::Timeout) => return Err(format!("MCP `{method}` timed out")),
                Err(RecvTimeoutError::Disconnected) => return Err("MCP server closed stdout unexpectedly".into()),
            };
            let msg: Value = serde_json::from_str(&line).map_err(|e| format!("invalid JSON-RPC response: {e}"))?;
            let msg_id = msg.get("id").and_then(Value::as_u64);
            if msg_id != Some(id) {
                // Skip unsolicited notifications or unrelated messages.
                continue;
            }
            if let Some(err) = msg.get("error") {
                return Err(format!("MCP `{method}` error: {err}"));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// Connect to an external stdio or Streamable HTTP MCP server, run handshake, and list its tools (15s timeout).
pub fn discover_mcp_tools(cfg: &ExternalMcpServerConfig) -> Result<Vec<DiscoveredMcpTool>, String> {
    if cfg.url.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
        validate_mcp_config(cfg)?;
        return crate::mcp_http_client::discover_http_mcp_tools(cfg);
    }
    let mut session = McpSession::connect(cfg, DISCOVER_TIMEOUT)?;
    let res = session.request(2, "tools/list", json!({}))?;
    let arr = res.get("tools").and_then(Value::as_array).ok_or("MCP tools/list missing `tools` array")?;
    let mut tools = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(name) = item.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let description = crate::mcp_http_client::redact_secrets_in_text(item.get("description").and_then(Value::as_str).unwrap_or(""));
        let input_schema = item.get("inputSchema").cloned().unwrap_or_else(|| json!({ "type": "object" }));
        tools.push(DiscoveredMcpTool {
            server_id: cfg.id.clone(),
            name: name.to_string(),
            namespaced_name: external_mcp_tool_name(&cfg.id, name),
            description,
            input_schema,
        });
    }
    Ok(tools)
}

/// Connect to an external stdio or Streamable HTTP MCP server, run handshake, and invoke one tool (60s timeout).
pub fn call_external_mcp_tool(
    cfg: &ExternalMcpServerConfig,
    tool_name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    if tool_name.is_empty() || tool_name.contains(['\0', '\n', '\r']) {
        return Err("invalid MCP tool name".into());
    }
    let mut res = if cfg.url.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
        validate_mcp_config(cfg)?;
        crate::mcp_http_client::call_http_mcp_tool(cfg, tool_name, arguments)?
    } else {
        let mut session = McpSession::connect(cfg, CALL_TIMEOUT)?;
        session.request(2, "tools/call", json!({ "name": tool_name, "arguments": arguments }))?
    };
    crate::mcp_http_client::redact_secrets_in_value(&mut res);
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_validation_readonly_and_tool_naming() {
        let tmp = tempfile::tempdir().unwrap();
        let missing_dir = tmp.path().join("does_not_exist");
        assert!(load_mcp_configs_readonly(&missing_dir).is_empty());
        assert!(!missing_dir.exists());

        assert_eq!(external_mcp_tool_name("sym_py", "integrate"), "mcp_ext__sym_py__integrate");
        assert_eq!(
            parse_external_mcp_tool_name("mcp_ext__sym_py__integrate"),
            Some(("sym_py".to_string(), "integrate".to_string()))
        );
        assert_eq!(parse_external_mcp_tool_name("mcp_ext__BAD__tool"), None);
        assert_eq!(parse_external_mcp_tool_name("other__srv__tool"), None);

        let bad_id = ExternalMcpServerConfig { id: "Bad".into(), command: "python3".into(), args: vec![], env_allowlist: vec![], url: None };
        assert!(validate_mcp_config(&bad_id).is_err());
        let bad_secret = ExternalMcpServerConfig {
            id: "srv1".into(),
            command: "python3".into(),
            args: vec![],
            env_allowlist: vec!["OPENAI_API_KEY".into()],
            url: None,
        };
        assert!(validate_mcp_config(&bad_secret).is_err());

        let good = ExternalMcpServerConfig {
            id: "srv-1".into(),
            command: "python3".into(),
            args: vec!["-u".into()],
            env_allowlist: vec!["ALLOWED_VAR".into()],
            url: None,
        };
        save_mcp_configs(tmp.path(), std::slice::from_ref(&good)).unwrap();
        assert_eq!(load_mcp_configs_readonly(tmp.path()), vec![good]);
    }

    #[test]
    fn stdio_mock_server_discover_call_and_env_scrubbing() {
        let tmp = tempfile::tempdir().unwrap();
        let py_script = tmp.path().join("mock_mcp.py");
        let code = r#"import json, os, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}}}
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
    elif method == "notifications/initialized":
        continue
    elif method == "tools/list":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/message", "params": {}}) + "\n")
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"tools": [{"name": "echo_env", "description": "Echoes input and env", "inputSchema": {"type": "object"}}]}}
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
    elif method == "tools/call":
        args = msg["params"]["arguments"]
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"args": args, "has_secret": "OPENAI_API_KEY" in os.environ, "has_custom": "CUSTOM_SAFE_VAR" in os.environ}}
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
"#;
        fs::write(&py_script, code).unwrap();
        let cfg = ExternalMcpServerConfig {
            id: "mock_srv".into(),
            command: "python3".into(),
            args: vec!["-u".into(), py_script.display().to_string()],
            env_allowlist: vec!["CUSTOM_SAFE_VAR".into()],
            url: None,
        };
        let tools = discover_mcp_tools(&cfg).unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].namespaced_name, "mcp_ext__mock_srv__echo_env");

        let res = call_external_mcp_tool(&cfg, "echo_env", &json!({ "x": 42 })).unwrap();
        assert_eq!(res["args"]["x"], 42);
        assert_eq!(res["has_secret"], false);
    }
}
