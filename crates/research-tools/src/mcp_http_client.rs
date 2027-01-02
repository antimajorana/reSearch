//! Streamable HTTP JSON-RPC 2.0 MCP client and secret-redaction helpers.
//!
//! Supports `https://` endpoints and loopback `http://127.0.0.1` / `localhost` / `[::1]`
//! endpoints only, with bounded response reads, SSE `data:` parsing, and `Mcp-Session-Id`
//! forwarding.

use crate::mcp_client::{external_mcp_tool_name, DiscoveredMcpTool, ExternalMcpServerConfig};
use regex::Regex;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::http::Uri;

const PROTOCOL_VERSION: &str = "2024-11-05";
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_HTTP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const USER_AGENT: &str = concat!("reSearch/", env!("CARGO_PKG_VERSION"));

/// Validate a Streamable HTTP MCP endpoint URL. Returns `Ok(is_https)`.
/// Permits `https://` for any non-empty host, or `http://` strictly for loopback hosts.
pub fn validate_mcp_http_url(raw: &str) -> Result<bool, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("MCP URL must not be empty or contain whitespace/control characters".into());
    }
    let uri: Uri = trimmed
        .parse()
        .map_err(|e| format!("invalid MCP URL `{trimmed}`: {e}"))?;
    let Some(authority) = uri.authority() else {
        return Err(format!("MCP URL `{trimmed}` must include a host"));
    };
    if authority.as_str().contains('@') {
        return Err("MCP URL must not contain embedded userinfo credentials".into());
    }
    let host = uri
        .host()
        .map(|h| h.to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .ok_or_else(|| format!("MCP URL `{trimmed}` must include a host"))?;
    match uri.scheme_str() {
        Some("https") => Ok(true),
        Some("http") => {
            if matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]") {
                Ok(false)
            } else {
                Err("plain http:// MCP URLs are only permitted for loopback hosts (127.0.0.1, localhost, [::1]); use https:// for remote servers".into())
            }
        }
        _ => Err("MCP URL must use https:// (or loopback http://)".into()),
    }
}

fn build_agent(is_https: bool, timeout: Duration) -> ureq::Agent {
    let connect = Duration::from_secs(10).min(timeout);
    let mut cfg = ureq::Agent::config_builder()
        .https_only(is_https)
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(USER_AGENT)
        .timeout_connect(Some(connect))
        .timeout_global(Some(timeout));
    if !is_https {
        cfg = cfg.proxy(None);
    }
    ureq::Agent::new_with_config(cfg.build())
}

fn parse_sse_jsonrpc(body: &str, expected_id: u64) -> Result<Value, String> {
    let mut last_data = None;
    let mut event_lines: Vec<&str> = Vec::new();
    let flush = |lines: &mut Vec<&str>, last: &mut Option<Value>| {
        if lines.is_empty() {
            return;
        }
        let joined = lines.join("\n");
        lines.clear();
        if let Ok(val) = serde_json::from_str::<Value>(joined.trim()) {
            if val.get("id").and_then(Value::as_u64) == Some(expected_id) {
                *last = Some(val);
            }
        }
    };
    for raw in body.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            flush(&mut event_lines, &mut last_data);
        } else if let Some(rest) = line.strip_prefix("data:") {
            event_lines.push(rest.trim_start());
        }
    }
    flush(&mut event_lines, &mut last_data);
    last_data.ok_or_else(|| format!("MCP SSE stream contained no JSON-RPC response for id {expected_id}"))
}

