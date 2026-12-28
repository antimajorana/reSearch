//! Checkpoint persistence, brief loading, pause emission, and prompt/leg helpers for `solve_loop`.

use super::{SolveLoopConfig, SOLVE_CALLER};
use crate::resume_brief::build_resume_brief;
use crate::runner::{tool_defs_json, Audit, SessionOutcome};
use crate::transport::{ContentBlock, Message, ToolSpec, Transport, TransportError};
use ledger::{sha256_hex, Event};
use research_tools::run_budget::{count_model_calls, RunScope};
use research_tools::solve_checkpoint::SolveCheckpoint;
use research_tools::solve_gates::{emit_solve_paused, PauseTrigger};
use research_tools::solve_model::{event_kinds, PauseReason, SolveSetup};
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::PROFILE_SOLVE_V1;
use serde_json::{json, Value};
use tools::Router;

const RESUME_MODE_BRIEF: &str = "brief";

pub(super) fn validate_solve_cfg(router: &Router, cfg: &SolveLoopConfig<'_>) -> Result<String, String> {
    let model = crate::admission::admit_turn_limits_and_model(&cfg.model, 1, cfg.max_tokens)?;
    if let Some(p) = router.tool_profile() {
        if p != PROFILE_SOLVE_V1 {
            return Err(format!(
                "`solve_loop` requires tool_profile `{PROFILE_SOLVE_V1}`, got `{p}`"
            ));
        }
    }
    Ok(model)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_brief_resume(
    audit: &mut Audit<'_>,
    transport: &dyn Transport,
    router: &Router,
    cfg: &SolveLoopConfig<'_>,
    setup: &SolveSetup,
    leg: u32,
    run_id: &str,
    brief: &str,
    brief_sha256: &str,
    repair_round: bool,
) -> Result<ledger::AppendedEvent, String> {
    let info = transport.info();
    let defs = router.registry().defs();
    let max_turns = cfg.max_leg_turns(setup);
    let prompt_val = if cfg.guided().is_none() && cfg.prompt.trim().is_empty() {
        brief
    } else {
        cfg.prompt.trim()
    };
    let mut payload = json!({
        "route": if info.provider == "antigravity" { "antigravity" } else { "api" },
        "provenance": if info.provider == "antigravity" { "guided CLI, partial provenance" } else { "in-core loop, full provenance" },
        "provider": info.provider,
        "endpoint": info.endpoint,
        "api_key_env": info.api_key_env,
        "model_requested": cfg.model_requested,
        "model": cfg.model.trim(),
        "prompt": prompt_val,
        "max_turns": max_turns,
        "max_tokens": cfg.max_tokens,
        "max_tokens_sent": crate::transport::sends_output_cap(info.provider),
        "policy_version": router.policy().version.as_str(),
        "tool_profile": PROFILE_SOLVE_V1,
        "resume_mode": RESUME_MODE_BRIEF,
        "brief_sha256": brief_sha256,
        "leg": leg,
        "run_id": run_id,
        "caller": SOLVE_CALLER,
        "tool_defs": if cfg.guided().is_some() { vec![] } else { tool_defs_json(&defs) },
        "guided_action": cfg.guided().map(|g| g.action),
    });
    if repair_round {
        // An auto checkpoint inside the D6 repair round keeps the fold's "Done with open items".
        payload["repair_round"] = json!(true);
    }
    audit.emit("session.resume", payload)
}

pub(super) fn write_checkpoint(
    audit: &mut Audit<'_>,
    events: &[Event],
    leg: u32,
    reason: &str,
    budget_chars: usize,
) -> Result<(String, String), String> {
    let upto_seq = events.last().map_or(audit.last_seq, |e| e.seq);
    let brief = build_resume_brief(events, upto_seq, budget_chars);
    let brief_sha256 = sha256_hex(brief.as_bytes());
    let brief_blob = audit.put_blob(brief.as_bytes())?;
    let cp = SolveCheckpoint::from_events(events);
    audit.emit(
        event_kinds::SOLVE_CHECKPOINT,
        json!({
            "leg": leg,
            "upto_seq": upto_seq,
            "brief_blob": brief_blob,
            "raw_blob": brief_blob,
            "brief_sha256": brief_sha256,
            "reason": reason,
            "proved_step_ids": cp.proved_step_ids,
            "blocked_steps": cp.blocked_steps,
            "open_leaf_step_ids": cp.open_leaf_step_ids,
            "frontier_step_ids": cp.frontier_step_ids,
            "node_states": cp.node_states,
        }),
    )?;
    Ok((brief, brief_sha256))
}

fn is_checkpoint_lifecycle_only(events: &[Event], upto_seq: u64) -> bool {
    events.iter().filter(|e| e.seq > upto_seq).all(|e| {
        matches!(
            e.kind.as_str(),
            event_kinds::SOLVE_CHECKPOINT | event_kinds::SOLVE_PAUSED | "model.error"
        )
    })
}

pub(super) fn preview_or_load_brief(
    ledger: &ledger::Ledger,
    state: &SolveState,
    events: &[Event],
    last_seq: u64,
    budget_chars: usize,
) -> (String, Option<String>) {
    match &state.last_checkpoint {
        Some(cp) if cp.upto_seq == last_seq || is_checkpoint_lifecycle_only(events, cp.upto_seq) => {
            let loaded = ledger
                .get_blob(&cp.brief_blob)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_else(|| build_resume_brief(events, cp.upto_seq, budget_chars));
            (loaded, Some(cp.brief_sha256.clone()))
        }
        _ => (build_resume_brief(events, last_seq, budget_chars), None),
    }
}

pub(super) fn compose_resume_user_msg(brief: String, prompt: &str) -> String {
    if prompt.trim().is_empty() {
        brief
    } else {
        format!("{brief}\n\n## User Continuation Note\n{}", prompt.trim())
    }
}

pub(super) fn pause_on_transport(
    audit: &mut Audit<'_>,
    leg: u32,
    turn: u32,
    total_turns: u32,
    err: TransportError,
    brief_budget_chars: usize,
) -> Result<SessionOutcome, String> {
    let raw_blob = match &err.raw_body {
        Some(bytes) if !bytes.is_empty() => Some(audit.put_blob(bytes)?),
        _ => None,
    };
    let mut err_payload = json!({
        "turn": turn,
        "kind": err.kind.as_str(),
        "status": err.status,
        "message": err.message,
    });
    if let (Some(h), Some(obj)) = (raw_blob, err_payload.as_object_mut()) {
        obj.insert("raw_blob".into(), json!(h));
    }
    audit.emit("model.error", err_payload)?;
    pause_solve(
        audit,
        leg,
        turn,
        total_turns,
        PauseTrigger {
            reason: PauseReason::TransportError,
            message: err.to_string(),
            open_items: Vec::new(),
        },
        brief_budget_chars,
    )
}

pub(super) fn pause_solve(
    audit: &mut Audit<'_>,
    leg: u32,
    turn: u32,
    turns: u32,
    trigger: PauseTrigger,
    brief_budget_chars: usize,
) -> Result<SessionOutcome, String> {
    let events = audit.ledger.read_session(audit.session).map_err(|e| e.to_string())?;
    let used = u32::try_from(count_model_calls(&events, RunScope::All)).unwrap_or(u32::MAX);
    write_checkpoint(audit, &events, leg, "continue", brief_budget_chars)?;
    emit_solve_paused(audit.ledger, audit.session, &trigger, leg, turn, used)?;
    audit.flush_interleaved()?;
    Ok(SessionOutcome::Paused {
        turns,
        reason: trigger.reason.as_str().to_string(),
    })
}

pub(super) fn estimate_prompt_chars(system: &str, messages: &[Message], tools: &[ToolSpec]) -> usize {
    let mut chars = system.chars().count();
    for m in messages {
        for b in &m.content {
            chars += match b {
                ContentBlock::Text { text } => text.chars().count(),
                ContentBlock::Thinking { thinking, .. } => thinking.chars().count(),
                ContentBlock::RedactedThinking { data } => data.chars().count(),
                ContentBlock::ToolUse { name, input, .. } => {
                    name.chars().count() + input.to_string().chars().count()
                }
                ContentBlock::ToolResult { content, .. } => content.chars().count(),
                ContentBlock::Image { media_type, data_base64 } => {
                    media_type.chars().count() + data_base64.chars().count()
                }
                ContentBlock::Other { raw, .. } => raw.to_string().chars().count(),
            };
        }
    }
    for t in tools {
        chars += t.name.chars().count() + t.description.chars().count();
    }
    chars
}

pub(super) fn latest_leg(events: &[Event]) -> u32 {
    events
        .iter()
        .rev()
        .find_map(|e| e.payload.get("leg").and_then(Value::as_u64))
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(1)
}

pub(super) fn latest_turn(events: &[Event]) -> u32 {
    events
        .iter()
        .rev()
        .find(|e| e.kind == "model.request")
        .and_then(|e| e.payload.get("turn").and_then(Value::as_u64))
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0)
}

pub(super) fn latest_run_id(events: &[Event]) -> Option<String> {
    events
        .iter()
        .rev()
        .find_map(|e| e.payload.get("run_id").and_then(Value::as_str).map(str::to_string))
}
