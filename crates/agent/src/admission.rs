//! Single provider-agnostic pre-step admission gate for model turns and requests.
//!
//! Normalizes and validates configuration, prompt/message non-emptiness, and
//! assistant/user tool-step pairing once BEFORE any ledger session opens or
//! provider transport/CLI runs.

use crate::http::config_err;
use crate::transport::{
    CancelToken, ContentBlock, Message, ModelRequest, PreparedRequest, Role, Transport, TransportError,
};
use std::collections::HashSet;

/// Returns `true` when `cancel` was already triggered before turn/session admission.
pub fn is_cancelled_before_admission(cancel: Option<&CancelToken>) -> bool {
    cancel.is_some_and(CancelToken::is_cancelled)
}

/// Validates and normalizes loop-level inputs that take an explicit user prompt
/// before opening a session or emitting any ledger event.
///
/// Returns the trimmed, non-empty model identifier.
pub fn admit_turn_inputs(
    model: &str,
    max_turns: u32,
    max_tokens: u32,
    prompt: &str,
) -> Result<String, String> {
    let trimmed_model = admit_turn_limits_and_model(model, max_turns, max_tokens)?;
    if prompt.trim().is_empty() {
        return Err("prompt must not be empty".into());
    }
    Ok(trimmed_model)
}

/// Validates and normalizes `max_turns`, `max_tokens`, and `model` for callers
/// (such as Solve fresh/brief-resume) whose effective first user turn may be
/// synthesized from problem setup or a frozen resume brief before admission.
pub fn admit_turn_limits_and_model(
    model: &str,
    max_turns: u32,
    max_tokens: u32,
) -> Result<String, String> {
    if max_turns == 0 {
        return Err("max_turns must be >= 1".into());
    }
    if max_tokens == 0 {
        return Err("max_tokens must be >= 1".into());
    }
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err("model name is empty".into());
    }
    Ok(trimmed.to_string())
}

/// Validates and normalizes an outgoing [`ModelRequest`] cleanly, returning a
/// normalized copy without touching any provider transport.
pub fn admit_model_request(req: &ModelRequest) -> Result<ModelRequest, TransportError> {
    let mut normalized = req.clone();
    admit_model_request_in_place(&mut normalized)?;
    Ok(normalized)
}

/// Validates and normalizes an outgoing [`ModelRequest`] in place before
/// `prepare_request` or ledger step emission.
pub fn admit_model_request_in_place(req: &mut ModelRequest) -> Result<(), TransportError> {
    let trimmed_model = req.model.trim().to_string();
    if trimmed_model.is_empty() {
        return Err(config_err("model name is empty"));
    }
    req.model = trimmed_model;

    if req.max_tokens == 0 {
        return Err(config_err("max_tokens must be >= 1"));
    }

    admit_and_normalize_messages(&mut req.messages)
}

/// Validates and normalizes outgoing request inputs, then invokes `transport.prepare_request`.
pub fn admit_and_prepare(
    transport: &dyn Transport,
    req: &ModelRequest,
) -> Result<PreparedRequest, TransportError> {
    let normalized = admit_model_request(req)?;
    transport.prepare_request(&normalized)
}

