//! Strict HTTP request validation and reusable JSON provider mock for
//! `desktop-server` integration tests.
//!
//! Rejects with HTTP `400 Bad Request` (JSON error payload) requests that real
//! OpenAI Responses, OpenAI Chat Completions, Anthropic Messages, or Google
//! Gemini `generateContent` APIs reject:
//! - invalid or non-object JSON bodies,
//! - missing or empty `model` (JSON field, or URL path segment for Gemini),
//! - empty `input` / `messages` / `contents`,
//! - empty text content blocks (`""`) inside messages, input items, or Gemini parts.
#![allow(dead_code)]

use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderEndpoint {
    OpenAiResponses,
    OpenAiChat,
    AnthropicMessages,
    GeminiGenerateContent,
}

#[derive(Debug, Clone)]
pub struct ParsedHttpRequest {
    pub method: String,
    pub target: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub fn detect_provider_endpoint(method: &str, target: &str) -> Option<ProviderEndpoint> {
    if !method.eq_ignore_ascii_case("POST") {
        return None;
    }
    let path = target.split('?').next().unwrap_or(target);
    if path.ends_with("/v1/responses") || path == "/responses" {
        Some(ProviderEndpoint::OpenAiResponses)
    } else if path.ends_with("/v1/chat/completions") || path.ends_with("/chat/completions") {
        Some(ProviderEndpoint::OpenAiChat)
    } else if path.ends_with("/v1/messages") {
        Some(ProviderEndpoint::AnthropicMessages)
    } else if path.ends_with(":generateContent") || path.ends_with(":streamGenerateContent") {
        Some(ProviderEndpoint::GeminiGenerateContent)
    } else {
        None
    }
}

/// Validates a provider HTTP request body (and path for Gemini).
///
/// Non-provider endpoints (such as `GET /v1/models`, OAuth, or literature mocks)
/// return `Ok(())`. Invalid provider requests return `Err(json_error_bytes)`
/// suitable for an HTTP `400 Bad Request` response.
pub fn validate_provider_http_request(method: &str, target: &str, body: &[u8]) -> Result<(), Vec<u8>> {
    let Some(endpoint) = detect_provider_endpoint(method, target) else {
        return Ok(());
    };
    let path = target.split('?').next().unwrap_or(target);
    let parsed: Value = serde_json::from_slice(body).map_err(|e| {
        bad_request_json("invalid_request_error", None, &format!("request body must be valid JSON: {e}"))
    })?;
    let Some(obj) = parsed.as_object() else {
        return Err(bad_request_json(
            "invalid_request_error",
            None,
            "request body must be a JSON object",
        ));
    };
    match endpoint {
        ProviderEndpoint::OpenAiResponses => validate_openai_responses(obj),
        ProviderEndpoint::OpenAiChat => validate_openai_chat(obj),
        ProviderEndpoint::AnthropicMessages => validate_anthropic_messages(obj),
        ProviderEndpoint::GeminiGenerateContent => validate_gemini_generate_content(path, obj),
    }
}

fn bad_request_json(code: &str, param: Option<&str>, message: &str) -> Vec<u8> {
    let mut err = Map::new();
    err.insert("type".into(), json!("invalid_request_error"));
    err.insert("code".into(), json!(code));
    if let Some(p) = param {
        err.insert("param".into(), json!(p));
    }
    err.insert("message".into(), json!(message));
    serde_json::to_vec(&json!({ "error": Value::Object(err) })).unwrap()
}

fn require_non_empty_model(obj: &Map<String, Value>) -> Result<(), Vec<u8>> {
    match obj.get("model").and_then(Value::as_str) {
        Some(m) if !m.trim().is_empty() => Ok(()),
        _ => Err(bad_request_json(
            "missing_required_parameter",
            Some("model"),
            "Missing or empty required parameter: 'model'.",
        )),
    }
}

fn validate_content_blocks(blocks: &[Value], param: &str, allow_empty_array: bool) -> Result<(), Vec<u8>> {
    if blocks.is_empty() && !allow_empty_array {
        return Err(bad_request_json(
            "invalid_value",
            Some(param),
            "content block array must not be empty",
        ));
    }
    for block in blocks {
        let Some(bobj) = block.as_object() else {
            continue;
        };
        let is_text_block = matches!(
            bobj.get("type").and_then(Value::as_str),
            Some("text" | "input_text" | "output_text")
        );
        if is_text_block {
            match bobj.get("text").and_then(Value::as_str) {
                Some(t) if !t.is_empty() => {}
                _ => {
                    return Err(bad_request_json(
                        "invalid_value",
                        Some(param),
                        "text content blocks must be non-empty",
                    ));
                }
            }
        } else if bobj.get("text").and_then(Value::as_str).is_some_and(str::is_empty) {
            return Err(bad_request_json(
                "invalid_value",
                Some(param),
                "text content blocks must be non-empty",
            ));
        }
    }
    Ok(())
}

fn validate_openai_responses(obj: &Map<String, Value>) -> Result<(), Vec<u8>> {
    require_non_empty_model(obj)?;
    match obj.get("input") {
        Some(Value::String(s)) => {
            if s.trim().is_empty() {
                return Err(bad_request_json(
                    "missing_required_parameter",
                    Some("input"),
                    "One of \"input\" or \"previous_response_id\" or 'prompt' or 'conversation' must be provided.",
                ));
            }
        }
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return Err(bad_request_json(
                    "missing_required_parameter",
                    Some("input"),
                    "One of \"input\" or \"previous_response_id\" or 'prompt' or 'conversation' must be provided.",
                ));
            }
            for item in items {
                let Some(iobj) = item.as_object() else {
                    continue;
                };
                let ty = iobj.get("type").and_then(Value::as_str);
                if matches!(ty, Some("function_call" | "function_call_output" | "reasoning")) {
                    continue;
                }
                let is_message = iobj.contains_key("role") || ty == Some("message");
                match iobj.get("content") {
                    Some(Value::String(s)) if s.is_empty() => {
                        return Err(bad_request_json(
                            "invalid_value",
                            Some("input"),
                            "message text content must not be empty",
                        ));
                    }
                    Some(Value::String(_)) => {}
                    Some(Value::Array(parts)) => validate_content_blocks(parts, "input", false)?,
                    _ if is_message => {
                        return Err(bad_request_json(
                            "invalid_value",
                            Some("input"),
                            "message item must include non-empty content",
                        ));
                    }
                    _ => {}
                }
            }
        }
        _ => {
            return Err(bad_request_json(
                "missing_required_parameter",
                Some("input"),
                "One of \"input\" or \"previous_response_id\" or 'prompt' or 'conversation' must be provided.",
            ));
        }
    }
    Ok(())
}

