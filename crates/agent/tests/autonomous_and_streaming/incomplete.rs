use super::*;

#[test]
fn incomplete_reviews_do_not_trigger_rewrites_or_receive_credit() {
    for reply in ["I need more time.", r#"{"verdict":"accepted"}"#, r#"{"verdict":"rejected","summary":" "}"#] {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        let env = Arc::new(ResearchEnv::new(&data));
        let mut reg = Registry::new();
        register_research_tools(&mut reg, env.clone());
        let session = "s-incomplete";
        let router = Router::new(reg, research_policy(), Ledger::open(&data).unwrap(), session, Arc::new(DenyAsk));
        let ledger = Ledger::open(&data).unwrap();
        let solver = MockTransport::new("anthropic-messages", vec![anthropic_text_reply("s1", "Two.")]);
        let verifier = MockTransport::new("anthropic-messages", vec![anthropic_text_reply("v1", reply)]);
        let roles = AutonomousRoles { verifier: Some((&verifier, "claude-haiku-4-5")), ..Default::default() };
        let cfg = AgentConfig {
            prompt: "What is one plus one?".into(),
            model_requested: "claude-haiku-4-5".into(),
            model: "claude-haiku-4-5".into(),
            system_prompt: RESEARCH_SYSTEM_PROMPT.into(),
            max_turns: 8,
            max_tokens: DEFAULT_MAX_TOKENS,
            containment: "test".into(),
            contained: false,
            reasoning_effort: None,
        };
        let auto_cfg = AutonomousConfig {
            guardrails: GuardrailConfig { verification_mode: true, ..Default::default() },
            max_verification_rounds: 3,
            ..Default::default()
        };
        let mut sink = RecordingSink::default();
        let out = run_autonomous_research_loop(
            &solver, &roles, &router, &ledger, &env, &cfg, &auto_cfg, None, &mut sink,
        ).unwrap();
        assert_eq!(out, SessionOutcome::Completed { turns: 1, stop_reason: "completed_unverified".into() });
        assert_eq!(solver.seen_requests().len(), 1);
        assert_eq!(verifier.seen_requests().len(), 1);
        let events = ledger.read_session(session).unwrap();
        assert!(events.iter().any(|e| e.kind == "verifier.incomplete"));
        assert!(events.iter().any(|e| e.kind == "guardrail.warning" && e.payload["review_incomplete"] == true));
        assert!(!events.iter().any(|e| matches!(e.kind.as_str(), "proof.verification" | "autonomous.feedback")));
        ledger.verify_session(session).unwrap();
    }
}
