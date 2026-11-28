//! Regression tests verifying that `desktop-server` fake provider HTTP servers
//! (`common::MockHttp` and `common::StrictJsonMock`) validate incoming provider
//! request payloads and reject invalid requests with HTTP `400 Bad Request`.

mod common;

use common::{raw_http, MockHttp, MockReply, StrictJsonMock};
use serde_json::{json, Value};

fn port_of(base_url: &str) -> u16 {
    base_url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .expect("loopback port")
}

fn post(port: u16, path: &str, body: &Value) -> (u16, Value) {
    let raw = serde_json::to_vec(body).unwrap();
    let (status, _, resp) = raw_http(port, "POST", path, &[("Content-Type", "application/json")], &raw);
    let parsed = serde_json::from_slice(&resp).unwrap_or(Value::Null);
    (status, parsed)
}

#[test]
fn mock_http_rejects_invalid_provider_requests_with_400_and_passes_non_provider_routes() {
    let invalid: Vec<(&str, &str, Value)> = vec![
        (
            "anthropic missing model",
            "/v1/messages",
            json!({ "max_tokens": 64, "messages": [{ "role": "user", "content": "hi" }] }),
        ),
        (
            "anthropic empty messages",
            "/v1/messages",
            json!({ "model": "claude-haiku-4-5", "max_tokens": 64, "messages": [] }),
        ),
        (
            "anthropic empty text block",
            "/v1/messages",
            json!({
                "model": "claude-haiku-4-5",
                "max_tokens": 64,
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "" }] }]
            }),
        ),
        (
            "openai chat empty model",
            "/v1/chat/completions",
            json!({ "model": "", "messages": [{ "role": "user", "content": "hi" }] }),
        ),
        (
            "openai chat empty messages",
            "/v1/chat/completions",
            json!({ "model": "gpt-4.1-mini", "messages": [] }),
        ),
        (
            "openai chat empty content without tool_calls",
            "/v1/chat/completions",
            json!({ "model": "gpt-4.1-mini", "messages": [{ "role": "user", "content": "" }] }),
        ),
        (
            "openai responses missing model",
            "/v1/responses",
            json!({ "input": [{ "role": "user", "content": "hi" }] }),
        ),
        (
            "openai responses empty input",
            "/v1/responses",
            json!({ "model": "gpt-test-sol", "input": [] }),
        ),
        (
            "openai responses empty input_text",
            "/v1/responses",
            json!({
                "model": "gpt-test-sol",
                "input": [{ "role": "user", "content": [{ "type": "input_text", "text": "" }] }]
            }),
        ),
        (
            "gemini empty model path",
            "/v1beta/models/:generateContent",
            json!({ "contents": [{ "role": "user", "parts": [{ "text": "hi" }] }] }),
        ),
        (
            "gemini empty contents",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            json!({ "contents": [] }),
        ),
        (
            "gemini empty text part",
            "/v1beta/models/gemini-2.5-flash:generateContent",
            json!({ "contents": [{ "role": "user", "parts": [{ "text": "" }] }] }),
        ),
    ];

    let total = invalid.len() + 2;
    let replies = (0..total)
        .map(|_| MockReply {
            status: 200,
            content_type: "application/json",
            body: br#"{"ok":true}"#.to_vec(),
        })
        .collect();
    let mock = MockHttp::start(replies);
    let port = port_of(&mock.base_url);

    for (label, path, payload) in &invalid {
        let (status, body) = post(port, path, payload);
        assert_eq!(status, 400, "`{label}` expected 400, got {status}: {body}");
        assert!(
            body["error"]["message"].as_str().is_some_and(|s| !s.is_empty()),
            "`{label}` missing JSON error message: {body}"
        );
    }

    // Valid Anthropic request succeeds with 200.
    let (status, body) = post(
        port,
        "/v1/messages",
        &json!({
            "model": "claude-haiku-4-5",
            "max_tokens": 64,
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hello" }] }]
        }),
    );
    assert_eq!(status, 200, "{body}");

    // Non-provider GET endpoint (e.g. arXiv / models list) bypasses provider body validation.
    let (status, _, _) = raw_http(port, "GET", "/api/query?id_list=2401.00001", &[], b"");
    assert_eq!(status, 200);

    mock.finish();
}

#[test]
fn strict_json_mock_rejects_invalid_requests_without_recording_and_accepts_valid_requests() {
    let mock = StrictJsonMock::start(Box::new(|_path, _body| json!({ "ok": true })));
    let port = port_of(&mock.base_url);

    let (st1, b1) = post(port, "/v1/messages", &json!({ "model": "", "messages": [{ "role": "user", "content": "hi" }] }));
    assert_eq!(st1, 400, "{b1}");

    let (st2, b2) = post(port, "/v1/chat/completions", &json!({ "model": "gpt-4.1", "messages": [] }));
    assert_eq!(st2, 400, "{b2}");

    let (st3, b3) = post(
        port,
        "/v1/responses",
        &json!({ "model": "gpt-test-sol", "input": [{ "role": "assistant", "content": [{ "type": "output_text", "text": "" }] }] }),
    );
    assert_eq!(st3, 400, "{b3}");

    let (st4, b4) = post(
        port,
        "/v1beta/models/gemini-2.5-flash:generateContent",
        &json!({ "contents": [{ "role": "user", "parts": [{ "text": "" }] }] }),
    );
    assert_eq!(st4, 400, "{b4}");

    assert!(mock.captured().is_empty(), "invalid 400 requests must not be passed to handler");

    // Valid assistant tool_calls with content: null passes through.
    let (st_ok, b_ok) = post(
        port,
        "/v1/chat/completions",
        &json!({
            "model": "gpt-4.1-mini",
            "messages": [
                { "role": "user", "content": "run tool" },
                {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{ "id": "call_1", "type": "function", "function": { "name": "sympy_eval", "arguments": "{}" } }]
                }
            ]
        }),
    );
    assert_eq!(st_ok, 200, "{b_ok}");
    assert_eq!(mock.captured().len(), 1);
}
