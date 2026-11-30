use super::*;

#[test]
fn sse_parser_handles_bom_crlf_names_multiline_and_drops_unterminated() {
    let evs = sse_events("\u{FEFF}event: a\r\ndata: {\"x\":\r\ndata: 1}\r\n\r\n: comment\n\ndata: [DONE]\n\ndata: cut");
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0].0.as_deref(), Some("a"));
    assert_eq!(evs[0].1, "{\"x\":\n1}");
    assert_eq!(evs[1].1, "[DONE]");
}

#[test]
fn only_official_host_or_loopback_is_allowed() {
    let ok = |u: &str| chatgpt_base_allowed(&validate_base_url(u).unwrap());
    for u in [
        "https://api.openai.com", "https://api.openai.com/v1", "https://api.openai.com/v1/responses",
        "http://127.0.0.1:9", "http://127.0.0.1:9/v1", "http://127.0.0.1:9/v1/responses",
    ] {
        assert!(ok(u), "{u}");
    }
    for u in [
        "https://proxy.example", "https://api.openai.com.evil.example", "https://api.openai.com/evil/prefix",
        "http://localhost:9", "http://[::1]:9", "http://127.0.0.1:9/evil",
    ] {
        assert!(!ok(u), "{u}");
    }
}

#[test]
fn http_errors_carry_code_param_and_hint_but_no_secret_or_raw_text() {
    let mk = |kind, status, msg: &str, body: &[u8]| describe_http_error(
        TransportError { kind, status: Some(status), message: msg.into(), raw_body: Some(body.to_vec()) },
        "tok-123",
    );
    let e = mk(TransportErrorKind::RateLimit, 429, "x", br#"{"error":{"code":"subscription_sharing_usage_limit_exceeded","param":"model","message":"tok-123 partial-leak"}}"#);
    assert!(e.message.contains("subscription_sharing_usage_limit_exceeded") && e.message.contains("(param model)") && e.message.contains("Usage"));
    assert!(!e.message.contains("tok-123") && !e.message.contains("partial-leak"));
    let e = mk(TransportErrorKind::HttpStatus, 400, "HTTP 400: raw-leak", br#"{"error":{"code":"invalid_request_error","param":"tools","message":"partial-tok-leak"}}"#);
    assert_eq!(e.message, "HTTP 400 invalid_request_error (param tools)");
    let e = mk(TransportErrorKind::Auth, 401, "x", br#"{"detail":"raw-detail-leak"}"#);
    assert!(e.message.contains("sign in again") && !e.message.contains("raw-detail-leak"));
    let e = mk(TransportErrorKind::HttpStatus, 502, "HTTP 502: raw-html-leak", b"<html>raw-html-leak</html>");
    assert_eq!(e.message, "HTTP 502");
}
#[test]
fn admission_gate_rejects_empty_or_blank_user_turn_while_serializer_stays_panic_free() {
    for txt in ["", "   \n\t "] {
        let req = ModelRequest { model: "gpt-6.2-sol".into(), system: Some("sys".into()), messages: vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: txt.into() }] }], tools: Vec::new(), max_tokens: 1024, reasoning_effort: None };
        let err = crate::admission::admit_model_request(&req).expect_err("empty user turn must fail locally at admission");
        assert!(err.kind == TransportErrorKind::Config && err.message.contains("no input messages"), "{err}");
        let wire: Value = serde_json::from_slice(&serialize_responses_request(&req).expect("serializer stays panic-free")).unwrap();
        assert!(wire["input"].as_array().is_some());
    }
}

#[test]
fn serialize_encodes_image_with_non_blank_text_and_drops_blank_text_part() {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    let img = crate::vision::build_image_block("image/png", &png).unwrap();
    let req = ModelRequest {
        model: "gpt-6.2-sol".into(),
        system: None,
        messages: vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text { text: "   \n\t ".into() }, img],
        }],
        tools: Vec::new(),
        max_tokens: 512,
        reasoning_effort: None,
    };
    let bytes = serialize_responses_request(&req).unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    let parts = v["input"][0]["content"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["type"], "input_image");
}