fn validate_openai_chat(obj: &Map<String, Value>) -> Result<(), Vec<u8>> {
    require_non_empty_model(obj)?;
    let Some(msgs) = obj.get("messages").and_then(Value::as_array) else {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("messages"),
            "Missing or empty required parameter: 'messages'.",
        ));
    };
    if msgs.is_empty() {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("messages"),
            "Missing or empty required parameter: 'messages'.",
        ));
    }
    for msg in msgs {
        let Some(mobj) = msg.as_object() else {
            return Err(bad_request_json(
                "invalid_value",
                Some("messages"),
                "each message must be a JSON object",
            ));
        };
        let role = mobj.get("role").and_then(Value::as_str).unwrap_or("");
        let has_tool_calls = mobj
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
            || mobj.get("function_call").is_some_and(|v| !v.is_null());
        match mobj.get("content") {
            Some(Value::String(s)) => {
                if s.is_empty() && !has_tool_calls && role != "tool" {
                    return Err(bad_request_json(
                        "invalid_value",
                        Some("messages"),
                        "message content must not be empty without tool_calls",
                    ));
                }
            }
            Some(Value::Array(parts)) => validate_content_blocks(parts, "messages", has_tool_calls)?,
            Some(Value::Null) | None => {
                if !has_tool_calls {
                    return Err(bad_request_json(
                        "invalid_value",
                        Some("messages"),
                        "message content must not be null without tool_calls",
                    ));
                }
            }
            _ => {
                return Err(bad_request_json(
                    "invalid_value",
                    Some("messages"),
                    "message content must be a string or content block array",
                ));
            }
        }
    }
    Ok(())
}

fn validate_anthropic_messages(obj: &Map<String, Value>) -> Result<(), Vec<u8>> {
    require_non_empty_model(obj)?;
    if let Some(Value::Array(sys_blocks)) = obj.get("system") {
        validate_content_blocks(sys_blocks, "system", false)?;
    }
    let Some(msgs) = obj.get("messages").and_then(Value::as_array) else {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("messages"),
            "Missing or empty required parameter: 'messages'.",
        ));
    };
    if msgs.is_empty() {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("messages"),
            "Missing or empty required parameter: 'messages'.",
        ));
    }
    for msg in msgs {
        let Some(mobj) = msg.as_object() else {
            return Err(bad_request_json(
                "invalid_value",
                Some("messages"),
                "each message must be a JSON object",
            ));
        };
        match mobj.get("content") {
            Some(Value::String(s)) => {
                if s.is_empty() {
                    return Err(bad_request_json(
                        "invalid_value",
                        Some("messages"),
                        "text content blocks must be non-empty",
                    ));
                }
            }
            Some(Value::Array(blocks)) => validate_content_blocks(blocks, "messages", false)?,
            _ => {
                return Err(bad_request_json(
                    "invalid_value",
                    Some("messages"),
                    "message content must be a non-empty string or content block array",
                ));
            }
        }
    }
    Ok(())
}

