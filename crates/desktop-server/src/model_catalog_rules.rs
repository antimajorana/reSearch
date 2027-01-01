//! Provider short labels, bundled offline fallback model lists, effort-suffix
//! normalization, and wire-honest reasoning-effort rules per provider.

use agent::ProviderKind;
use serde_json::{json, Value};

pub const EFFORT_SLOTS: [(&str, &str); 5] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra High"),
    ("max", "Max"),
];

/// Short display label for a provider ID in compact picker UIs.
pub fn short_provider_label(provider_id: &str) -> &str {
    match provider_id {
        "chatgpt" => "ChatGPT",
        "claude-cli" => "Claude Code",
        "antigravity" => "Antigravity",
        "codex-cli" => "Codex",
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        "gemini" => "Gemini",
        "ollama" => "Ollama",
        other => other,
    }
}

/// Bundled offline fallback models when a live provider fetch fails and no cached list exists.
pub fn bundled_fallback_models(p: ProviderKind) -> Vec<(&'static str, &'static str)> {
    match p {
        ProviderKind::ChatGpt => vec![
            ("gpt-6.2-astra", "Astra 6.2"),
            ("gpt-6.2-sol", "Sol 6.2"),
            ("gpt-6.1-terra", "Terra 6.1"),
        ],
        ProviderKind::Anthropic => vec![
            ("claude-fable-5-2", "Claude Fable 5.2"),
            ("claude-opus-5-5", "Claude Opus 5.5"),
            ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            ("claude-haiku-4-5", "Claude Haiku 4.5"),
        ],
        ProviderKind::OpenAi => vec![
            ("gpt-5.4", "GPT-5.4"),
            ("gpt-4.1", "GPT-4.1"),
            ("gpt-4.1-mini", "GPT-4.1 Mini"),
            ("o4-mini", "o4-mini"),
        ],
        ProviderKind::Gemini => vec![
            ("gemini-2.5-pro", "Gemini 2.5 Pro"),
            ("gemini-2.5-flash", "Gemini 2.5 Flash"),
        ],
        ProviderKind::Ollama => vec![(p.default_model(), p.default_model())],
    }
}

pub fn split_effort_suffix(id: &str) -> Option<(&str, &'static str)> {
    let lower = id.to_ascii_lowercase();
    for &(slot, _) in &EFFORT_SLOTS {
        let suffix_len = slot.len() + 1;
        if lower.len() > suffix_len
            && lower.ends_with(slot)
            && lower.as_bytes()[lower.len() - suffix_len] == b'-'
        {
            return Some((&id[..id.len() - suffix_len], slot));
        }
    }
    None
}

fn strip_ci_suffix<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() >= suffix.len() {
        let cut = s.len() - suffix.len();
        if s.is_char_boundary(cut) && s[cut..].eq_ignore_ascii_case(suffix) {
            return Some(&s[..cut]);
        }
    }
    None
}

pub fn clean_label(provider_id: &str, raw_label: &str, collapsed_effort: bool) -> String {
    let mut s = raw_label.trim();
    loop {
        let mut changed = false;
        for tag in ["(built-in list)", "(latest)"] {
            if let Some(rest) = strip_ci_suffix(s, tag) {
                s = rest.trim_end();
                changed = true;
            }
        }
        if collapsed_effort {
            for tag in [
                "(low)",
                "(medium)",
                "(high)",
                "(xhigh)",
                "(extra high)",
                "(max)",
            ] {
                if let Some(rest) = strip_ci_suffix(s, tag) {
                    s = rest.trim_end();
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    if matches!(provider_id, "anthropic" | "claude-cli")
        && s.len() > 7
        && s.is_char_boundary(7)
        && s[..7].eq_ignore_ascii_case("claude ")
    {
        let trimmed = s[7..].trim();
        if !trimmed.is_empty() {
            s = trimmed;
        }
    }
    if s.is_empty() {
        raw_label.trim().to_string()
    } else {
        s.to_string()
    }
}

pub fn effort_entry(id: &str, label: &str) -> Value {
    json!({ "id": id, "label": label })
}

pub fn wire_efforts(provider_id: &str, base_id: &str) -> Vec<Value> {
    let b = base_id.trim().to_ascii_lowercase();
    let def = || effort_entry("", "Default");
    let low = || effort_entry("low", "Low");
    let med = || effort_entry("medium", "Medium");
    let high = || effort_entry("high", "High");
    let xhigh = || effort_entry("xhigh", "Extra High");
    let max = || effort_entry("max", "Max");

    match provider_id {
        "chatgpt" => {
            if b == "gpt-4"
                || b.starts_with("gpt-4-")
                || b.contains("gpt-4o")
                || b.contains("gpt-4.1")
                || b.contains("gpt-3.5")
            {
                vec![def()]
            } else {
                vec![def(), low(), med(), high(), xhigh()]
            }
        }
        "openai" => {
            let is_o_reasoning = b == "o1"
                || b.starts_with("o1-")
                || b == "o3"
                || b.starts_with("o3-")
                || b == "o4"
                || b.starts_with("o4-");
            if is_o_reasoning || b.starts_with("gpt-5") || b.starts_with("gpt-6") {
                vec![def(), low(), med(), high()]
            } else {
                vec![def()]
            }
        }
        "anthropic" => {
            if b.starts_with("claude-3-haiku") {
                vec![def()]
            } else {
                vec![def(), low(), med(), high(), max()]
            }
        }
        "claude-cli" => {
            if b.contains("haiku") {
                vec![def(), low(), med(), high()]
            } else {
                vec![def(), low(), med(), high(), xhigh(), max()]
            }
        }
        "gemini" => vec![def(), low(), med(), high()],
        "antigravity" | "ollama" => vec![def()],
        _ => vec![def()],
    }
}
