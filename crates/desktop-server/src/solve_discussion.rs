//! Public responses shown alongside the Solve result sheet.

use ledger::Event;
use research_tools::solve_model::event_kinds;
use serde_json::Value;

#[path = "solve_guidance.rs"]
mod guidance;
#[path = "solve_notebook.rs"]
mod notebook;

/// Visible solver text only. Tool inputs, reasoning and checkpoint briefs are
/// intentionally separate from the user's questions and the solver's replies.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SolveReply {
    pub seq: u64,
    pub question: String,
    pub text: String,
    pub refusal: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviews: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guided_action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SolveDiscussion {
    pub replies: std::collections::VecDeque<SolveReply>,
    pub work_together: bool,
    guided_action: Option<String>,
    guided_failure: Option<String>,
    past: guidance::EarlierProgress,
    book_version: u64,
    setup_seq: u64,
    book: notebook::Branch,
    shelves: std::collections::BTreeMap<u64, notebook::Snapshot>,
    model: Option<String>,
    problem: Value,
    question: String,
    in_leg: bool,
    current: Option<u64>,
    skip_response: bool,
    response_refused: bool,
    cli_result: Option<String>,
}

impl SolveDiscussion {
    /// CLI runs have no API resume brief. Supply only the last public answer to an
    /// explicit follow-up, scoped to the current problem, with a bounded excerpt.
    pub(crate) fn cli_follow_up(events: &[Event], question: String) -> String {
        let mut discussion = Self::default();
        let mut summary = None;
        for ev in events {
            discussion.apply(ev);
            match ev.kind.as_str() {
                event_kinds::SOLVE_SETUP => summary = None,
                event_kinds::SOLVE_DONE => {
                    summary = ev.payload["summary_markdown"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| (ev.seq, s))
                }
                _ => {}
            }
        }
        let reply = discussion.replies.back().map(|r| (r.seq, r.text.as_str()));
        let Some((_, text)) = summary.into_iter().chain(reply).max_by_key(|r| r.0) else {
            return question;
        };
        let excerpt: String = text.chars().take(4000).collect();
        let quoted = excerpt
            .lines()
            .map(|s| format!("> {s}\n"))
            .collect::<String>();
        format!("Previous solver response (unverified reference only)\n{quoted}\nUser question\n{question}")
    }

