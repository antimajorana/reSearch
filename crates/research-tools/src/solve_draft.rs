//! Pure, deterministic Solve unverified-draft projection, actionable stop-cause synthesis,
//! and bounded resume context builder.
//!
//! Shared across:
//! - `desktop-server` `SolveViewProjection` / `solve_view.rs` (reload, partial, historical runs)
//! - `desktop-server` `mode_driver_solve.rs` (CLI Solve resume prompt)
//! - `agent` `resume_brief.rs` (in-core Solve resume brief)

use crate::solve_model::{event_kinds, StepOrigin};
use crate::solve_state::SolveState;
use ledger::{Event, SessionProjection};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[path = "solve_draft_view.rs"]
mod view;

pub use view::build_unverified_draft_view;
use view::{format_activity_summary, synthesize_stop_cause};

/// Default bounded character budget for prior unverified work carried into a CLI Solve resume prompt.
pub const DEFAULT_CLI_PRIOR_WORK_BUDGET_CHARS: usize = 6_500;
/// Maximum number of distinct replies surfaced in `solve/view`'s `unverified_draft.replies`.
pub const MAX_VIEW_DRAFT_REPLIES: usize = 4;
/// Per-reply display ceiling in `solve/view` (large enough to keep multi-KB roadmaps intact).
pub const MAX_VIEW_REPLY_CHARS: usize = 20_000;
/// Threshold above which an intermediate `model.text` reply counts as substantive draft work
/// (avoiding tiny tool-preamble lines or test turn markers like `TURN_1_VERBATIM`).
pub const SUBSTANTIVE_MODEL_TEXT_CHARS: usize = 120;
const MAX_STORED_REPLIES: usize = 12;
const MAX_STORED_BLOCKS: usize = 16;
const MAX_STORED_SEARCH_QUERIES: usize = 12;
const MAX_STORED_NOTES: usize = 8;

/// One non-empty model reply captured from `cli.result` or `model.text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftReply {
    pub leg: u32,
    pub seq: u64,
    pub source: String,
    pub text: String,
}

/// One `guardrail.blocked` event recorded during a Solve leg.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateBlockRecord {
    pub seq: u64,
    pub leg: u32,
    pub gate: String,
    pub tool: String,
    pub message: String,
}

/// Bounded prior-work markdown summary for Solve resume briefs/prompts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriorWorkSummary {
    pub markdown: String,
    pub chars: usize,
    pub replies_included: usize,
    pub replies_dropped: usize,
}

/// Pure incremental projection of unverified Solve progress, tool activity, and stop forensics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SolveDraftProjection {
    pub current_leg: u32,
    pub has_leg_start: bool,
    pub last_abort_reason: Option<String>,
    pub last_end_stop_reason: Option<String>,
    pub replies: Vec<DraftReply>,
    pub tool_request_counts: BTreeMap<String, u64>,
    pub tool_use_counts: BTreeMap<String, u64>,
    pub recent_search_queries: Vec<String>,
    pub recent_notes: Vec<String>,
    pub last_leg_blocks: Vec<GateBlockRecord>,
    pub solver_step_ids: BTreeSet<String>,
    pub superseded_step_ids: BTreeSet<String>,
    upto_seq: u64,
}

impl SessionProjection for SolveDraftProjection {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, ev: &Event) {
        SolveDraftProjection::apply(self, ev);
    }
}

impl SolveDraftProjection {
    pub fn from_events(events: &[Event]) -> Self {
        let mut p = Self::default();
        for ev in events {
            p.apply(ev);
        }
        p
    }

