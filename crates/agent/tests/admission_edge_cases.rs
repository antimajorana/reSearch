//! Targeted H2 edge-case regression tests covering gaps not covered in `admission_and_attempts`:
//! 1. `Role::User` with only non-content blocks (`Thinking` / `RedactedThinking` / `Other`) fails
//!    admission across all transports while F14c image-only user turns still pass.
//! 2. `resume_agent_loop` cleanly rehydrates sessions whose prior `EndTurn` assistant message had
//!    whitespace-only text (both same-provider and cross-provider) without failing admission.
//! 3. Pre-cancelled verifier (`verify_full_solution_cancellable`, `review_step`,
//!    `run_solve_verifier_loop`) and strategist (`consult_strategist_cancellable`) write zero
//!    ledger events and make zero transport calls.

#[allow(dead_code)]
mod support;

use agent::strategist::consult_strategist_cancellable;
use agent::transport::{
    CancelToken, ContentBlock, Message, ModelRequest, ProviderKind, Role, Transport, TransportError,
    TransportErrorKind, TransportInfo,
};
use agent::verifier_loop::{run_solve_verifier_loop, SolveVerifierConfig, SolveVerifierRunCtx};
use agent::verifier_tools::{CheckRunnerBinding, IsolatedPythonWorker, IsolatedWorkerFactory};
use agent::verifiers::{review_step, verify_full_solution_cancellable};
use agent::vision::encode_base64;
use agent::{
    admit_and_prepare, resume_agent_loop, run_agent_loop, AnthropicConfig, AnthropicTransport,
    BearerSource, ChatGptConfig, ChatGptTransport, GeminiConfig, GeminiTransport, NoopSink,
    OpenAiConfig, OpenAiTransport, ResumeConfig, SecretKey, SessionOutcome, DEFAULT_MAX_TOKENS,
    DEFAULT_MAX_TURNS,
};
use ledger::Ledger;
use research_tools::solve_exprs::CheckCanonicalizer;
use research_tools::solve_model::RoleModel;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;
use support::{default_cfg, make_router, make_transport, ok_msg, MockApprover, MockEpoch, MockServer, TempDir};
use tools::Approver;

struct StaticBearer(String);
impl BearerSource for StaticBearer {
    fn bearer(&self) -> Result<SecretKey, TransportError> {
        SecretKey::new(self.0.clone())
    }
}

struct StubFactory;
impl IsolatedWorkerFactory for StubFactory {
    fn spawn_isolated_python_worker(
        &self,
        _session: &str,
        _purpose: &str,
    ) -> Result<Box<dyn IsolatedPythonWorker>, String> {
        Err("factory should not be called when pre-cancelled".into())
    }

    fn check_runner(&self, _session: &str) -> Result<CheckRunnerBinding, String> {
        Err("check_runner should not be called when pre-cancelled".into())
    }

    fn check_canonicalizer(&self, _session: &str) -> Result<Arc<dyn CheckCanonicalizer>, String> {
        Err("check_canonicalizer should not be called when pre-cancelled".into())
    }
}

struct PanicTransport;
impl Transport for PanicTransport {
    fn info(&self) -> TransportInfo {
        TransportInfo {
            provider: "anthropic-messages",
            endpoint: "http://127.0.0.1:0/never".into(),
            api_key_env: "NONE".into(),
        }
    }

    fn prepare_request(&self, _req: &ModelRequest) -> Result<agent::PreparedRequest, TransportError> {
        panic!("pre-cancelled call must not prepare transport request");
    }

    fn send_prepared(&self, _p: &agent::PreparedRequest) -> Result<agent::ModelResponse, TransportError> {
        panic!("pre-cancelled call must not send transport request");
    }
}