fn validate_gemini_generate_content(path: &str, obj: &Map<String, Value>) -> Result<(), Vec<u8>> {
    let before_action = path
        .strip_suffix(":generateContent")
        .or_else(|| path.strip_suffix(":streamGenerateContent"))
        .unwrap_or("");
    let model_seg = before_action.rsplit_once("/models/").map(|(_, m)| m).unwrap_or("");
    if model_seg.replace("%20", "").trim().is_empty() || model_seg.contains('/') {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("model"),
            "Missing or empty Gemini model in URL path.",
        ));
    }
    if let Some(sys_parts) = obj
        .get("systemInstruction")
        .and_then(|s| s.get("parts"))
        .and_then(Value::as_array)
    {
        validate_gemini_parts(sys_parts, "systemInstruction")?;
    }
    let Some(contents) = obj.get("contents").and_then(Value::as_array) else {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("contents"),
            "Missing or empty required parameter: 'contents'.",
        ));
    };
    if contents.is_empty() {
        return Err(bad_request_json(
            "missing_required_parameter",
            Some("contents"),
            "Missing or empty required parameter: 'contents'.",
        ));
    }
    for entry in contents {
        let Some(eobj) = entry.as_object() else {
            return Err(bad_request_json(
                "invalid_value",
                Some("contents"),
                "each content entry must be a JSON object",
            ));
        };
        let Some(parts) = eobj.get("parts").and_then(Value::as_array) else {
            return Err(bad_request_json(
                "invalid_value",
                Some("contents"),
                "each content entry must include a non-empty 'parts' array",
            ));
        };
        validate_gemini_parts(parts, "contents")?;
    }
    Ok(())
}

fn validate_gemini_parts(parts: &[Value], param: &str) -> Result<(), Vec<u8>> {
    if parts.is_empty() {
        return Err(bad_request_json(
            "invalid_value",
            Some(param),
            "parts array must not be empty",
        ));
    }
    for part in parts {
        let Some(pobj) = part.as_object() else {
            return Err(bad_request_json(
                "invalid_value",
                Some(param),
                "each part must be a JSON object",
            ));
        };
        if pobj.is_empty() {
            return Err(bad_request_json(
                "invalid_value",
                Some(param),
                "part object must not be empty",
            ));
        }
        if pobj.get("text").and_then(Value::as_str).is_some_and(str::is_empty) {
            return Err(bad_request_json(
                "invalid_value",
                Some(param),
                "text part must not be empty",
            ));
        }
    }
    Ok(())
}

pub fn read_http_request(stream: &mut TcpStream) -> std::io::Result<ParsedHttpRequest> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(&mut *stream);
    let mut req_line = String::new();
    let n = reader.read_line(&mut req_line)?;
    if n == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "empty request"));
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let path = target.split('?').next().unwrap_or("").to_string();

    let mut headers = Vec::new();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.trim_end_matches(['\r', '\n']).split_once(':') {
            let name = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if name == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.push((name, val));
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }
    Ok(ParsedHttpRequest { method, target, path, headers, body })
}

pub fn write_http_response(stream: &mut TcpStream, status_line: &str, content_type: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

pub fn write_bad_request(stream: &mut TcpStream, err_body: &[u8]) {
    write_http_response(stream, "400 Bad Request", "application/json", err_body);
}

pub type JsonHandler = Box<dyn Fn(&str, &Value) -> Value + Send + Sync>;

/// Reusable strict loopback JSON provider mock for desktop-server integration tests.
pub struct StrictJsonMock {
    pub base_url: String,
    seen: Arc<Mutex<Vec<(String, Value)>>>,
}

impl StrictJsonMock {
    pub fn start(handler: JsonHandler) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (seen_cl, handler) = (Arc::clone(&seen), Arc::new(handler));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (h, s_inner) = (Arc::clone(&handler), Arc::clone(&seen_cl));
                std::thread::spawn(move || {
                    let Ok(req) = read_http_request(&mut stream) else {
                        return;
                    };
                    if let Err(err_body) = validate_provider_http_request(&req.method, &req.target, &req.body) {
                        write_bad_request(&mut stream, &err_body);
                        return;
                    }
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    s_inner.lock().unwrap().push((req.path.clone(), body.clone()));
                    let bytes = serde_json::to_vec(&h(&req.path, &body)).unwrap();
                    write_http_response(&mut stream, "200 OK", "application/json", &bytes);
                });
            }
        });
        Self { base_url: format!("http://{addr}"), seen }
    }

    pub fn captured(&self) -> Vec<(String, Value)> {
        self.seen.lock().unwrap().clone()
    }
}