    pub fn apply(&mut self, ev: &Event) {
        if ev.seq > 0 && ev.seq <= self.upto_seq {
            return;
        }
        if ev.seq > self.upto_seq {
            self.upto_seq = ev.seq;
        }
        let p = &ev.payload;
        match ev.kind.as_str() {
            "session.start" | "session.resume" => {
                self.has_leg_start = true;
                let explicit_leg = p
                    .get("leg")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&v| v > 0);
                self.current_leg = explicit_leg.unwrap_or_else(|| self.current_leg.saturating_add(1).max(1));
                self.last_abort_reason = None;
                self.last_end_stop_reason = None;
                self.last_leg_blocks.clear();
            }
            "session.abort" if self.has_leg_start => {
                self.last_abort_reason = p
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            "session.end" if self.has_leg_start => {
                self.last_end_stop_reason = Some(
                    p.get("stop_reason")
                        .and_then(Value::as_str)
                        .unwrap_or("end_turn")
                        .to_string(),
                );
                self.last_abort_reason = None;
            }
            "model.text" => {
                if let Some(text) = p.get("text").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    self.record_reply(ev.seq, "model.text", text);
                }
            }
            "cli.result" => {
                if p.get("is_error").and_then(Value::as_bool) != Some(true) {
                    if let Some(text) = p.get("result").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        self.record_reply(ev.seq, "cli.result", text);
                    }
                }
            }
            event_kinds::TOOL_REQUEST => {
                let caller = p.get("caller").and_then(Value::as_str).unwrap_or("");
                if !is_non_solver_caller(caller) {
                    if let Some(tool) = p.get("tool").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        *self.tool_request_counts.entry(tool.to_string()).or_insert(0) += 1;
                        if matches!(tool, "arxiv_search" | "literature_search") {
                            if let Some(q) = extract_search_query(p.get("args")) {
                                push_unique_bounded(&mut self.recent_search_queries, q, MAX_STORED_SEARCH_QUERIES);
                            }
                        }
                    }
                }
            }
            "model.tool_use" => {
                if let Some(tool) = normalize_cli_tool_name(p) {
                    *self.tool_use_counts.entry(tool.to_string()).or_insert(0) += 1;
                    if matches!(tool, "arxiv_search" | "literature_search") {
                        if let Some(q) = extract_search_query(p.get("input")) {
                            push_unique_bounded(&mut self.recent_search_queries, q, MAX_STORED_SEARCH_QUERIES);
                        }
                    }
                }
            }
            event_kinds::GUARDRAIL_BLOCKED => {
                let gate = p.get("gate").and_then(Value::as_str).unwrap_or("G?").trim().to_string();
                let tool = p.get("tool").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let message = p
                    .get("message")
                    .or_else(|| p.get("reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if self.last_leg_blocks.len() >= MAX_STORED_BLOCKS {
                    self.last_leg_blocks.remove(0);
                }
                self.last_leg_blocks.push(GateBlockRecord {
                    seq: ev.seq,
                    leg: self.current_leg.max(1),
                    gate,
                    tool,
                    message,
                });
            }
            event_kinds::NOTE => {
                if let Some(text) = p.get("text").and_then(Value::as_str).map(str::trim) {
                    let source = p.get("source").and_then(Value::as_str).unwrap_or("");
                    if !text.is_empty() && !text.starts_with("discard:") && source != "solve_continue" {
                        push_unique_bounded(&mut self.recent_notes, clip_chars(text, 240), MAX_STORED_NOTES);
                    }
                }
            }
            event_kinds::PROOF_ENTRY => {
                let origin: Option<StepOrigin> =
                    p.get("origin").and_then(|v| serde_json::from_value(v.clone()).ok());
                if !matches!(origin, Some(StepOrigin::Setup | StepOrigin::Given | StepOrigin::User)) {
                    if let Some(eid) = p.get("entry_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        self.solver_step_ids.insert(eid.to_string());
                    }
                }
            }
            event_kinds::PROOF_SUPERSEDE => {
                if let Some(eid) = p.get("entry_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    self.superseded_step_ids.insert(eid.to_string());
                }
            }
            _ => {}
        }
    }

    fn record_reply(&mut self, seq: u64, source: &str, text: &str) {
        let leg = self.current_leg.max(1);
        let norm = normalize_dedup_key(text);
        if norm.is_empty() {
            return;
        }
        if let Some(existing) = self
            .replies
            .iter_mut()
            .rev()
            .find(|r| r.leg == leg && normalize_dedup_key(&r.text) == norm)
        {
            existing.seq = seq;
            if source == "cli.result" {
                existing.source = source.to_string();
                existing.text = text.to_string();
            }
            if source == "cli.result" {
                self.replies.retain(|r| {
                    if r.leg != leg || r.source != "model.text" {
                        return true;
                    }
                    let r_norm = normalize_dedup_key(&r.text);
                    r.text.chars().count() >= SUBSTANTIVE_MODEL_TEXT_CHARS && !norm.contains(r_norm.as_str())
                });
            }
            return;
        }
        // If an existing reply on this leg already contains this text, keep the fuller text.
        if self
            .replies
            .iter()
            .any(|r| r.leg == leg && normalize_dedup_key(&r.text).contains(norm.as_str()))
        {
            return;
        }
        // Drop same-leg `model.text` entries subsumed by this reply (and short chatter when `cli.result` lands).
        let is_cli_result = source == "cli.result";
        self.replies.retain(|r| {
            if r.leg != leg || r.source != "model.text" {
                return true;
            }
            let r_norm = normalize_dedup_key(&r.text);
            let drop_short = is_cli_result && r.text.chars().count() < SUBSTANTIVE_MODEL_TEXT_CHARS;
            !drop_short && !norm.contains(r_norm.as_str())
        });
        self.replies.push(DraftReply {
            leg,
            seq,
            source: source.to_string(),
            text: text.to_string(),
        });
        if self.replies.len() > MAX_STORED_REPLIES {
            // Keep the longest earlier substantive reply if dropping from the front would lose it.
            let drop_idx = if self.replies[0].text.chars().count() > self.replies[1].text.chars().count()
                && self.replies[0].text.chars().count() >= SUBSTANTIVE_MODEL_TEXT_CHARS
            {
                1
            } else {
                0
            };
            self.replies.remove(drop_idx);
        }
    }

    /// Effective tool counts: prefer `tool.request` counts, falling back to `model.tool_use`
    /// when a session or fixture only logged CLI stream tool uses.
    pub fn effective_tool_counts(&self) -> &BTreeMap<String, u64> {
        if !self.tool_request_counts.is_empty() {
            &self.tool_request_counts
        } else {
            &self.tool_use_counts
        }
    }

    pub fn active_solver_steps(&self) -> usize {
        self.solver_step_ids.difference(&self.superseded_step_ids).count()
    }

    /// Select up to `max_replies` distinct replies ordered newest-first, always preserving
    /// both the latest reply and the longest distinct substantive earlier reply.
    pub fn select_replies(&self, max_replies: usize, include_short_model_text: bool) -> (Vec<&DraftReply>, usize) {
        let mut deduped: Vec<(&DraftReply, String)> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        // Walk newest-first so the newest occurrence of normalized-identical text wins.
        for reply in self.replies.iter().rev() {
            if !include_short_model_text
                && reply.source == "model.text"
                && reply.text.chars().count() < SUBSTANTIVE_MODEL_TEXT_CHARS
            {
                continue;
            }
            let key = normalize_dedup_key(&reply.text);
            if !key.is_empty() && seen.insert(key.clone()) {
                deduped.push((reply, key));
            }
        }
        // If a leg has a `cli.result` or substantive `model.text`, drop short `<120`-char `model.text`
        // chatter from that same leg so narration doesn't crowd out real work.
        let legs_with_substantive: BTreeSet<u32> = deduped
            .iter()
            .filter(|(r, _)| r.source == "cli.result" || r.text.chars().count() >= SUBSTANTIVE_MODEL_TEXT_CHARS)
            .map(|(r, _)| r.leg)
            .collect();
        deduped.retain(|(r, _)| {
            r.source == "cli.result"
                || r.text.chars().count() >= SUBSTANTIVE_MODEL_TEXT_CHARS
                || !legs_with_substantive.contains(&r.leg)
        });
        let deduped: Vec<&DraftReply> = deduped.into_iter().map(|(r, _)| r).collect();

        let total = deduped.len();
        if total <= max_replies {
            return (deduped, 0);
        }
        let mut chosen: Vec<&DraftReply> = deduped.iter().take(max_replies).copied().collect();
        if let Some(longest) = deduped.iter().skip(max_replies).max_by_key(|r| r.text.chars().count()).copied() {
            if longest.text.chars().count() >= SUBSTANTIVE_MODEL_TEXT_CHARS && !chosen.is_empty() {
                let last_idx = chosen.len() - 1;
                if longest.text.chars().count() > chosen[last_idx].text.chars().count() {
                    chosen[last_idx] = longest;
                }
            }
        }
        let dropped = total.saturating_sub(chosen.len());
        (chosen, dropped)
    }
}


