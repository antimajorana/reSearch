//! SSE live event sink (`text_delta`, `thinking_delta`, `round_reset`, `tool_trace`,
//! `dag_updated`) and lossless session view reconstruction from ledger events.

use crate::session_summary::FinalAnswerVerification;
use crate::sse::SseHub;
use agent::EventSink;
use agent::runner::SESSION_TITLE_EVENT;
use ledger::AppendedEvent;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) struct SseEventSink {
    sse: Arc<SseHub>,
    session_id: String,
    allow_model_title: bool,
    streamed_thinking_in_turn: bool,
    tool_calls: HashMap<String, (String, Value)>,
    verification: FinalAnswerVerification,
}

impl SseEventSink {
    pub(crate) fn new(sse: Arc<SseHub>, session_id: &str) -> Self {
        Self {
            sse,
            session_id: session_id.to_string(),
            allow_model_title: false,
            streamed_thinking_in_turn: false,
            tool_calls: HashMap::new(),
            verification: FinalAnswerVerification::default(),
        }
    }

    pub(crate) fn final_text(&self) -> &str {
        self.verification.answer()
    }

    pub(crate) fn with_model_title(mut self, allowed: bool) -> Self {
        self.allow_model_title = allowed;
        self
    }
}

/// The subscription-CLI routes (`cli_route`) feed the same SSE events as the API route;
/// `vendor.builtin_tool` (Antigravity) goes out as a `session_event` the UI shows as a warning.
impl cli_route::EventSink for SseEventSink {
    fn on_event(&mut self, receipt: &AppendedEvent, kind: &str, data: &Value) -> Result<(), String> {
        EventSink::on_event(self, receipt, kind, data)
    }
}

impl EventSink for SseEventSink {
    fn wants_session_title(&self) -> bool {
        self.allow_model_title
    }

    fn on_text_delta(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.sse
                .emit(&self.session_id, "text_delta", json!({ "delta": delta }));
        }
    }

    fn on_thinking_delta(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.streamed_thinking_in_turn = true;
            self.sse
                .emit(&self.session_id, "thinking_delta", json!({ "delta": delta }));
        }
    }

    fn on_event(&mut self, receipt: &AppendedEvent, kind: &str, data: &Value) -> Result<(), String> {
        if kind == SESSION_TITLE_EVENT {
            self.allow_model_title = false;
        }
        let had_verdict = self.verification.status.is_some();
        let answer_verdict = self.verification.observe(kind, data);
        let verification_invalidated = had_verdict && self.verification.status.is_none();
        match kind {
            "model.request" => {
                self.streamed_thinking_in_turn = false;
                self.sse.emit(
                    &self.session_id,
                    "session_event",
                    json!({ "seq": receipt.seq, "kind": kind, "data": data }),
                );
            }
            "model.text" | "model.refusal" => {
                self.sse.emit(
                    &self.session_id,
                    "session_event",
                    json!({ "seq": receipt.seq, "kind": kind, "data": data }),
                );
            }
            "model.thinking" => {
                let chars = data.get("chars").and_then(Value::as_u64).unwrap_or(0);
                let redacted = data.get("redacted").and_then(Value::as_bool).unwrap_or(false);
                if redacted || (chars > 0 && !self.streamed_thinking_in_turn) {
                    let note = if redacted {
                        format!("[redacted reasoning block: {chars} chars]\n")
                    } else {
                        format!("[reasoning block: {chars} chars]\n")
                    };
                    self.sse.emit(
                        &self.session_id,
                        "thinking_delta",
                        json!({ "seq": receipt.seq, "delta": note }),
                    );
                }
            }
            "model.tool_use" => {
                let cid = data.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let tname = data.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let targs = data.get("input").cloned().unwrap_or(Value::Null);
                if !cid.is_empty() {
                    self.tool_calls.insert(cid.clone(), (tname.clone(), targs.clone()));
                }
                self.sse.emit(
                    &self.session_id,
                    "tool_trace",
                    json!({
                        "seq": receipt.seq,
                        "call_id": cid,
                        "tool": tname,
                        "args": targs,
                        "status": "running",
                    }),
                );
            }
            "model.tool_result" => {
                let ok = !data.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                let cid = data.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                let (tname, targs) = self
                    .tool_calls
                    .get(cid)
                    .cloned()
                    .unwrap_or_else(|| ("tool".to_string(), Value::Null));
                self.sse.emit(
                    &self.session_id,
                    "tool_trace",
                    json!({
                        "seq": receipt.seq,
                        "call_id": cid,
                        "tool": tname,
                        "args": targs,
                        "output": data.get("text").and_then(Value::as_str).unwrap_or(""),
                        "ok": ok,
                        "status": if ok { "ok" } else { "error" },
                    }),
                );
            }
            "autonomous.feedback" => {
                self.sse.emit(
                    &self.session_id,
                    "round_reset",
                    json!({
                        "seq": receipt.seq,
                        "round": data.get("round"),
                        "target": data.get("target"),
                    }),
                );
            }
            "guardrail.warning" => {
                self.sse.emit(
                    &self.session_id,
                    "session_event",
                    json!({ "seq": receipt.seq, "kind": kind, "data": data }),
                );
            }
            "proof.entry" | "proof.supersede" | "proof.verification" => {
                self.sse.emit(
                    &self.session_id,
                    "dag_updated",
                    json!({
                        "seq": receipt.seq,
                        "kind": kind,
                        "payload": data,
                        "verified_status": answer_verdict,
                        "verification_invalidated": verification_invalidated,
                    }),
                );
            }
            // Includes `human.steer`, `human.checkpoint_requested`, `human.decision`, `explain.promoted`.
            _ => {
                self.sse.emit(
                    &self.session_id,
                    "session_event",
                    json!({
                        "seq": receipt.seq,
                        "kind": kind,
                        "data": data,
                        "verification_invalidated": verification_invalidated,
                    }),
                );
            }
        }
        Ok(())
    }
}

