//! Resume entry point for the autonomous Research loop (split from `autonomous.rs`).

use super::{drive_autonomous_rounds, AutonomousConfig, AutonomousRoles, RESEARCH_SYSTEM_PROMPT};
use crate::admission::{admit_and_normalize_messages, admit_turn_inputs, is_cancelled_before_admission};
use crate::guardrails::build_research_system_prompt;
use crate::resume::{rehydrate_history, ResumeConfig};
use crate::resume_profile::{insert_tool_profile, verify_router_for_resume};
use crate::runner::{tool_defs_json, Audit, EventSink, SessionOutcome};
use crate::transport::{CancelToken, ContentBlock, Message, ProviderKind, Role, Transport};
use ledger::Ledger;
use research_tools::ResearchEnv;
use serde_json::json;
use tools::Router;

#[allow(clippy::too_many_arguments)]
pub fn resume_autonomous_research_loop(
    solver_transport: &dyn Transport,
    roles: &AutonomousRoles<'_>,
    router: &Router,
    ledger: &Ledger,
    env: &ResearchEnv,
    cfg: &ResumeConfig,
    auto_cfg: &AutonomousConfig,
    cancel: Option<&CancelToken>,
    sink: &mut dyn EventSink,
) -> Result<SessionOutcome, String> {
    if is_cancelled_before_admission(cancel) {
        return Ok(SessionOutcome::Aborted { turns: 0, reason: "cancelled before admission".into() });
    }
    let model = admit_turn_inputs(&cfg.model, cfg.max_turns, cfg.max_tokens, &cfg.prompt)?;

    let session = router.session();
    let defs = router.registry().defs();
    let policy_version = router.policy().version.as_str();
    let (inspection, events) =
        verify_router_for_resume(ledger, router).map_err(|e| e.to_string())?;

    let info = solver_transport.info();
    let target_provider = ProviderKind::parse(info.provider)?;
    let mut messages = rehydrate_history(ledger, &events, target_provider).map_err(|e| e.to_string())?;
    let current_content: Vec<_> = auto_cfg.project_context.iter().chain(std::iter::once(&cfg.prompt))
        .map(|text| ContentBlock::Text { text: text.clone() }).collect();
    if let Some(last) = messages.last_mut().filter(|m| m.role == Role::User) {
        last.content.extend(current_content);
    } else {
        messages.push(Message { role: Role::User, content: current_content });
    }
    admit_and_normalize_messages(&mut messages).map_err(|e| e.to_string())?;

    let base_sys = cfg.system_prompt.as_deref().unwrap_or(&inspection.system_prompt);
    let mut system_prompt = if base_sys == crate::runner::DEFAULT_SYSTEM_PROMPT {
        build_research_system_prompt(RESEARCH_SYSTEM_PROMPT, &auto_cfg.guardrails)?
    } else {
        base_sys.to_string()
    };
    if let Some(dcfg) = roles.delegation.as_ref() {
        if !system_prompt.contains("Orchestrator -> Worker Delegation:") {
            let sec = crate::delegate::format_delegation_prompt_section(dcfg);
            if !sec.is_empty() {
                system_prompt.push_str("\n\n");
                system_prompt.push_str(&sec);
            }
        }
    }
    crate::guardrails::upsert_pinned_conventions_in_prompt(
        &mut system_prompt,
        auto_cfg.guardrails.pinned_conventions.as_deref(),
    )?;
    if roles.human.is_some() {
        crate::interaction::upsert_interactive_prompt_section(
            &mut system_prompt,
            auto_cfg.interactive_plan_mode,
            auto_cfg.pause_after_explore,
        );
    }
    if is_cancelled_before_admission(cancel) {
        return Ok(SessionOutcome::Aborted { turns: 0, reason: "cancelled before admission".into() });
    }

    let mut audit = Audit { ledger, session, sink, last_seq: inspection.resumed_from_seq };
    let mut resume_payload = json!({
        "route": "api",
        "provenance": "in-core loop, full provenance",
        "leg": inspection.leg,
        "resumed_from_seq": inspection.resumed_from_seq,
        "prior_outcome": inspection.prior_outcome,
        "start_turn": inspection.start_turn,
        "provider": info.provider,
        "endpoint": info.endpoint,
        "api_key_env": info.api_key_env,
        "model_requested": cfg.model_requested,
        "model": model,
        "prompt": cfg.prompt,
        "project_context": auto_cfg.project_context,
        "workspace_revision": env.workspace_root.as_deref().and_then(crate::workspace_revision),
        "system_prompt": system_prompt,
        "max_turns": cfg.max_turns,
        "max_tokens": cfg.max_tokens,
        "max_tokens_sent": crate::transport::sends_output_cap(info.provider),
        "policy_version": policy_version,
        "containment": cfg.containment,
        "contained": cfg.contained,
        "verification_mode": auto_cfg.guardrails.verification_mode,
        "calculation_mode": auto_cfg.guardrails.calculation_mode,
        "use_strategist": auto_cfg.use_strategist,
        "interactive_plan_mode": auto_cfg.interactive_plan_mode,
        "pause_after_explore": auto_cfg.pause_after_explore,
        "pinned_conventions": auto_cfg.guardrails.pinned_conventions,
        "history_messages": messages.len(),
        "tool_defs": tool_defs_json(&defs),
    });
    insert_tool_profile(&mut resume_payload, router, &events);
    audit.emit("session.resume", resume_payload)?;

    drive_autonomous_rounds(
        solver_transport,
        roles,
        router,
        env,
        &mut audit,
        &model,
        &system_prompt,
        cfg.max_turns,
        cfg.max_tokens,
        cfg.reasoning_effort.as_deref(),
        inspection.start_turn,
        messages,
        auto_cfg,
        cancel,
    )
}