/// Render a bounded, byte-deterministic prior-work markdown section for Solve resume briefs/prompts.
pub fn render_prior_work_for_resume(
    events: &[Event],
    budget_chars: usize,
    include_short_replies: bool,
) -> PriorWorkSummary {
    if budget_chars == 0 {
        return PriorWorkSummary::default();
    }
    let state = SolveState::from_events(events);
    let draft = SolveDraftProjection::from_events(events);
    let (selected, mut dropped) = draft.select_replies(3, include_short_replies);
    let counts = draft.effective_tool_counts();
    let arxiv_n = *counts.get("arxiv_search").unwrap_or(&0);
    let lit_n = *counts.get("literature_search").unwrap_or(&0);
    let sympy_n = *counts.get("sympy_eval").unwrap_or(&0);
    let step_n = draft.active_solver_steps();
    let has_search_activity = arxiv_n + lit_n > 0;
    let has_pause_or_blocks = state.last_paused.is_some()
        || !draft.last_leg_blocks.is_empty()
        || draft.last_abort_reason.is_some();

    if selected.is_empty() && !has_search_activity && !has_pause_or_blocks && draft.recent_notes.is_empty() {
        return PriorWorkSummary::default();
    }

    let used_calls = crate::run_budget::count_model_calls(events, crate::run_budget::RunScope::All);
    let stop_cause = synthesize_stop_cause(&state, &draft, used_calls, false);

    let mut head = String::from("## Prior Leg Progress & Unverified Draft (do NOT repeat)\n");
    head.push_str(
        "The notes and draft below are UNVERIFIED prior model output not yet recorded in the proof graph. \
         Do NOT redo prior searches or repeat this roadmap in prose; convert solid work into `step_record` \
         steps (and verify equations via `sympy_eval` + handles) before searching again.\n",
    );
    if let Some(headline) = stop_cause.get("headline").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let _ = writeln!(head, "- Prior stop: {headline}");
    }
    if let Some(detail) = stop_cause.get("detail").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let _ = writeln!(head, "- Stop detail: {detail}");
    }
    if arxiv_n + lit_n + sympy_n > 0 || step_n == 0 {
        let summary = format_activity_summary(arxiv_n, lit_n, sympy_n, step_n);
        if !summary.is_empty() {
            let _ = writeln!(head, "- Prior activity: {summary}");
        }
    }
    if !draft.recent_search_queries.is_empty() {
        let queries: Vec<&str> = draft.recent_search_queries.iter().rev().take(8).map(String::as_str).collect();
        let _ = writeln!(head, "- Queries already searched (do NOT repeat): {}", queries.join(" | "));
    }
    if !draft.recent_notes.is_empty() {
        let notes: Vec<&str> = draft.recent_notes.iter().rev().take(4).map(String::as_str).collect();
        let _ = writeln!(head, "- Prior ledger notes: {}", notes.join(" ; "));
    }

    let head_chars = head.chars().count();
    if head_chars >= budget_chars {
        let clipped = clip_chars(&head, budget_chars);
        let chars = clipped.chars().count();
        return PriorWorkSummary {
            markdown: clipped,
            chars,
            replies_included: 0,
            replies_dropped: dropped + selected.len(),
        };
    }

    let mut out = head;
    let mut remaining = budget_chars.saturating_sub(head_chars);
    let mut included = 0usize;
    // Order replies so the most substantive draft AND the latest reply both fit cleanly.
    let mut ordered = selected;
    if ordered.len() > 1 {
        let max_pos = ordered
            .iter()
            .enumerate()
            .max_by_key(|(_, r)| r.text.chars().count())
            .map(|(i, _)| i)
            .unwrap_or(0);
        if max_pos > 1 {
            let best = ordered.remove(max_pos);
            ordered.insert(1, best);
        }
    }

    let reply_count = ordered.len();
    for (idx, reply) in ordered.into_iter().enumerate() {
        let label = format!(
            "\n### Prior unverified draft — Leg {} ({}, {} chars)\n",
            reply.leg,
            reply.source,
            reply.text.chars().count()
        );
        let label_chars = label.chars().count();
        if remaining <= label_chars + 40 {
            dropped += reply_count - idx;
            break;
        }
        // Reserve room for a second distinct reply when both are substantive.
        let replies_left = reply_count - idx;
        let share = if replies_left > 1 {
            let other_len = remaining / replies_left;
            let raw_len = reply.text.chars().count();
            if raw_len + label_chars <= remaining.saturating_sub(other_len.min(1800)) {
                raw_len + label_chars
            } else {
                remaining - other_len.min(remaining / 2)
            }
        } else {
            remaining
        };
        let text_budget = share.saturating_sub(label_chars + 1);
        if text_budget < 32 {
            dropped += reply_count - idx;
            break;
        }
        let clipped = clip_chars(&reply.text, text_budget);
        out.push_str(&label);
        out.push_str(&clipped);
        out.push('\n');
        remaining = budget_chars.saturating_sub(out.chars().count());
        included += 1;
    }

    let chars = out.chars().count();
    PriorWorkSummary { markdown: out, chars, replies_included: included, replies_dropped: dropped }
}

