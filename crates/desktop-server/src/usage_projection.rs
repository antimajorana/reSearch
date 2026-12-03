//! Pure incremental [`SessionUsageProjection`] (`H3`).
//!
//! Accumulates per-event usage calls, tokens, title signals, mode, and `last_ts_ms` purely
//! from ledger events. Any session metadata defaults (`meta.route`, `meta.default_provider`,
//! `meta.default_model`, `meta.title`, `meta.allow_model_title`, `meta.created_ms`) are applied
//! cleanly *after* retrieving the cached projection.

use agent::usage::extract_usage;
use ledger::{Event, SessionProjection};
use research_tools::paper_key::Mode;
use research_tools::run_budget::{cli_tool_generation_id, is_housekeeping_cli_tool};
use research_tools::solve_model::event_kinds;
use research_tools::tool_profile::{
    MARKER_IDEA_STARTED, MARKER_INVESTIGATION_HANDOFF, MARKER_INVESTIGATION_STARTED,
    MARKER_SOLVE_STARTED,
};
use serde_json::Value;

use crate::state::{SessionMeta, ANTIGRAVITY_ROUTE, CLAUDE_CLI_ROUTE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawUsageCall {
    pub ts_ms: i64,
    pub explicit_provider: Option<String>,
    pub explicit_model: Option<String>,
    pub calls: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub fully_known: bool,
    pub is_cli_fallback: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedCall {
    pub ts_ms: i64,
    pub provider: String,
    pub model: String,
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub has_tokens: bool,
    pub fully_reported: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionUsageProjection {
    pub last_ts_ms: Option<i64>,
    pub mode: Mode,
    first_reading_title: Option<String>,
    first_model_title: Option<String>,
    latest_paper_source_id: Option<Value>,
    ingested_sources: Vec<(Value, Option<String>)>,
    latest_solve_setup_statement: Option<String>,
    first_turn_prompt_clipped: Option<String>,
    cur_provider: Option<String>,
    cur_model: Option<String>,
    req_provider: Option<String>,
    req_model: Option<String>,
    turn_had_response: bool,
    cli_turn: bool,
    cli_tool_uses: u64,
    cli_tool_last_ts_ms: Option<i64>,
    last_cli_gen_id: Option<String>,
    raw_calls: Vec<RawUsageCall>,
}

impl Default for SessionUsageProjection {
    fn default() -> Self {
        Self {
            last_ts_ms: None,
            mode: Mode::Research,
            first_reading_title: None,
            first_model_title: None,
            latest_paper_source_id: None,
            ingested_sources: Vec::new(),
            latest_solve_setup_statement: None,
            first_turn_prompt_clipped: None,
            cur_provider: None,
            cur_model: None,
            req_provider: None,
            req_model: None,
            turn_had_response: false,
            cli_turn: false,
            cli_tool_uses: 0,
            cli_tool_last_ts_ms: None,
            last_cli_gen_id: None,
            raw_calls: Vec::new(),
        }
    }
}

impl SessionProjection for SessionUsageProjection {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, ev: &Event) {
        self.last_ts_ms = Some(ev.ts_ms);
        let p = &ev.payload;
        match ev.kind.as_str() {
            MARKER_INVESTIGATION_STARTED => self.mode = Mode::Investigate,
            MARKER_INVESTIGATION_HANDOFF => self.mode = Mode::Research,
            MARKER_IDEA_STARTED => self.mode = Mode::Explore,
            MARKER_SOLVE_STARTED => self.mode = Mode::Solve,
            "investigation.summary" | "investigation.map" => {
                if self.first_reading_title.is_none() {
                    if let Some(title) = p["title"].as_str().filter(|s| !s.trim().is_empty()) {
                        self.first_reading_title = Some(clip_title(title, 80));
                    }
                }
            }
            "investigation.paper" => {
                self.latest_paper_source_id = Some(p["source_id"].clone());
            }
            "source.ingested" => {
                let label = crate::investigation_title::source_label(p);
                self.ingested_sources.push((p["source_id"].clone(), label));
            }
            k if k == agent::runner::SESSION_TITLE_EVENT => {
                if self.first_model_title.is_none() {
                    if let Some(title) = p["title"].as_str().filter(|s| !s.trim().is_empty()) {
                        self.first_model_title = Some(title.to_string());
                    }
                }
            }
            event_kinds::SOLVE_SETUP => {
                if let Some(stmt) = p["statement"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    self.latest_solve_setup_statement = Some(stmt.to_string());
                }
            }
            // `verifier.cli_start` opens a CLI verifier turn in its `verifier:<sid>-vrf` audit session.
            "session.start" | "session.resume" | "verifier.cli_start" => {
                self.flush_inflight_cli_calls();
                if self.first_turn_prompt_clipped.is_none() {
                    if let Some(prompt) = p["prompt"].as_str() {
                        self.first_turn_prompt_clipped = Some(clip_title(prompt, 52));
                    }
                }
                self.req_provider = None;
                self.req_model = None;
                self.turn_had_response = false;
                self.cli_turn = non_empty(p, &["route"])
                    .is_some_and(|r| matches!(r, "antigravity" | "claude-code-cli"));
                self.cli_tool_uses = 0;
                self.cli_tool_last_ts_ms = None;
                self.last_cli_gen_id = None;
                if let Some(prov) = non_empty(p, &["provider"]) {
                    self.cur_provider = Some(normalize_provider(prov));
                } else if let Some(r) = non_empty(p, &["route"]).filter(|r| is_subscription_cli_route(r)) {
                    self.cur_provider = Some(normalize_provider(r));
                }
                if let Some(m) = non_empty(p, &["model", "model_requested"]) {
                    self.cur_model = Some(m.to_string());
                }
            }
            "cli.init" => {
                if let Some(m) = non_empty(p, &["model"]) {
                    self.cur_model = Some(m.to_string());
                }
            }
            "model.tool_use" if self.cli_turn => {
                if is_housekeeping_cli_tool(p) {
                    return;
                }
                if let Some(gid) = cli_tool_generation_id(p) {
                    if self.last_cli_gen_id.as_deref() == Some(gid) {
                        return;
                    }
                    self.last_cli_gen_id = Some(gid.to_string());
                } else {
                    self.last_cli_gen_id = None;
                }
                self.cli_tool_uses = self.cli_tool_uses.saturating_add(1);
                self.cli_tool_last_ts_ms = Some(ev.ts_ms);
            }
            // An in-core API verifier records one `verifier.request` per provider call here, the
            // run budget's unit; a CLI verifier (`audit_session`) is folded from its own session.
            "verifier.request" if p.get("audit_session").is_none() => {
                let (prov, model) = (non_empty(p, &["provider"]).map(normalize_provider), non_empty(p, &["model"]));
                self.raw_calls.push(parse_raw_call(ev.ts_ms, prov, model.map(str::to_string), 1, &Value::Null, false));
            }
            "model.request" => {
                self.req_provider = non_empty(p, &["provider"]).map(normalize_provider);
                self.req_model = non_empty(p, &["model"]).map(str::to_string);
            }
            "model.error" => {
                self.req_provider = None;
                self.req_model = None;
            }
            "session.abort" | "session.end" => {
                self.flush_inflight_cli_calls();
                self.req_provider = None;
                self.req_model = None;
            }
            "model.attempt" => {
                let is_retry = p.get("outcome").and_then(Value::as_str) == Some("retried");
                let explicit_provider = non_empty(p, &["provider"])
                    .map(normalize_provider)
                    .or_else(|| {
                        non_empty(p, &["route"])
                            .filter(|r| is_subscription_cli_route(r))
                            .map(normalize_provider)
                    })
                    .or_else(|| {
                        if is_retry {
                            self.req_provider.clone()
                        } else {
                            self.req_provider.take()
                        }
                    })
                    .or_else(|| self.cur_provider.clone());
                let explicit_model = non_empty(p, &["used_model", "model"])
                    .map(str::to_string)
                    .or_else(|| {
                        if is_retry {
                            self.req_model.clone()
                        } else {
                            self.req_model.take()
                        }
                    })
                    .or_else(|| self.cur_model.clone());
                if !is_retry {
                    self.req_provider = None;
                    self.req_model = None;
                }
                self.raw_calls.push(parse_raw_call(
                    ev.ts_ms,
                    explicit_provider,
                    explicit_model,
                    1,
                    p,
                    false,
                ));
            }
            "model.response" => {
                let explicit_provider = non_empty(p, &["provider"])
                    .map(normalize_provider)
                    .or_else(|| {
                        non_empty(p, &["route"])
                            .filter(|r| is_subscription_cli_route(r))
                            .map(normalize_provider)
                    })
                    .or_else(|| self.req_provider.take())
                    .or_else(|| self.cur_provider.clone());
                let explicit_model = non_empty(p, &["used_model", "model"])
                    .map(str::to_string)
                    .or_else(|| self.req_model.take())
                    .or_else(|| self.cur_model.clone());
                self.req_provider = None;
                self.req_model = None;
                self.turn_had_response = true;
                self.cli_tool_uses = 0;
                self.cli_tool_last_ts_ms = None;
                self.last_cli_gen_id = None;
                self.raw_calls.push(parse_raw_call(
                    ev.ts_ms,
                    explicit_provider,
                    explicit_model,
                    1,
                    p,
                    false,
                ));
            }
            "cli.result" if !self.turn_had_response => {
                if let Some(ref cur_prov) = self.cur_provider {
                    if !is_subscription_cli_route(cur_prov) {
                        self.cli_tool_uses = 0;
                        self.cli_tool_last_ts_ms = None;
                        self.last_cli_gen_id = None;
                        return;
                    }
                }
                let num_turns = p
                    .get("num_turns")
                    .and_then(Value::as_u64)
                    .filter(|&n| n > 0)
                    .unwrap_or(1);
                let turns = if self.cli_turn {
                    num_turns.max(self.cli_tool_uses.saturating_add(1))
                } else {
                    num_turns
                };
                self.cli_tool_uses = 0;
                self.cli_tool_last_ts_ms = None;
                self.last_cli_gen_id = None;
                let explicit_model = non_empty(p, &["used_model", "model"])
                    .map(str::to_string)
                    .or_else(|| self.cur_model.clone());
                let is_fallback = self.cur_provider.is_none();
                self.raw_calls.push(parse_raw_call(
                    ev.ts_ms,
                    self.cur_provider.clone(),
                    explicit_model,
                    turns,
                    p,
                    is_fallback,
                ));
            }
            _ => {}
        }
    }
}

impl SessionUsageProjection {
    fn flush_inflight_cli_calls(&mut self) {
        if self.cli_turn && !self.turn_had_response && self.cli_tool_uses > 0 {
            self.raw_calls.push(RawUsageCall {
                ts_ms: self.cli_tool_last_ts_ms.or(self.last_ts_ms).unwrap_or(0),
                explicit_provider: self.cur_provider.clone(),
                explicit_model: self.cur_model.clone(),
                calls: self.cli_tool_uses,
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                fully_known: false,
                is_cli_fallback: self.cur_provider.is_none(),
            });
        }
        self.cli_tool_uses = 0;
        self.cli_tool_last_ts_ms = None;
        self.last_cli_gen_id = None;
    }

    pub(crate) fn resolve_calls(&self, meta: Option<&SessionMeta>) -> Vec<ResolvedCall> {
        let default_provider = meta
            .and_then(|m| m.route.as_deref().or(m.default_provider.as_deref()))
            .map(normalize_provider)
            .unwrap_or_else(|| "unknown".to_string());
        let default_model = meta
            .and_then(|m| m.default_model.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string();

        let resolve_raw = |raw: &RawUsageCall| -> Option<ResolvedCall> {
            let provider = raw
                .explicit_provider
                .clone()
                .unwrap_or_else(|| default_provider.clone());
            if raw.is_cli_fallback && !is_subscription_cli_route(&provider) {
                return None;
            }
            let model = raw
                .explicit_model
                .clone()
                .unwrap_or_else(|| default_model.clone());
            let cached_val = raw.cached_tokens.unwrap_or(0);
            let cli_zero = is_subscription_cli_route(&provider)
                && raw.input_tokens.unwrap_or(0) == 0
                && raw.output_tokens.unwrap_or(0) == 0
                && cached_val == 0;
            let has_tokens = (raw.input_tokens.is_some()
                || raw.output_tokens.is_some()
                || raw.cached_tokens.is_some())
                && !cli_zero;
            let fully_reported = raw.fully_known && !cli_zero;
            Some(ResolvedCall {
                ts_ms: raw.ts_ms,
                provider,
                model,
                calls: raw.calls,
                input_tokens: if has_tokens {
                    raw.input_tokens.unwrap_or(0)
                } else {
                    0
                },
                output_tokens: if has_tokens {
                    raw.output_tokens.unwrap_or(0)
                } else {
                    0
                },
                cached_tokens: if has_tokens { cached_val } else { 0 },
                has_tokens,
                fully_reported,
            })
        };

        let mut out: Vec<ResolvedCall> = self.raw_calls.iter().filter_map(&resolve_raw).collect();
        if self.cli_turn && !self.turn_had_response && self.cli_tool_uses > 0 {
            let inflight = RawUsageCall {
                ts_ms: self.cli_tool_last_ts_ms.or(self.last_ts_ms).unwrap_or(0),
                explicit_provider: self.cur_provider.clone(),
                explicit_model: self.cur_model.clone(),
                calls: self.cli_tool_uses,
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                fully_known: false,
                is_cli_fallback: self.cur_provider.is_none(),
            };
            if let Some(resolved) = resolve_raw(&inflight) {
                out.push(resolved);
            }
        }
        out
    }

    pub(crate) fn session_title(&self, meta: Option<&SessionMeta>, id: &str) -> String {
        if meta.is_some_and(SessionMeta::allows_model_title) {
            if let Some(title) = self
                .reading_title()
                .or_else(|| self.first_model_title.clone())
                .or_else(|| self.paper_title())
                .or_else(|| self.solve_setup_title())
            {
                return title;
            }
        }
        meta.map(|m| m.title.as_str())
            .filter(|title| !title.trim().is_empty())
            .map(str::to_string)
            .or_else(|| self.first_turn_prompt_clipped.clone())
            .unwrap_or_else(|| id.to_string())
    }

    fn reading_title(&self) -> Option<String> {
        (self.mode == Mode::Investigate)
            .then(|| self.first_reading_title.clone())
            .flatten()
    }

    fn paper_title(&self) -> Option<String> {
        if self.mode != Mode::Investigate {
            return None;
        }
        if let Some(ref want_sid) = self.latest_paper_source_id {
            if let Some((_, Some(label))) = self
                .ingested_sources
                .iter()
                .find(|(sid, _)| sid == want_sid)
            {
                return Some(label.clone());
            }
        } else if self.ingested_sources.len() == 1 {
            if let Some((_, Some(label))) = self.ingested_sources.first() {
                return Some(label.clone());
            }
        }
        Some("New investigation".to_string())
    }

    fn solve_setup_title(&self) -> Option<String> {
        let stmt = self.latest_solve_setup_statement.as_deref()?;
        Some(clip_solve_setup_statement(stmt))
    }
}

fn parse_raw_call(
    ts_ms: i64,
    explicit_provider: Option<String>,
    explicit_model: Option<String>,
    calls: u64,
    payload: &Value,
    is_cli_fallback: bool,
) -> RawUsageCall {
    let usage_val = payload.get("usage").unwrap_or(&Value::Null);
    let mut tok = extract_usage(usage_val);
    let mut cached = extract_cached_tokens(usage_val);
    if tok.is_unknown() && cached.is_none() && payload.get("usage").is_none() {
        tok = extract_usage(payload);
        cached = extract_cached_tokens(payload);
    }
    RawUsageCall {
        ts_ms,
        explicit_provider,
        explicit_model,
        calls,
        input_tokens: tok.input,
        output_tokens: tok.output,
        cached_tokens: cached,
        fully_known: tok.is_fully_known(),
        is_cli_fallback,
    }
}

fn extract_cached_tokens(u: &Value) -> Option<u64> {
    let read = u
        .get("cached_tokens")
        .and_then(Value::as_u64)
        .or_else(|| u.get("cache_read_input_tokens").and_then(Value::as_u64))
        .or_else(|| u.get("cache_read_tokens").and_then(Value::as_u64))
        .or_else(|| u.get("cachedContentTokenCount").and_then(Value::as_u64))
        .or_else(|| {
            u.get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(Value::as_u64)
        })
        .or_else(|| {
            u.get("input_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(Value::as_u64)
        });
    let create = u.get("cache_creation_input_tokens").and_then(Value::as_u64);
    read.map(|r| r.saturating_add(create.unwrap_or(0)))
        .or(create)
}

fn non_empty<'a>(payload: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        payload
            .get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

pub(crate) fn normalize_provider(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => "unknown".to_string(),
        "claude-code-cli" => CLAUDE_CLI_ROUTE.to_string(),
        "anthropic-messages" => "anthropic".to_string(),
        "openai-chat" => "openai".to_string(),
        "ollama-chat" => "ollama".to_string(),
        "gemini-generate-content" => "gemini".to_string(),
        "chatgpt-responses" => "chatgpt".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn is_subscription_cli_route(provider: &str) -> bool {
    matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        CLAUDE_CLI_ROUTE | ANTIGRAVITY_ROUTE | "claude-code-cli"
    )
}

fn clip_title(s: &str, max_chars: usize) -> String {
    let trimmed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

pub(crate) fn clip_solve_setup_statement(stmt: &str) -> String {
    let clipped = clip_title(stmt, 52);
    if stmt.split_whitespace().collect::<Vec<_>>().join(" ").chars().count() > 52 {
        let trimmed = clipped.strip_suffix("...").unwrap_or(&clipped);
        let mut open_delim = 0usize;
        let mut last_open = None;
        let mut escaped = false;
        let mut chars = trimmed.char_indices().peekable();
        while let Some((idx, ch)) = chars.next() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '$' {
                let delim = if chars.peek().is_some_and(|(_, next)| *next == '$') {
                    chars.next();
                    2
                } else {
                    1
                };
                if open_delim == 0 {
                    open_delim = delim;
                    last_open = Some(idx);
                } else if open_delim == delim {
                    open_delim = 0;
                    last_open = None;
                }
            }
        }
        if open_delim != 0 {
            if let Some(open_idx) = last_open {
                let prefix = trimmed[..open_idx].trim_end();
                if !prefix.is_empty() {
                    return format!("{prefix}...");
                }
            }
        }
    }
    clipped
}

#[cfg(test)]
#[path = "usage_projection_tests.rs"]
mod usage_projection_tests;