fn post_jsonrpc(
    agent: &ureq::Agent,
    url: &str,
    session_id: &mut Option<String>,
    payload: &Value,
    expected_id: Option<u64>,
) -> Result<Value, String> {
    let body_bytes = serde_json::to_vec(payload).map_err(|e| format!("MCP JSON serialize error: {e}"))?;
    let mut req = agent
        .post(url)
        .header("User-Agent", USER_AGENT)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(ref sid) = session_id {
        req = req.header("Mcp-Session-Id", sid.as_str());
    }
    let mut resp = req
        .send(&body_bytes[..])
        .map_err(|e| format!("MCP HTTP request to `{url}` failed: {e}"))?;
    let status = resp.status().as_u16();
    if let Some(sid_hdr) = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256)
    {
        *session_id = Some(sid_hdr.to_string());
    }
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let cap = (MAX_HTTP_RESPONSE_BYTES + 1) as u64;
    let mut raw = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(cap)
        .read_to_end(&mut raw)
        .map_err(|e| format!("MCP HTTP read error: {e}"))?;
    if raw.len() > MAX_HTTP_RESPONSE_BYTES {
        return Err("MCP HTTP response exceeded 4 MiB limit".into());
    }
    let text = String::from_utf8_lossy(&raw);
    if !(200..300).contains(&status) {
        let preview = redact_secrets_in_text(&text.chars().take(400).collect::<String>());
        return Err(format!("MCP HTTP server returned status {status}: {preview}"));
    }
    let Some(id) = expected_id else {
        return Ok(Value::Null);
    };
    if text.trim().is_empty() {
        return Err(format!("MCP HTTP server returned empty body for id {id}"));
    }
    let msg = if content_type.contains("text/event-stream") {
        parse_sse_jsonrpc(&text, id)?
    } else {
        serde_json::from_str::<Value>(&text)
            .map_err(|e| format!("invalid MCP HTTP JSON-RPC response: {e}"))?
    };
    if let Some(err) = msg.get("error") {
        return Err(format!("MCP HTTP JSON-RPC error: {}", redact_secrets_in_text(&err.to_string())));
    }
    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
}

fn connect_and_handshake(
    cfg: &ExternalMcpServerConfig,
    timeout: Duration,
) -> Result<(ureq::Agent, String, Option<String>), String> {
    let url = cfg
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("MCP server `{}` is missing `url`", cfg.id))?
        .to_string();
    let is_https = validate_mcp_http_url(&url)?;
    let agent = build_agent(is_https, timeout);
    let mut session_id = None;
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "reSearch", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let _init = post_jsonrpc(&agent, &url, &mut session_id, &init_req, Some(1))?;
    let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let _ = post_jsonrpc(&agent, &url, &mut session_id, &notif, None);
    Ok((agent, url, session_id))
}

/// Connect to a Streamable HTTP MCP server and list its tools (15s timeout).
pub fn discover_http_mcp_tools(cfg: &ExternalMcpServerConfig) -> Result<Vec<DiscoveredMcpTool>, String> {
    let (agent, url, mut session_id) = connect_and_handshake(cfg, DISCOVER_TIMEOUT)?;
    let res = post_jsonrpc(
        &agent,
        &url,
        &mut session_id,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        Some(2),
    )?;
    let arr = res
        .get("tools")
        .and_then(Value::as_array)
        .ok_or("MCP tools/list missing `tools` array")?;
    let mut tools = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(name) = item.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let description = redact_secrets_in_text(item.get("description").and_then(Value::as_str).unwrap_or(""));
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

/// Connect to a Streamable HTTP MCP server and invoke one tool (60s timeout).
pub fn call_http_mcp_tool(
    cfg: &ExternalMcpServerConfig,
    tool_name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    let (agent, url, mut session_id) = connect_and_handshake(cfg, CALL_TIMEOUT)?;
    let mut res = post_jsonrpc(
        &agent,
        &url,
        &mut session_id,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": tool_name, "arguments": arguments }
        }),
        Some(2),
    )?;
    redact_secrets_in_value(&mut res);
    Ok(res)
}

/// Replace common API key / bearer token patterns with `[REDACTED_SECRET]`.
pub fn redact_secrets_in_text(input: &str) -> String {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    let regexes = PATTERNS.get_or_init(|| {
        vec![
            Regex::new(r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}\b").unwrap(),
            Regex::new(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b").unwrap(),
            Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b").unwrap(),
            Regex::new(r"\bAIza[0-9A-Za-z_-]{35}\b").unwrap(),
            Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._\-]{20,}\b").unwrap(),
        ]
    });
    let mut out = input.to_string();
    for re in regexes {
        if re.is_match(&out) {
            out = re.replace_all(&out, "[REDACTED_SECRET]").into_owned();
        }
    }
    out
}

