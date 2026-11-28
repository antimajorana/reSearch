//! Regression tests ensuring local fake provider HTTP servers reject invalid
//! requests with HTTP `400 Bad Request` across OpenAI Responses, OpenAI Chat
//! Completions, Anthropic Messages, and Gemini `generateContent`.

#[allow(dead_code)]
mod support;

use chatgpt_auth::testkit::{MockAuth, Recorded, Reply};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;
use support::strict_fake_validation::validate_provider_http_request;
use support::{ok_msg, MockServer};

fn send_raw(base_url: &str, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("loopback http url");
    let mut stream = TcpStream::connect(addr).expect("connect mock");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    if !body.is_empty() {
        stream.write_all(body).unwrap();
    }
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("http header split");
    let head = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("http status");
    let parsed = serde_json::from_slice(&raw[split + 4..]).unwrap_or(Value::Null);
    (status, parsed)
}

fn post_json(base_url: &str, path: &str, payload: &Value) -> (u16, Value) {
    send_raw(base_url, "POST", path, &serde_json::to_vec(payload).unwrap())
}

#[test]
fn mock_server_rejects_anthropic_invalid_requests_with_400() {
    let invalid_cases = vec![
        ("missing model", json!({ "max_tokens": 64, "messages": [{ "role": "user", "content": "hi" }] })),
        ("empty model", json!({ "model": "", "max_tokens": 64, "messages": [{ "role": "user", "content": "hi" }] })),
        ("whitespace model", json!({ "model": "   ", "max_tokens": 64, "messages": [{ "role": "user", "content": "hi" }] })),
        ("missing messages", json!({ "model": "claude-haiku-4-5", "max_tokens": 64 })),
        ("empty messages", json!({ "model": "claude-haiku-4-5", "max_tokens": 64, "messages": [] })),
        (
            "empty text block",
            json!({
                "model": "claude-haiku-4-5",
                "max_tokens": 64,
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "" }] }]
            }),
        ),
        (
            "empty string content",
            json!({
                "model": "claude-haiku-4-5",
                "max_tokens": 64,
                "messages": [{ "role": "user", "content": "" }]
            }),
        ),
    ];

    let total = invalid_cases.len() + 1;
    let replies = (0..total)
        .map(|i| ok_msg("m_ok", "end_turn", json!([{ "type": "text", "text": format!("ok-{i}") }])))
        .collect();
    let srv = MockServer::start(replies);

    for (label, payload) in &invalid_cases {
        let (status, body) = post_json(&srv.base_url, "/v1/messages", payload);
        assert_eq!(status, 400, "anthropic `{label}` should return 400, got {status}: {body}");
        assert!(body["error"]["message"].as_str().is_some_and(|s| !s.is_empty()), "{label}: {body}");
    }

    let valid = json!({
        "model": "claude-haiku-4-5",
        "max_tokens": 64,
        "messages": [
            { "role": "user", "content": [{ "type": "text", "text": "hi" }] },
            { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "is_error": false, "content": "" }] }
        ]
    });
    let (status, _) = post_json(&srv.base_url, "/v1/messages", &valid);
    assert_eq!(status, 200);
    srv.finish();
}

#[test]
fn mock_server_rejects_openai_chat_invalid_requests_with_400() {
    let invalid_cases = vec![
        ("missing model", json!({ "messages": [{ "role": "user", "content": "hi" }] })),
        ("empty model", json!({ "model": "", "messages": [{ "role": "user", "content": "hi" }] })),
        ("empty messages", json!({ "model": "gpt-4.1-mini", "messages": [] })),
        ("empty user content", json!({ "model": "gpt-4.1-mini", "messages": [{ "role": "user", "content": "" }] })),
        (
            "empty assistant content without tool_calls",
            json!({ "model": "gpt-4.1-mini", "messages": [{ "role": "assistant", "content": "" }] }),
        ),
        (
            "empty text content block",
            json!({
                "model": "gpt-4.1-mini",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "" }] }]
            }),
        ),
    ];

    let ok_oai = || {
        (
            "200 OK",
            serde_json::to_vec(&json!({
                "id": "chatcmpl_1",
                "model": "gpt-4.1-mini",
                "choices": [{ "index": 0, "message": { "role": "assistant", "content": "ok" }, "finish_reason": "stop" }]
            }))
            .unwrap(),
        )
    };
    let replies = (0..invalid_cases.len() + 1).map(|_| ok_oai()).collect();
    let srv = MockServer::start(replies);

    for (label, payload) in &invalid_cases {
        let (status, body) = post_json(&srv.base_url, "/v1/chat/completions", payload);
        assert_eq!(status, 400, "openai chat `{label}` should return 400, got {status}: {body}");
        assert!(body["error"]["message"].as_str().is_some_and(|s| !s.is_empty()), "{label}: {body}");
    }

    // Valid: assistant with tool_calls + null content, followed by tool result (even with empty string output).
    let valid = json!({
        "model": "gpt-4.1-mini",
        "messages": [
            { "role": "user", "content": "hi" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [{ "id": "call_1", "type": "function", "function": { "name": "noop", "arguments": "{}" } }]
            },
            { "role": "tool", "tool_call_id": "call_1", "content": "" }
        ]
    });
    let (status, _) = post_json(&srv.base_url, "/v1/chat/completions", &valid);
    assert_eq!(status, 200);
    srv.finish();
}