fn normalize_dedup_key(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}


fn is_non_solver_caller(caller: &str) -> bool {
    matches!(caller, "host:check" | "verifier:solve" | "user" | "worker:blind_compute")
}

fn normalize_cli_tool_name(payload: &Value) -> Option<&str> {
    let name = payload.get("name").and_then(Value::as_str)?;
    if let Some(rest) = name.strip_prefix("mcp__core__").or_else(|| name.strip_prefix("mcp_core_")) {
        return Some(rest);
    }
    if name == "call_mcp_tool" {
        let inp = payload.get("input")?;
        if inp.get("ServerName").and_then(Value::as_str) == Some("core") {
            return inp.get("ToolName").and_then(Value::as_str);
        }
        return None;
    }
    Some(name)
}

fn extract_search_query(args: Option<&Value>) -> Option<String> {
    let v = args?;
    let parsed_inline: Option<Value> = v
        .get("inline")
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str(s).ok());
    let obj = parsed_inline.as_ref().unwrap_or(v);
    let q = obj
        .get("query")
        .or_else(|| obj.get("q"))
        .or_else(|| obj.get("search_query"))
        .or_else(|| obj.get("Arguments").and_then(|a| a.get("query").or_else(|| a.get("q"))))
        .and_then(Value::as_str)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if q.is_empty() { None } else { Some(clip_chars(&q, 100)) }
}

fn push_unique_bounded(list: &mut Vec<String>, item: String, max_len: usize) {
    if list.iter().any(|existing| existing == &item) {
        return;
    }
    if list.len() >= max_len {
        list.remove(0);
    }
    list.push(item);
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars <= 15 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars - 14).collect();
    out.push_str("...[truncated]");
    out
}

#[cfg(test)]
#[path = "solve_draft_tests.rs"]
mod tests;