#[test]
fn non_payload_user_blocks_fail_admission_while_f14c_image_only_passes_all_transports() {
    let key = || SecretKey::new("sk-test-admission-edge-123456".to_string()).unwrap();
    let ant = AnthropicTransport::new(AnthropicConfig::default(), key(), "TEST").unwrap();
    let oai = OpenAiTransport::new(OpenAiConfig::default(), Some(key()), "TEST").unwrap();
    let gem = GeminiTransport::new(GeminiConfig::default(), key(), "TEST").unwrap();
    let cg = ChatGptTransport::new(
        ChatGptConfig {
            base_url: "http://127.0.0.1:9".into(),
            connect_timeout: Duration::from_secs(1),
            request_timeout: Duration::from_secs(1),
        },
        Arc::new(StaticBearer("cg-token-test-123456".into())),
    )
    .unwrap();

    let transports: Vec<(&str, &dyn Transport)> = vec![
        ("claude-sonnet-4-6", &ant),
        ("gpt-4o", &oai),
        ("gemini-2.5-flash", &gem),
        ("gpt-5.4", &cg),
    ];

    for (model, tr) in &transports {
        for bad_block in [
            ContentBlock::Thinking { thinking: "hidden".into(), signature: Some("sig".into()) },
            ContentBlock::Other {
                block_type: "custom".into(),
                raw: json!({ "type": "custom" }),
            },
        ] {
            let req = ModelRequest {
                model: (*model).into(),
                system: None,
                messages: vec![Message { role: Role::User, content: vec![bad_block] }],
                tools: Vec::new(),
                max_tokens: 256,
                reasoning_effort: None,
            };
            let err = admit_and_prepare(*tr, &req)
                .expect_err("non-payload user block must fail admission before transport");
            assert_eq!(err.kind, TransportErrorKind::Config, "{model}: {err}");
        }

        // F14c image-only user turn (valid 1x1 PNG header) must succeed on all vision-capable transports.
        let png_b64 = encode_base64(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde");
        let ok_req = ModelRequest {
            model: (*model).into(),
            system: Some("sys".into()),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentBlock::Image {
                    media_type: "image/png".into(),
                    data_base64: png_b64,
                }],
            }],
            tools: Vec::new(),
            max_tokens: 256,
            reasoning_effort: None,
        };
        let prep = admit_and_prepare(*tr, &ok_req).expect("image-only user turn must pass admission");
        let wire = String::from_utf8(prep.body).unwrap();
        assert!(
            wire.contains("image") || wire.contains("input_image") || wire.contains("inlineData"),
            "{model}: missing encoded image in {wire}"
        );
    }
}

#[test]
fn resume_rehydrates_blank_end_turn_assistant_message_cleanly_same_and_cross_provider() {
    let tmp = TempDir::new("resume-blank-assistant");
    let ledger = Ledger::open(&tmp.path).unwrap();
    let sid = "s-blank-endturn";
    let router = make_router(
        &tmp.path,
        sid,
        Arc::new(MockApprover::new(false)),
        Arc::new(MockEpoch::new(1, true)),
        Arc::new(AtomicUsize::new(0)),
    );

    let srv0 = MockServer::start(vec![ok_msg(
        "msg_blank",
        "end_turn",
        json!([{ "type": "text", "text": "   \n\t " }]),
    )]);
    let tr0 = make_transport(srv0.base_url.clone(), "sk-ant-test-123456");
    let mut sink0 = NoopSink;
    let out0 = run_agent_loop(&tr0, &router, &ledger, &default_cfg("First question", true), &mut sink0).unwrap();
    assert!(matches!(out0, SessionOutcome::Completed { .. }));
    srv0.finish();

    // 1. Same-provider resume (Anthropic -> Anthropic)
    let ant_reply = serde_json::to_vec(&json!({
        "id": "msg_resumed_ant",
        "type": "message",
        "role": "assistant",
        "model": "claude-haiku-4-5",
        "stop_reason": "end_turn",
        "content": [{ "type": "text", "text": "Same-provider resume ok." }],
        "usage": { "input_tokens": 12, "output_tokens": 6 }
    }))
    .unwrap();
    let srv1 = MockServer::start(vec![("200 OK", ant_reply)]);
    let tr1 = AnthropicTransport::new(
        AnthropicConfig { base_url: srv1.base_url.clone(), ..AnthropicConfig::default() },
        SecretKey::new("sk-ant-test-123456".into()).unwrap(),
        "TEST",
    )
    .unwrap();
    let mut sink1 = NoopSink;
    let out1 = resume_agent_loop(
        &tr1,
        &router,
        &ledger,
        &ResumeConfig {
            prompt: "Follow-up same provider".into(),
            model_requested: "haiku".into(),
            model: "claude-haiku-4-5".into(),
            system_prompt: None,
            max_turns: DEFAULT_MAX_TURNS,
            max_tokens: DEFAULT_MAX_TOKENS,
            containment: "test".into(),
            contained: true,
            reasoning_effort: None,
        },
        &mut sink1,
    )
    .expect("same-provider resume must skip blank EndTurn and succeed");
    assert!(matches!(out1, SessionOutcome::Completed { .. }));
    let wire1: Value = serde_json::from_slice(&srv1.requests_received()[0]).unwrap();
    assert!(!wire1.to_string().contains("   \\n\\t "), "blank assistant text leaked: {wire1}");
    srv1.finish();

    // 2. Cross-provider resume (Anthropic -> OpenAI)
    let oai_reply = serde_json::to_vec(&json!({
        "id": "chatcmpl_resumed",
        "model": "gpt-4.1-mini",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "Cross-provider resume ok." },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 15, "completion_tokens": 6 }
    }))
    .unwrap();
    let srv2 = MockServer::start(vec![("200 OK", oai_reply)]);
    let tr2 = OpenAiTransport::new(
        OpenAiConfig {
            provider: ProviderKind::OpenAi,
            base_url: srv2.base_url.clone(),
            ..OpenAiConfig::default()
        },
        Some(SecretKey::new("sk-oai-test-123456".into()).unwrap()),
        "TEST",
    )
    .unwrap();
    let mut sink2 = NoopSink;
    let out2 = resume_agent_loop(
        &tr2,
        &router,
        &ledger,
        &ResumeConfig {
            prompt: "Follow-up cross provider".into(),
            model_requested: "gpt-4.1-mini".into(),
            model: "gpt-4.1-mini".into(),
            system_prompt: None,
            max_turns: DEFAULT_MAX_TURNS,
            max_tokens: DEFAULT_MAX_TOKENS,
            containment: "test".into(),
            contained: true,
            reasoning_effort: None,
        },
        &mut sink2,
    )
    .expect("cross-provider resume must skip blank EndTurn and succeed");
    assert!(matches!(out2, SessionOutcome::Completed { .. }));
    srv2.finish();
}