/// Recursively redact secret patterns in all JSON string values.
pub fn redact_secrets_in_value(val: &mut Value) {
    match val {
        Value::String(s) => {
            let redacted = redact_secrets_in_text(s);
            if redacted != *s {
                *s = redacted;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                redact_secrets_in_value(item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                redact_secrets_in_value(v);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn validates_urls_and_redacts_common_secret_patterns() {
        assert_eq!(validate_mcp_http_url("https://mcp.example.org/rpc"), Ok(true));
        assert_eq!(validate_mcp_http_url("http://127.0.0.1:9001/mcp"), Ok(false));
        assert_eq!(validate_mcp_http_url("http://localhost:8080/mcp"), Ok(false));
        assert_eq!(validate_mcp_http_url("http://[::1]:8080/mcp"), Ok(false));
        assert!(validate_mcp_http_url("http://example.com/mcp").is_err());
        assert!(validate_mcp_http_url("https://user:pass@example.com/mcp").is_err());
        assert!(validate_mcp_http_url("ftp://127.0.0.1/mcp").is_err());

        let sample = "k1=sk-proj-1234567890abcdefghij1234 k2=ghp_1234567890abcdefghij1234 auth=Bearer abcdefghijklmnopqrstuvwx";
        let red = redact_secrets_in_text(sample);
        assert!(!red.contains("sk-proj-12345"));
        assert!(!red.contains("ghp_12345"));
        assert!(!red.contains("Bearer abcdef"));
        assert_eq!(red.matches("[REDACTED_SECRET]").count(), 3);
    }

    #[test]
    fn loopback_http_mcp_handles_session_id_sse_and_redaction() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..6 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut content_len = 0usize;
                let mut saw_sid = false;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                    let low = line.to_ascii_lowercase();
                    if let Some(v) = low.strip_prefix("content-length:") { content_len = v.trim().parse().unwrap_or(0); }
                    if low.starts_with("mcp-session-id:") && low.contains("sess-42") { saw_sid = true; }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 { reader.read_exact(&mut body).unwrap(); }
                let msg: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                let (ctype, resp_body) = match method {
                    "initialize" => ("application/json", json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": PROTOCOL_VERSION } }).to_string()),
                    "notifications/initialized" => ("application/json", String::new()),
                    "tools/list" => {
                        assert!(saw_sid, "expected Mcp-Session-Id forwarded on tools/list");
                        let ev = json!({ "jsonrpc": "2.0", "id": 2, "result": { "tools": [{ "name": "ping", "description": "token sk-1234567890abcdefghij99", "inputSchema": { "type": "object" } }] } });
                        ("text/event-stream", format!("event: message\ndata: {ev}\n\n"))
                    }
                    "tools/call" => {
                        assert!(saw_sid, "expected Mcp-Session-Id forwarded on tools/call");
                        ("application/json", json!({ "jsonrpc": "2.0", "id": 2, "result": { "echo": msg["params"]["arguments"], "leak": "ghp_1234567890abcdefghij99" } }).to_string())
                    }
                    _ => ("application/json", "{}".into()),
                };
                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nMcp-Session-Id: sess-42\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", resp_body.len());
                stream.write_all(hdr.as_bytes()).unwrap();
                stream.write_all(resp_body.as_bytes()).unwrap();
            }
        });
        let cfg = ExternalMcpServerConfig {
            id: "http_srv".into(), command: String::new(), args: vec![], env_allowlist: vec![],
            url: Some(format!("http://127.0.0.1:{port}/mcp")),
        };
        let tools = discover_http_mcp_tools(&cfg).unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].namespaced_name, "mcp_ext__http_srv__ping");
        assert!(!tools[0].description.contains("sk-12345"));
        assert!(tools[0].description.contains("[REDACTED_SECRET]"));
        let res = call_http_mcp_tool(&cfg, "ping", &json!({ "v": 7 })).unwrap();
        assert_eq!(res["echo"]["v"], 7);
        assert_eq!(res["leak"], "[REDACTED_SECRET]");
        handle.join().unwrap();
    }
}