/// Validates and normalizes an outgoing conversation message slice:
/// - drops whitespace-only `ContentBlock::Text` blocks;
/// - ensures non-empty messages, at least one valid user turn, and non-empty
///   substantive content on every message (text, image, tool_result, etc.);
/// - enforces strict `Assistant(ToolUse)` <-> `User(ToolResult)` step pairing.
pub fn admit_and_normalize_messages(messages: &mut Vec<Message>) -> Result<(), TransportError> {
    if messages.is_empty() {
        return Err(config_err("request has no input messages"));
    }

    let last_idx = messages.len() - 1;
    let mut saw_user = false;
    let mut open_tool_ids: Option<Vec<String>> = None;

    for (idx, msg) in messages.iter_mut().enumerate() {
        msg.content.retain(|block| {
            !matches!(block, ContentBlock::Text { text } if text.trim().is_empty())
        });
        let has_user_payload = msg.content.iter().any(|b| {
            matches!(
                b,
                ContentBlock::Text { .. }
                    | ContentBlock::Image { .. }
                    | ContentBlock::ToolResult { .. }
                    | ContentBlock::ToolUse { .. }
            )
        });
        if msg.content.is_empty() || (msg.role == Role::User && !has_user_payload) {
            let reason = if msg.role == Role::User && idx == last_idx {
                "request has no input messages"
            } else if msg.role == Role::User {
                "request contains an empty user message"
            } else {
                "request contains an empty assistant message"
            };
            return Err(config_err(reason));
        }

        match msg.role {
            Role::Assistant => {
                if let Some(pending) = &open_tool_ids {
                    return Err(config_err(format!(
                        "assistant turn at message {} arrived while tool_use id(s) `{}` were still unanswered",
                        idx,
                        pending.join(", ")
                    )));
                }
                let mut seen_ids = HashSet::new();
                let mut declared = Vec::new();
                for block in &msg.content {
                    match block {
                        ContentBlock::ToolResult { .. } => {
                            return Err(config_err(
                                "assistant message cannot contain tool_result blocks",
                            ));
                        }
                        ContentBlock::ToolUse { id, name, .. } => {
                            if id.trim().is_empty() || name.trim().is_empty() {
                                return Err(config_err(
                                    "assistant tool_use block must have non-empty id and name",
                                ));
                            }
                            if !seen_ids.insert(id.as_str()) {
                                return Err(config_err(format!(
                                    "assistant turn contains duplicate tool_use id `{id}`"
                                )));
                            }
                            declared.push(id.clone());
                        }
                        _ => {}
                    }
                }
                if !declared.is_empty() {
                    if idx == last_idx {
                        return Err(config_err(format!(
                            "trailing assistant turn has unanswered tool_use id(s): {}",
                            declared.join(", ")
                        )));
                    }
                    open_tool_ids = Some(declared);
                }
            }
            Role::User => {
                saw_user = true;
                let mut result_ids = Vec::new();
                let mut seen_results = HashSet::new();
                for block in &msg.content {
                    match block {
                        ContentBlock::ToolUse { .. } => {
                            return Err(config_err(
                                "user message cannot contain tool_use blocks",
                            ));
                        }
                        ContentBlock::ToolResult { tool_use_id, .. } => {
                            if tool_use_id.trim().is_empty() {
                                return Err(config_err(
                                    "tool_result block must have non-empty tool_use_id",
                                ));
                            }
                            if !seen_results.insert(tool_use_id.as_str()) {
                                return Err(config_err(format!(
                                    "duplicate tool_result for tool_use_id `{tool_use_id}`"
                                )));
                            }
                            result_ids.push(tool_use_id.as_str());
                        }
                        _ => {}
                    }
                }
                match open_tool_ids.take() {
                    Some(expected) => {
                        let expected_set: HashSet<&str> = expected.iter().map(String::as_str).collect();
                        for got in &result_ids {
                            if !expected_set.contains(got) {
                                return Err(config_err(format!(
                                    "tool_result references unknown or non-preceding tool_use_id `{got}`"
                                )));
                            }
                        }
                        for exp in &expected {
                            if !seen_results.contains(exp.as_str()) {
                                return Err(config_err(format!(
                                    "missing tool_result for tool_use_id `{exp}`"
                                )));
                            }
                        }
                    }
                    None if !result_ids.is_empty() => {
                        return Err(config_err(format!(
                            "user message contains tool_result `{}` without preceding assistant tool_use",
                            result_ids[0]
                        )));
                    }
                    None => {}
                }
            }
        }
    }

    if !saw_user {
        return Err(config_err("request has no input messages"));
    }
    Ok(())
}

/// Validates and normalizes `cfg` + outgoing messages together for callers about
/// to open a new session or leg.
pub fn admit_initial_turn(
    model: &str,
    max_turns: u32,
    max_tokens: u32,
    prompt: &str,
    messages: &mut Vec<Message>,
) -> Result<String, String> {
    let trimmed_model = admit_turn_inputs(model, max_turns, max_tokens, prompt)?;
    admit_and_normalize_messages(messages).map_err(|e| e.to_string())?;
    Ok(trimmed_model)
}
