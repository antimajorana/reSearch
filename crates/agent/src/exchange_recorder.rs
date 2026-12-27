//! Wire options only for the single-recorder exchange. Conversation tools remain optional.
use super::{ContentBlock, ExchangeSpec};
use crate::transport::{ModelResponse, StopReason};
use serde_json::{json, Value};

pub(super) fn require_tool(provider: &str, body: &mut Vec<u8>) -> Result<(), String> {
    let choice = match provider {
        "openai-chat" | "chatgpt-responses" => json!("required"),
        "anthropic-messages" => json!({"type": "any", "disable_parallel_tool_use": true}),
        _ => return Ok(()),
    };
    let mut wire: Value = serde_json::from_slice(body).map_err(|err| err.to_string())?;
    if wire["tools"].as_array().is_some_and(|tools| tools.len() == 1) {
        wire["tool_choice"] = choice;
        if provider == "openai-chat" {
            wire["parallel_tool_calls"] = json!(false);
        }
        *body = serde_json::to_vec(&wire).map_err(|err| err.to_string())?;
    }
    Ok(())
}

// Keep public prose separately from the recorder. Never use it to start a search,
// accept subclaims, link papers, or advance the workflow.
pub(super) fn sharpen_notes(spec: &ExchangeSpec, response: &ModelResponse) -> Option<String> {
    if spec.exchange != "sharpen" || spec.tool.name != "record_idea_brief"
        || !matches!(response.stop_reason, StopReason::EndTurn | StopReason::StopSequence)
    {
        return None;
    }
    let text = response.content.iter().filter_map(|block| match block {
        ContentBlock::Text { text } => Some(text.as_str()),
        _ => None,
    }).collect::<Vec<_>>().join("\n");
    let text = text.trim();
    if text.is_empty() || text.starts_with('{') || text.starts_with("```json") {
        return None;
    }
    let mut clipped = text.chars().take(8_000).collect::<String>();
    if clipped.len() < text.len() {
        clipped.push('…');
    }
    Some(clipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_is_required_on_supported_wires_only() {
        for provider in ["openai-chat", "chatgpt-responses", "anthropic-messages", "ollama-chat"] {
            let mut body = br#"{"tools":[{"name":"record_idea_brief"}]}"#.to_vec();
            require_tool(provider, &mut body).unwrap();
            let wire: Value = serde_json::from_slice(&body).unwrap();
            match provider {
                "anthropic-messages" => assert_eq!(wire["tool_choice"]["type"], "any"),
                "ollama-chat" => assert!(wire.get("tool_choice").is_none()),
                _ => assert_eq!(wire["tool_choice"], "required"),
            }
        }
    }
}