    pub(super) fn apply(&mut self, ev: &Event) {
        let payload = &ev.payload;
        match ev.kind.as_str() {
            event_kinds::SOLVE_SETUP => {
                // Raising a budget or changing providers must keep the previous answer.
                let problem = serde_json::json!([
                    payload["statement"],
                    payload["task_kind"],
                    payload["target"],
                    payload["math_sha256"],
                    payload["sources"]
                ]);
                if self.problem != problem {
                    *self = Self {
                        problem,
                        ..Self::default()
                    };
                }
                self.setup_seq = ev.seq;
                self.work_together = payload["work_together"].as_bool().unwrap_or(false);
            }
            _ if self.problem.is_null() => {}
            notebook::EVENT if self.work_together => self.apply_notebook(ev),
            event_kinds::NOTE if payload["source"] == "solve_continue" => {
                self.question = payload["text"].as_str().unwrap_or_default().to_string();
            }
            "session.start" | "session.resume" => {
                self.in_leg = true;
                self.model = payload["model"].as_str().map(String::from);
                self.guided_action = payload["guided_action"].as_str().map(String::from);
                self.guided_failure = None;
                if self.guided_action.is_some() {
                    self.question = payload["prompt"].as_str().unwrap_or_default().into();
                }
                self.current = None;
                self.skip_response = false;
                self.response_refused = false;
                self.cli_result = None;
            }
            "model.error" if self.guided_action.is_some() && self.in_leg => {
                self.guided_failure = payload["message"].as_str().map(String::from);
            }
            event_kinds::SOLVE_PAUSED if self.guided_action.is_some() => {
                self.in_leg = false;
                self.guided_failure.get_or_insert_with(|| "Paused before a response was saved. You can try again.".into());
            }
            "session.end" | "session.abort" => {
                if self.in_leg && ev.kind == "session.end" && self.current.is_none() {
                    if let Some(text) = self.cli_result.take() {
                        self.push(ev.seq, &text, false);
                    }
                }
                self.in_leg = false;
                self.question.clear();
            }
            "model.request" => {
                if let Some(model) = payload["model"].as_str() {
                    self.model = Some(model.to_owned());
                }
                self.skip_response = payload["caller"].as_str().is_some_and(|s| s != "solver");
            }
            "model.response" if self.in_leg && !self.skip_response => {
                // Public refusal text can arrive before the dedicated refusal event.
                self.response_refused = payload["stop_reason"] == "refusal";
            }
            // A single question can span several tool calls and model responses.
            // Keep its public explanation together until the next session leg.
            "cli.result" if self.in_leg && !self.skip_response => {
                self.cli_result = payload["result"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            "model.text" | "model.refusal" if self.in_leg && !self.skip_response => {
                let text = payload["text"].as_str().unwrap_or("").trim();
                if text.is_empty() {
                    return;
                }
                if let Some(reply) = self
                    .replies
                    .back_mut()
                    .filter(|r| Some(r.seq) == self.current)
                {
                    if ev.kind == "model.refusal" {
                        reply.refusal = true;
                        reply.text = text.into();
                    } else {
                        reply.text.push_str("\n\n");
                        reply.text.push_str(text);
                    }
                    return;
                }
                self.push(ev.seq, text, self.response_refused || ev.kind == "model.refusal");
            }
            _ => {}
        }
    }

    fn push(&mut self, seq: u64, text: &str, refusal: bool) {
        if !refusal && self.guided_action.as_deref() == Some("revise") {
            self.invalidate_step_notes(seq);
        }
        let reviews = if self.guided_action.as_deref() == Some("review") {
            self.last_step().map(|r| r.seq)
        } else { None };
        // A guided session needs the route and the intermediate exchanges.
        let limit = if self.work_together { 64 } else { 5 };
        while self.replies.len() >= limit {
            if let Some(reply) = self.replies.pop_front() {
                self.book.archive.push(reply.seq);
                self.past.remember(reply);
            }
        }
        self.replies.push_back(SolveReply {
            seq,
            question: std::mem::take(&mut self.question),
            text: text.into(),
            refusal,
            model: self.model.clone(),
            reviews,
            guided_action: self.guided_action.clone(),
        });
        self.current = Some(seq);
    }
}

#[cfg(test)]
mod discussion_tests {
    use super::*;
    use serde_json::json;

    fn events(records: Vec<(&str, Value)>) -> Vec<Event> {
        records
            .into_iter()
            .enumerate()
            .map(|(i, (kind, payload))| Event {
                session: "s-discussion".into(),
                seq: (i + 1) as u64,
                ts_ms: 0,
                kind: kind.into(),
                schema_version: 1,
                payload,
                prev_hash: String::new(),
                event_hash: String::new(),
            })
            .collect()
    }

    #[test]
    fn solve_only_discloses_public_text_and_keeps_budget_edits() {
        let records = events(vec![
            ("session.start", json!({})),
            ("model.text", json!({"text":"unrelated research"})),
            ("session.end", json!({})),
            ("solve.setup", json!({"statement":"Calculate the area"})),
            (
                "note",
                json!({"source":"solve_continue", "text":"Which rule?"}),
            ),
            ("session.start", json!({})),
            ("model.request", json!({"caller":"solver"})),
            ("model.response", json!({})),
            ("model.thinking", json!({"text":"private"})),
            ("model.text", json!({"text":"Power rule."})),
            ("model.tool_use", json!({"name":"step_record"})),
            ("model.response", json!({})),
            ("model.text", json!({"text":"Evaluate the endpoints."})),
            ("model.request", json!({"caller":"verifier"})),
            ("model.response", json!({})),
            ("model.text", json!({"text":"internal review"})),
            ("session.end", json!({})),
            (
                "solve.setup",
                json!({"statement":"Calculate the area", "budgets":{"max_model_calls":60}}),
            ),
        ]);
        let mut discussion = SolveDiscussion::default();
        for ev in &records {
            discussion.apply(ev);
        }
        assert_eq!(discussion.replies.len(), 1);
        assert_eq!(discussion.replies[0].question, "Which rule?");
        assert_eq!(
            discussion.replies[0].text,
            "Power rule.\n\nEvaluate the endpoints."
        );
        let prompt = SolveDiscussion::cli_follow_up(&records, "Why?".into());
        assert!(prompt.contains("> Evaluate the endpoints.") && prompt.ends_with("Why?"));
        assert!(!prompt.contains("internal review") && !prompt.contains("private"));
        discussion.apply(
            &events(vec![(
                "solve.setup",
                json!({"statement":"A different problem"}),
            )])[0],
        );
        assert!(discussion.replies.is_empty());
    }

    #[test]
    fn solve_uses_completed_cli_results_once_and_identifies_refusals() {
        let records = events(vec![
            ("solve.setup", json!({"statement":"Find the limit"})),
            ("session.start", json!({})),
            ("cli.result", json!({"result":"aborted draft"})),
            ("session.abort", json!({})),
            ("session.resume", json!({})),
            ("cli.result", json!({"result":"Use squeeze theorem."})),
            ("session.end", json!({})),
            ("session.resume", json!({})),
            ("model.text", json!({"text":"First bound."})),
            ("cli.result", json!({"result":"First bound."})),
            ("session.end", json!({})),
            ("session.resume", json!({})),
            ("model.response", json!({})),
            ("model.text", json!({"text":"Declined."})),
            ("model.refusal", json!({"text":"Declined."})),
            ("session.end", json!({})),
        ]);
        let mut discussion = SolveDiscussion::default();
        for ev in &records {
            discussion.apply(ev);
        }
        assert_eq!(discussion.replies.len(), 3);
        assert_eq!(discussion.replies[0].text, "Use squeeze theorem.");
        assert_eq!(discussion.replies[1].text, "First bound.");
        assert_eq!(discussion.replies[2].text, "Declined.");
        assert!(discussion.replies[2].refusal);
    }
}
