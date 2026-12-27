//! Exercise the real ChatGPT Responses transport, Solve loop and view on every OS.
//! Only the login and provider endpoint are replaced by local fixtures.

use super::*;
use agent::{BearerSource, ChatGptConfig, ChatGptTransport, NoopSink, SecretKey, SolveLoopConfig};
use desktop_server::solve_view::build_solve_view;
use std::sync::Arc;
use tools::{builtin, ApprovalReply, ApprovalRequest, Approver, Registry, Router};

struct TestConnection;

struct Guided(agent::solve_prompts::GuidedSolveTurn);
impl agent::SolveHostHooks for Guided {
    fn guided_turn(&self) -> Option<&agent::solve_prompts::GuidedSolveTurn> {
        Some(&self.0)
    }
}

impl BearerSource for TestConnection {
    fn bearer(&self) -> Result<SecretKey, agent::TransportError> {
        SecretKey::new("loopback-test-only".into())
    }
}

impl Approver for TestConnection {
    fn decide(&self, _: &ApprovalRequest) -> ApprovalReply {
        panic!("this text-only response should not call any tools")
    }
}

fn stream(id: &str, answer: &str) -> MockReply {
    let message = json!({
        "type":"message", "role":"assistant", "status":"completed",
        "content":[{"type":"output_text","text":answer}]
    });
    let events = [
        json!({"type":"response.output_text.delta", "delta":"partial"}),
        json!({"type":"response.output_item.done", "item":message}),
        json!({"type":"response.completed", "response":{
            "id":id, "model":"gpt-test-sol", "status":"completed", "output":[message],
            "usage":{"input_tokens":10, "output_tokens":10}
        }}),
    ];
    let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    MockReply {
        status: 200,
        content_type: "text/event-stream",
        body: body.into_bytes(),
    }
}

#[test]
fn chatgpt_solve_displays_completed_text_once_and_resumes_with_the_question() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-solve-chatgpt";
    let mut setup = setup_payload();
    setup["statement"] = json!("Evaluate the sum of two ones.");
    setup["roles"]["solver"] = json!({"provider":"chatgpt","model":"gpt-test-sol"});
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_STARTED, 1, &json!({"origin":"new"}))
        .unwrap();
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &setup)
        .unwrap();
    let answer = "The sum is $2$.";
    let question = "Can you check this by subtraction?";
    let explanation = "Subtracting one from two leaves one.";
    let mock = MockHttp::start(vec![
        stream("resp_a", answer),
        stream("resp_b", explanation),
        stream(
            "resp_c",
            "We can try counting or subtraction. Which would you like?",
        ),
    ]);
    let transport = ChatGptTransport::new(
        ChatGptConfig {
            base_url: mock.base_url.clone(),
            ..Default::default()
        },
        Arc::new(TestConnection),
    )
    .unwrap();
    let mut registry = Registry::new();
    registry.register(builtin::ledger_note_def(), builtin::ledger_note_handler());
    let router = Router::new(
        registry,
        builtin::default_policy(),
        Ledger::open(tmp.path()).unwrap(),
        sid,
        Arc::new(TestConnection),
    )
    .with_tool_profile("solve/1");
    let mut cfg = SolveLoopConfig {
        model_requested: "gpt-test-sol".into(),
        model: "gpt-test-sol".into(),
        max_tokens: 4096,
        reasoning_effort: None,
        containment: "test".into(),
        contained: true,
        prompt: String::new(),
        run_id: None,
        context_window_chars: 400_000,
        brief_budget_chars: 16000,
        extra_prompt_sections: vec![],
        env: Arc::new(research_tools::ResearchEnv::new(tmp.path())),
        solve_gate: None,
        canonicalizer: None,
        worker_runtime: None,
        hooks: None,
        human: None,
        cancel: None,
    };
    agent::run_solve_loop(&transport, &router, &ledger, &cfg, &mut NoopSink).unwrap();
    ledger
        .append_with_hash(
            sid,
            event_kinds::NOTE,
            1,
            &json!({"source":"solve_continue", "text":question}),
        )
        .unwrap();
    cfg.prompt = question.into();
    agent::resume_solve_loop(&transport, &router, &ledger, &cfg, &mut NoopSink).unwrap();
    let events = ledger.read_session(sid).unwrap();
    let view = build_solve_view(&events, false, json!({}), json!({}), true);
    let replies = view["solver_replies"].as_array().unwrap();
    assert_eq!(replies.len(), 2, "{view}");
    assert_eq!(replies[0]["text"], answer);
    assert_eq!(replies[1]["question"], question);
    assert_eq!(replies[1]["text"], explanation);
    assert!(view["done"].is_null());
    let req = events
        .iter()
        .rev()
        .find(|e| e.kind == "model.request")
        .unwrap();
    let body = ledger
        .get_blob(req.payload["raw_blob"].as_str().unwrap())
        .unwrap();
    let wire: Value = serde_json::from_slice(&body).unwrap();
    let text = wire["input"][0]["content"].as_str().unwrap();
    assert!(text.contains(answer) && text.contains(question));
    assert!(wire["instructions"]
        .as_str()
        .unwrap()
        .contains("self-contained worked solution"));

    let guided = Guided(agent::solve_prompts::GuidedSolveTurn {
        action: "approaches",
        message: "Show me two ways to compute the sum.".into(),
    });
    setup["work_together"] = json!(true);
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &setup)
        .unwrap();
    cfg.hooks = Some(&guided);
    cfg.prompt.clear();
    agent::resume_solve_loop(&transport, &router, &ledger, &cfg, &mut NoopSink).unwrap();
    let events = ledger.read_session(sid).unwrap();
    let view = build_solve_view(&events, false, json!({}), json!({}), true);
    assert_eq!(view["solver_replies"][2]["guided_action"], "approaches");
    assert_eq!(view["guidance"]["step_count"], 0);
    assert!(view["done"].is_null());
    let req = events
        .iter()
        .rev()
        .find(|e| e.kind == "model.request")
        .unwrap();
    let body = ledger
        .get_blob(req.payload["raw_blob"].as_str().unwrap())
        .unwrap();
    let wire: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(wire["input"][0]["content"], guided.0.message);
    assert!(wire["instructions"]
        .as_str()
        .unwrap()
        .contains("Compare approaches only"));
    assert!(wire["tools"].is_null() || wire["tools"] == json!([]));
    mock.finish();
}