pub(crate) use crate::session_summary::{builtin_tool_warning, summarize_session_events};

fn is_primary_assistant(msg: &Value) -> bool {
    msg.get("role").and_then(Value::as_str) == Some("assistant")
        && !msg.get("narrator").and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn reconstruct_session_view(events: &[ledger::Event]) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut messages: Vec<Value> = Vec::new();
    let mut traces = Vec::new();
    let mut sources = Vec::new();
    let mut pending_turn_traces: Vec<Value> = Vec::new();
    let mut pending_verifications: Vec<Value> = Vec::new();
    let mut pending_thinking = String::new();
    let mut tool_calls: HashMap<String, (String, Value)> = HashMap::new();
    let mut lit_titles: HashMap<String, String> = HashMap::new();
    let mut verification = FinalAnswerVerification::default();
    let mut in_model_response = false;
    let mut response_message = None;
    let mut cli_result = None;
    let mut has_turn_text = false;

    for ev in events {
        let had_verdict = verification.status.is_some();
        let answer_verdict = verification.observe(&ev.kind, &ev.payload);
        if had_verdict
            && verification.status.is_none()
            && !matches!(ev.kind.as_str(), "session.start" | "session.resume")
        {
            if let Some(last) = messages.last_mut()
                .filter(|m| is_primary_assistant(m))
                .and_then(Value::as_object_mut)
            {
                last.remove("verified_status");
                last.remove("verified_entry_id");
            }
        }
        match ev.kind.as_str() {
            "session.start" | "session.resume" => {
                in_model_response = false;
                cli_result = None;
                has_turn_text = false;
                response_message = None;
                pending_verifications.clear();
                if let Some(prompt) = ev.payload.get("prompt").and_then(Value::as_str) {
                    messages.push(json!({ "role": "user", "text": prompt, "seq": ev.seq }));
                }
            }
            "model.request" => {
                in_model_response = false;
                response_message = None;
            }
            "model.response" => {
                in_model_response = true;
                response_message = None;
            }
            "model.thinking" => {
                let chars = ev.payload.get("chars").and_then(Value::as_u64).unwrap_or(0);
                if chars > 0 {
                    pending_thinking.push_str(&format!("[reasoning block: {chars} chars]\n"));
                }
            }
            "model.tool_use" => {
                let cid = ev.payload.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let tname = ev.payload.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let targs = ev.payload.get("input").cloned().unwrap_or(Value::Null);
                if !cid.is_empty() {
                    tool_calls.insert(cid.clone(), (tname.clone(), targs.clone()));
                }
                traces.push(json!({
                    "seq": ev.seq,
                    "call_id": cid,
                    "tool": tname,
                    "args": targs,
                    "status": "running",
                }));
            }
            "model.tool_result" => {
                let ok = !ev.payload.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                let cid = ev.payload.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                let (tname, targs) = tool_calls
                    .get(cid)
                    .cloned()
                    .unwrap_or_else(|| ("tool".to_string(), Value::Null));
                let item = json!({
                    "seq": ev.seq,
                    "call_id": cid,
                    "tool": tname,
                    "args": targs,
                    "output": ev.payload.get("text").and_then(Value::as_str).unwrap_or(""),
                    "ok": ok,
                    "status": if ok { "ok" } else { "error" },
                });
                traces.push(item.clone());
                pending_turn_traces.push(item);
            }
            "model.text" | "model.refusal" => {
                if let Some(text) = ev.payload.get("text").and_then(Value::as_str) {
                    has_turn_text = !text.is_empty();
                    if let Some(index) = response_message {
                        let message: &mut Value = &mut messages[index];
                        if ev.kind == "model.refusal" {
                            message["text"] = json!(text);
                        } else {
                            let prior = message["text"].as_str().unwrap_or_default();
                            message["text"] = json!(format!("{prior}\n{text}"));
                        }
                        continue;
                    }
                    if in_model_response {
                        response_message = Some(messages.len());
                    }
                    messages.push(json!({
                        "role": "assistant",
                        "text": text,
                        "seq": ev.seq,
                        "thinking": std::mem::take(&mut pending_thinking),
                        "tool_traces": std::mem::take(&mut pending_turn_traces),
                        "verifications": std::mem::take(&mut pending_verifications),
                    }));
                }
            }
            // Manual step reviews belong to their targeted node, which can be from an older turn.
            "proof.verification" if ev.payload["on_demand"] != true => {
                let recorded = ev.payload["verdict"].as_str().unwrap_or_default();
                let verdict = research_tools::effective_verification_verdict(&ev.payload).unwrap_or_default();
                let summary = ev.payload["summary"].as_str().unwrap_or_default();
                let summary = if verdict != recorded {
                    format!("The verifier recorded acceptance alongside blocking issues. {summary}")
                } else {
                    summary.to_string()
                };
                let target = ev.payload.get("target_entry_id").and_then(Value::as_str).unwrap_or("");
                let kind = ev.payload["kind"].as_str().unwrap_or("");
                let scope = if kind == "step" { "Step Verifier" } else { "Verifier" };
                let line = format!("[{scope} {verdict} `{target}`: {summary}]\n");
                let v_obj = json!({
                    "seq": ev.seq,
                    "kind": kind,
                    "verified_status": answer_verdict,
                    "verdict": verdict,
                    "target_entry_id": target,
                    "summary": summary,
                    "issues": ev.payload.get("issues").cloned().unwrap_or_else(|| json!([])),
                });
                if let Some(last) = messages.last_mut().filter(|m| is_primary_assistant(m)) {
                    let cur = last.get("thinking").and_then(Value::as_str).unwrap_or("");
                    last["thinking"] = json!(format!("{cur}{line}"));
                    if let Some(arr) = last.get_mut("verifications").and_then(Value::as_array_mut) {
                        arr.push(v_obj);
                    } else {
                        last["verifications"] = json!([v_obj]);
                    }
                    if let Some(status) = answer_verdict {
                        last["verified_status"] = json!(status);
                        last["verified_entry_id"] = if status == "verified" { json!(target) } else { Value::Null };
                    }
                } else {
                    pending_thinking.push_str(&line);
                    pending_verifications.push(v_obj);
                }
            }
            "strategist.consult" => {
                let note = "[Research Strategist consulted]\n";
                if let Some(last) = messages.last_mut().filter(|m| is_primary_assistant(m)) {
                    let cur = last.get("thinking").and_then(Value::as_str).unwrap_or("");
                    last["thinking"] = json!(format!("{cur}{note}"));
                } else {
                    pending_thinking.push_str(note);
                }
            }
            "autonomous.feedback" => {
                in_model_response = false;
                response_message = None;
                if messages.last().is_some_and(is_primary_assistant) {
                    if let Some(prev) = messages.pop() {
                        if let Some(old_think) = prev.get("thinking").and_then(Value::as_str) {
                            pending_thinking = format!("{old_think}{pending_thinking}");
                        }
                        if let Some(old_traces) = prev.get("tool_traces").and_then(Value::as_array) {
                            let mut combined = old_traces.clone();
                            combined.append(&mut pending_turn_traces);
                            pending_turn_traces = combined;
                        }
                        if let Some(old_vers) = prev.get("verifications").and_then(Value::as_array) {
                            let mut combined = old_vers.clone();
                            combined.append(&mut pending_verifications);
                            pending_verifications = combined;
                        }
                        pending_thinking.push_str("[Draft sent back for revision after Verifier check]\n");
                    }
                }
            }
            "guardrail.warning" => {
                if let Some(last) = messages.last_mut().filter(|m| is_primary_assistant(m)) {
                    last["verified_status"] = json!("unverified");
                    last["verified_entry_id"] = Value::Null;
                    if ev.payload["review_incomplete"] == true {
                        last["review_incomplete"] = json!(true);
                    }
                    if let Some(rec) = ev.payload.get("recovery").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        last["recovery"] = json!(rec);
                    }
                }
            }
            "cli.result" => {
                cli_result = ev.payload["result"].as_str().filter(|text| !text.is_empty());
            }
            "session.end" => {
                if let Some(text) = cli_result.take().filter(|_| !has_turn_text) {
                    messages.push(json!({
                        "role": "assistant", "text": text, "seq": ev.seq,
                        "thinking": std::mem::take(&mut pending_thinking),
                        "tool_traces": std::mem::take(&mut pending_turn_traces),
                        "verifications": std::mem::take(&mut pending_verifications),
                    }));
                }
                if let Some(last) = messages.last_mut().filter(|m| is_primary_assistant(m)) {
                    if let Some(rounds) = ev.payload.get("verification_rounds").and_then(Value::as_u64) {
                        last["verification_rounds"] = json!(rounds);
                    }
                    if ev.payload["outcome"].as_str() == Some("completed_unverified") {
                        last["verified_status"] = json!("unverified");
                        last["verified_entry_id"] = Value::Null;
                    }
                }
            }
            "narrator.report" => {
                let walkthrough = ev
                    .payload
                    .get("walkthrough")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let sheet = ev
                    .payload
                    .get("derivation_sheet")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let combined = match (walkthrough.is_empty(), sheet.is_empty()) {
                    (false, false) => format!("{walkthrough}\n\n{sheet}"),
                    (false, true) => walkthrough.to_string(),
                    (true, false) => sheet.to_string(),
                    (true, true) => String::new(),
                };
                if !combined.is_empty() {
                    messages.push(json!({
                        "role": "assistant",
                        "narrator": true,
                        "seq": ev.seq,
                        "text": combined,
                        "thinking": "",
                        "tool_traces": [],
                        "verifications": [],
                    }));
                }
            }
            "literature.fetched" => {
                for key in ["papers", "hits"] {
                    if let Some(arr) = ev.payload.get(key).and_then(Value::as_array) {
                        for item in arr {
                            let Some(title) = item.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else { continue };
                            for k in ["id", "base_id", "arxiv_id"] {
                                if let Some(id) = item.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                                    lit_titles.entry(id.to_ascii_lowercase()).or_insert_with(|| title.to_string());
                                }
                            }
                        }
                    }
                }
            }
            "source.ingested" => {
                let mut src = ev.payload.clone();
                if src.get("title").and_then(Value::as_str).is_none_or(|t| t.trim().is_empty()) {
                    let hay = format!(
                        "{} {}",
                        src.get("origin").and_then(Value::as_str).unwrap_or(""),
                        src.get("source_id").and_then(Value::as_str).unwrap_or("")
                    ).to_ascii_lowercase();
                    if let Some((_, t)) = lit_titles.iter().find(|(id, _)| hay.contains(id.as_str())) {
                        src["title"] = json!(t);
                    }
                }
                sources.push(src);
            }
            "vendor.builtin_tool" => {
                messages.push(json!({ "role": "warning", "text": builtin_tool_warning(&ev.payload), "seq": ev.seq }));
            }
            "delegate.end" => {
                let wname = ev
                    .payload
                    .get("worker_name")
                    .or_else(|| ev.payload.get("worker"))
                    .and_then(Value::as_str)
                    .unwrap_or("Worker");
                let model = ev.payload.get("model").and_then(Value::as_str).unwrap_or("");
                let turns = ev.payload.get("turns").and_then(Value::as_u64).unwrap_or(0);
                let inp = ev.payload.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                let out = ev.payload.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                pending_thinking.push_str(&format!(
                    "[Worker {wname} ({model}): {turns} turn(s), {inp}+{out} tok]\n"
                ));
            }
            "explore.end" => {
                let model = ev.payload.get("model").and_then(Value::as_str).unwrap_or("");
                let branches = ev.payload.get("branch_count").and_then(Value::as_u64).unwrap_or(0);
                let turns = ev.payload.get("turns").and_then(Value::as_u64).unwrap_or(0);
                let inp = ev.payload.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                let out = ev.payload.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                pending_thinking.push_str(&format!(
                    "[Ultramath Explorer ({model}): {branches} branches, {turns} turns, {inp}+{out} tok]\n"
                ));
            }
            "honesty.lint" => {
                if let Some(last) = messages.last_mut().filter(|m| is_primary_assistant(m)) {
                    last["honesty"] = ev.payload.clone();
                }
            }
            "human.steer" => {
                let text = ev.payload.get("text").and_then(Value::as_str).unwrap_or("").trim();
                if !text.is_empty() {
                    pending_thinking.push_str(&format!("[Human steer: {text}]\n"));
                }
            }
            "human.decision" => {
                let kind = ev.payload.get("kind").and_then(Value::as_str).unwrap_or("checkpoint");
                let cancelled = ev.payload.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
                let opt = ev.payload.get("selected_option").and_then(Value::as_str).unwrap_or("").trim();
                let text = ev.payload.get("text").and_then(Value::as_str).unwrap_or("").trim();
                let detail = if cancelled {
                    if text.is_empty() { "cancelled".to_string() } else { format!("cancelled: {text}") }
                } else {
                    match (opt.is_empty(), text.is_empty()) {
                        (false, false) => format!("{opt} — {text}"),
                        (false, true) => opt.to_string(),
                        (true, false) => text.to_string(),
                        (true, true) => "confirmed".to_string(),
                    }
                };
                pending_thinking.push_str(&format!("[Checkpoint decision ({kind}): {detail}]\n"));
            }
            "campaign.phase" => {}
            _ => {}
        }
    }
    (messages, traces, sources)
}

#[cfg(test)]
#[path = "session_view_tests.rs"]
mod tests;