#[test]
fn mock_server_rejects_openai_responses_invalid_requests_with_400() {
    let srv = MockAuth::start(Arc::new(|r: &Recorded| {
        if let Err(body) = validate_provider_http_request(&r.method, &r.path, r.body.as_bytes()) {
            return Reply { status: 400, content_type: "application/json", body };
        }
        Reply::json(200, &json!({ "id": "resp_ok", "status": "completed" }))
    }));

    let invalid_cases = vec![
        ("missing model", json!({ "input": [{ "role": "user", "content": "hi" }] })),
        ("empty model", json!({ "model": "", "input": [{ "role": "user", "content": "hi" }] })),
        ("missing input", json!({ "model": "gpt-test-sol" })),
        ("empty input array", json!({ "model": "gpt-test-sol", "input": [] })),
        ("empty input string", json!({ "model": "gpt-test-sol", "input": "" })),
        (
            "empty message string content",
            json!({ "model": "gpt-test-sol", "input": [{ "role": "user", "content": "" }] }),
        ),
        (
            "empty input_text block",
            json!({
                "model": "gpt-test-sol",
                "input": [{ "role": "user", "content": [{ "type": "input_text", "text": "" }] }]
            }),
        ),
        (
            "empty output_text block",
            json!({
                "model": "gpt-test-sol",
                "input": [{ "role": "assistant", "content": [{ "type": "output_text", "text": "" }] }]
            }),
        ),
    ];

    for (label, payload) in &invalid_cases {
        let (status, body) = post_json(&srv.base, "/v1/responses", payload);
        assert_eq!(status, 400, "responses `{label}` should return 400, got {status}: {body}");
        assert!(body["error"]["message"].as_str().is_some_and(|s| !s.is_empty()), "{label}: {body}");
    }

    let valid = json!({
        "model": "gpt-test-sol",
        "input": [
            { "role": "user", "content": "Compute 1+1" },
            { "type": "function_call", "call_id": "c1", "name": "sympy_eval", "arguments": "{}" },
            { "type": "function_call_output", "call_id": "c1", "output": "" }
        ]
    });
    let (status, _) = post_json(&srv.base, "/v1/responses", &valid);
    assert_eq!(status, 200);
}

#[test]
fn mock_server_rejects_gemini_invalid_requests_with_400_and_skips_non_provider_paths() {
    let ok_gemini = || {
        (
            "200 OK",
            serde_json::to_vec(&json!({
                "responseId": "r1",
                "modelVersion": "gemini-2.5-flash",
                "candidates": [{ "content": { "role": "model", "parts": [{ "text": "ok" }] }, "finishReason": "STOP" }]
            }))
            .unwrap(),
        )
    };

    let cases: Vec<(&str, &str, Value, u16)> = vec![
        (
            "empty model in path",
            "/v1beta/models/:generateContent",
            json!({ "contents": [{ "role": "user", "parts": [{ "text": "hi" }] }] }),
            400,
        ),
        (
            "missing contents",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            json!({}),
            400,
        ),
        (
            "empty contents",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            json!({ "contents": [] }),
            400,
        ),
        (
            "empty text part",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            json!({ "contents": [{ "role": "user", "parts": [{ "text": "" }] }] }),
            400,
        ),
        (
            "valid gemini request",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            json!({
                "contents": [
                    { "role": "user", "parts": [{ "text": "hi" }] },
                    { "role": "model", "parts": [{ "functionCall": { "id": "f1", "name": "note", "args": {} } }] }
                ]
            }),
            200,
        ),
    ];

    let replies = (0..cases.len() + 1).map(|_| ok_gemini()).collect();
    let srv = MockServer::start(replies);

    for (label, path, payload, expected) in &cases {
        let (status, body) = post_json(&srv.base_url, path, payload);
        assert_eq!(status, *expected, "gemini `{label}`: got {status}, body={body}");
        if *expected == 400 {
            assert!(body["error"]["message"].as_str().is_some_and(|s| !s.is_empty()), "{label}: {body}");
        }
    }

    // Non-provider endpoint (e.g. GET /v1/models) passes through untouched.
    let (status, _) = send_raw(&srv.base_url, "GET", "/v1/models", b"");
    assert_eq!(status, 200);
    srv.finish();
}