#[test]
fn pre_cancelled_verifier_and_strategist_write_zero_ledger_events() {
    let tmp = TempDir::new("precancel-verifier-strategist");
    let ledger = Ledger::open(&tmp.path).unwrap();
    let env = Arc::new(ResearchEnv::new(&tmp.path));
    let sid = "s-precancel-helpers";
    let seed = [
        ("session.start", 1, json!({ "route": "api", "prompt": "Solve x=1", "model": "claude-haiku-4-5" })),
        (
            "proof.entry",
            1,
            json!({
                "entry_id": "e-1",
                "entry_type": "assumption",
                "summary": "x = 1",
                "details": "Assume x = 1.",
                "depends_on": []
            }),
        ),
        (
            "solve.setup",
            1,
            json!({
                "problem_statement": "Solve x=1",
                "conventions": "",
                "done_criteria": [{ "id": "c1", "kind": "derivation", "description": "Find x" }],
                "solver_role": { "provider": "anthropic", "model": "claude-haiku-4-5" },
                "verifier_role": { "provider": "anthropic", "model": "claude-haiku-4-5" }
            }),
        ),
    ];
    let refs: Vec<(&str, u32, &Value)> = seed.iter().map(|(k, v, p)| (*k, *v, p)).collect();
    ledger.append_new_session(sid, &refs).unwrap();
    let before_count = ledger.read_session(sid).unwrap().len();

    let cancel = CancelToken::new();
    cancel.cancel();

    let err_full = verify_full_solution_cancellable(
        &PanicTransport,
        &ledger,
        &env,
        sid,
        "claude-haiku-4-5",
        Some(&cancel),
    )
    .unwrap_err();
    assert!(err_full.contains("cancelled"), "{err_full}");

    let err_step = review_step(&PanicTransport, &ledger, &env, sid, "e-1", "claude-haiku-4-5", &cancel).unwrap_err();
    assert!(err_step.contains("cancelled"), "{err_step}");

    let err_strat = consult_strategist_cancellable(
        &PanicTransport,
        &ledger,
        sid,
        "What next?",
        "claude-haiku-4-5",
        Some(&cancel),
    )
    .unwrap_err();
    assert!(err_strat.contains("cancelled"), "{err_strat}");

    let factory: Arc<dyn IsolatedWorkerFactory> = Arc::new(StubFactory);
    let cfg = SolveVerifierConfig::new(RoleModel {
        provider: "anthropic".into(),
        model: "claude-haiku-4-5".into(),
    });
    let ctx = SolveVerifierRunCtx {
        transport: &PanicTransport,
        ledger: &ledger,
        env,
        session: sid,
        config: &cfg,
        approver: Arc::new(MockApprover::new(false)) as Arc<dyn Approver>,
        factory: &factory,
        cancel: Some(&cancel),
    };
    let err_loop = run_solve_verifier_loop(&ctx, &["e-1".to_string()]).unwrap_err();
    assert!(err_loop.contains("cancelled"), "{err_loop}");

    // Also test pre-cancelled `verify_full_solution_cancellable` fails cleanly via `PanicTransport`
    let err_full_check = verify_full_solution_cancellable(
        &PanicTransport,
        &ledger,
        &ResearchEnv::new(&tmp.path),
        sid,
        "claude-haiku-4-5",
        Some(&cancel),
    )
    .unwrap_err();
    assert!(err_full_check.contains("cancelled"), "{err_full_check}");

    let after = ledger.read_session(sid).unwrap();
    assert_eq!(
        after.len(),
        before_count,
        "pre-cancelled verifier/strategist calls must write zero ledger events; got {:?}",
        after[before_count..].iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
    ledger.verify_session(sid).unwrap();
}
