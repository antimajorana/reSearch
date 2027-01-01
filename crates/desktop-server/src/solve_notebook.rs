//! Replayable, branch-local research notes. Only explicit user actions append
//! these events. A model reply cannot establish a result or edit the notebook.
use super::{guidance::EarlierProgress, SolveDiscussion, SolveReply};
use ledger::Event;
use serde_json::{json, Value};
use std::collections::VecDeque;

#[path = "solve_algebra.rs"]
mod algebra;

pub(super) const EVENT: &str = "solve.notebook";
const FULL: &str = "Notebook full. Shorten or remove an entry before adding more.";
const STALE: &str = "The branch or notebook changed. Reopen this session before editing.";
const MAX_ITEMS: usize = 32;
const MAX_CHARS: usize = 12000;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub(super) struct Branch {
    id: u64,
    name: String,
    parent: Option<u64>,
    fork_at: Option<u64>,
    items: Vec<Value>,
    evaluation: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Snapshot {
    branch: Branch,
    replies: VecDeque<SolveReply>,
    past: EarlierProgress,
    failure: Option<String>,
    action: Option<String>,
    question: String,
}

fn short(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if out.len() < s.len() { out.push('…'); }
    out
}

fn text<'a>(req: &'a Value, field: &str, max: usize) -> Result<&'a str, String> {
    let s = req[field].as_str().unwrap_or("").trim();
    if s.is_empty() || s.chars().count() > max {
        Err(format!("Enter between 1 and {max} characters for {field}."))
    } else { Ok(s) }
}

impl Branch {
    fn title(&self) -> &str {
        if self.name.is_empty() { "Main" } else { &self.name }
    }

    fn summary(&self, replies: &VecDeque<SolveReply>, past: &EarlierProgress) -> Value {
        let step = replies.iter().rev().chain(past.last_step.iter())
            .find(|r| !r.refusal && matches!(r.guided_action.as_deref(), Some("approaches" | "step" | "revise")));
        let questions = self.items.iter().filter(|v| v["kind"] == "open").count();
        let results: Vec<_> = self.items.iter().filter(|v| v["kind"] == "result" && v["stale"] != true)
            .map(|v| short(v["text"].as_str().unwrap_or_default(), 300)).collect();
        json!({"id":self.id, "name":self.title(), "parent":self.parent, "fork_at":self.fork_at,
               "preview":step.map(|r| short(&r.text, 900)), "questions":questions, "results":results})
    }
}

impl SolveDiscussion {
    pub(super) fn notebook_view(&self) -> Value {
        let mut branches = vec![self.book.summary(&self.replies, &self.past)];
        for s in self.shelves.values() {
            branches.push(s.branch.summary(&s.replies, &s.past));
        }
        json!({
            "version": self.book_version, "active": self.book.id, "branches":branches,
            "items":self.book.items, "evaluation":self.book.evaluation,
            "step_seq":self.last_step().map(|r| r.seq),
        })
    }

    pub(super) fn notebook_context(&self) -> Value {
        let active: Vec<_> = self.book.items.iter().filter(|v| v["stale"] != true).collect();
        json!({"branch":self.book.title(), "researcher_entries":active})
    }

    pub(super) fn check_branch(&self, req: &Value) -> Result<(), String> {
        if (req.get("book_version").is_some() || self.book_version != 0)
            && (req["book_version"].as_u64() != Some(self.book_version)
                || req["branch_id"].as_u64() != Some(self.book.id))
        {
            return Err(STALE.into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn notebook_command(events: &[Event], req: &Value) -> Result<Value, String> {
        Self::notebook_command_with_worker(events, req, None)
    }

    pub(crate) fn notebook_command_with_worker(
        events: &[Event],
        req: &Value,
        worker_factory: Option<&mut dyn FnMut() -> Option<worker::Worker>>,
    ) -> Result<Value, String> {
        let mut d = Self::default();
        for event in events { d.apply(event); }
        let mut command = d.validate_command(req, worker_factory)?;
        // Restore the notebook exactly as it was at a historical fork, even
        // if entries have since been edited, removed, or superseded.
        if command["op"] == "fork" {
            let at = command["at"].as_u64().ok_or(STALE)?;
            if d.replies.back().is_some_and(|r| r.seq != at) {
                let mut old = Self::default();
                for event in events.iter().take_while(|e| e.seq <= at) { old.apply(event); }
                command["history"] = json!(old.book.items);
            }
        }
        Ok(command)
    }

    fn validate_command(
        &self,
        req: &Value,
        worker_factory: Option<&mut dyn FnMut() -> Option<worker::Worker>>,
    ) -> Result<Value, String> {
        if !self.work_together { return Err("Enable Work together to use the notebook.".into()); }
        self.check_branch(req)?;
        let head = self.replies.back().map_or(0, |r| r.seq);
        if req["reply_to"].as_u64() != Some(head) || req["setup_seq"].as_u64() != Some(self.setup_seq) {
            return Err(STALE.into());
        }
        let op = req["op"].as_str().ok_or("Choose a notebook operation.")?;
        let id = req["id"].as_u64().unwrap_or(0);
        let at = req["at"].as_u64().unwrap_or(head);
        if req.get("id").is_some_and(|id| !id.is_u64()) || req.get("at").is_some_and(|at| !at.is_u64()) {
            return Err(STALE.into());
        }
        let item = self.book.items.iter().find(|v| v["id"].as_u64() == Some(id));
        let reply = self.replies.iter().find(|r| r.seq == at && !r.refusal);
        let mut event = match op {
            "fork" => {
                if self.shelves.len() >= 11 { return Err("This problem already has 12 branches.".into()); }
                if !reply.is_some_and(|r| r.guided_action.is_some()) {
                    return Err("Choose a saved exchange to branch from.".into());
                }
                let name = text(req, "name", 64)?;
                if self.book.title().eq_ignore_ascii_case(name)
                    || self.shelves.values().any(|s| s.branch.title().eq_ignore_ascii_case(name))
                { return Err("That branch name is already in use.".into()); }
                json!({"name":name, "at":at})
            }
            "switch" if req["id"].is_u64() && self.shelves.contains_key(&id) => json!({"id":id}),
            "remove" if item.is_some() => json!({"id":id}),
            "save" | "algebra" => {
                if id != 0 && item.is_none() { return Err(STALE.into()); }
                if id != 0 && (op == "algebra" || item.is_some_and(|v| v["kind"] == "calculation")) {
                    return Err("Run a new calculation to change an exact check.".into());
                }
                if id == 0 && self.book.items.len() >= MAX_ITEMS { return Err(FULL.into()); }
                if at != 0 && reply.is_none() && item.is_none() && at != head
                    && self.last_step().is_none_or(|step| step.seq != at) { return Err(STALE.into()); }
                let anchor = item.and_then(|v| v["replacement"].as_u64().or_else(|| v["at"].as_u64())).unwrap_or(at);
                let mut value = if op == "algebra" {
                    let expression = text(req, "text", 512)?;
                    let outcome = match algebra::check(expression) {
                        Ok(msg) => msg,
                        Err(poly_err) => {
                            let mut temp_worker = worker_factory.and_then(|f| f());
                            if temp_worker.is_some() {
                                algebra::check_identity_extended(expression, temp_worker.as_mut())?
                            } else {
                                return Err(poly_err.to_string());
                            }
                        }
                    };
                    json!({"kind":"calculation", "text":expression, "outcome":outcome})
                } else {
                    let kind = match req["kind"].as_str() {
                        Some(k @ ("assumption" | "result" | "failed" | "open" | "resolved")) => k,
                        _ => return Err("Choose a note category.".into()),
                    };
                    json!({"kind":kind, "text":text(req, "text", 1200)?})
                };
                let count = self.book.items.iter().filter(|v| v["id"] != id)
                    .map(|v| v["text"].as_str().unwrap_or("").chars().count()).sum::<usize>();
                if count + value["text"].as_str().unwrap_or("").chars().count() > MAX_CHARS {
                    return Err(FULL.into());
                }
                value["at"] = json!(anchor);
                json!({"id":id, "entry":value})
            }
            "evaluate" => {
                let step = self.last_step().ok_or("Evaluate at least one proposed step first.")?;
                let ratings = req["ratings"].as_array().ok_or("Rate the session before saving.")?;
                if ratings.len() != 4 || !ratings.iter().all(|v| matches!(v.as_u64(), Some(0..=2))) {
                    return Err("Score all four criteria from 0 to 2.".into());
                }
                let note = req["comment"].as_str().unwrap_or("").trim();
                if note.chars().count() > 900 { return Err("Use at most 900 characters.".into()); }
                json!({"assessment":{"at":head, "step":step.seq, "model":step.model,
                    "ratings":ratings, "comment":note}})
            }
            _ => return Err("Unknown or unavailable notebook operation.".into()),
        };
        event["op"] = json!(op);
        event["branch"] = json!(self.book.id);
        Ok(event)
    }

    pub(super) fn invalidate_step_notes(&mut self, replacement: u64) {
        if let Some(seq) = self.last_step().map(|r| r.seq) {
            for item in &mut self.book.items {
                if (item["at"] == seq || item["replacement"] == seq) && item["kind"] == "result" {
                    item["stale"] = json!(true);
                    item["replacement"] = json!(replacement);
                }
            }
        }
    }

    fn take_branch(&mut self) -> Snapshot {
        Snapshot {
            branch: std::mem::take(&mut self.book),
            replies: std::mem::take(&mut self.replies),
            past: std::mem::take(&mut self.past),
            question: std::mem::take(&mut self.question),
            action: self.guided_action.take(),
            failure: self.guided_failure.take(),
        }
    }

    pub(super) fn apply_notebook(&mut self, ev: &Event) {
        let p = &ev.payload;
        if p["branch"].as_u64() != Some(self.book.id) { return; }
        let id = p["id"].as_u64().unwrap_or(0);
        match p["op"].as_str().unwrap_or("") {
            "save" | "algebra" => {
                let mut entry = p["entry"].clone();
                if !entry.is_object() { return; }
                entry["id"] = json!(if id == 0 { ev.seq } else { id });
                entry["updated"] = json!(ev.seq);
                if id == 0 { self.book.items.push(entry); }
                else if let Some(row) = self.book.items.iter_mut().find(|v| v["id"] == id) { *row = entry; }
            }
            "remove" => self.book.items.retain(|v| v["id"] != id),
            "evaluate" => self.book.evaluation = Some(p["assessment"].clone()),
            "fork" => {
                let Some(at) = p["at"].as_u64() else { return };
                if !self.replies.iter().any(|r| r.seq == at) { return; }
                let prior = self.take_branch();
                self.replies = prior.replies.iter().filter(|r| r.seq <= at).cloned().collect();
                self.past = prior.past.clone();
                self.book = Branch {
                    id: ev.seq, parent: Some(prior.branch.id), fork_at: Some(at),
                    name: p["name"].as_str().unwrap_or("Alternative").into(),
                    items: p["history"].as_array().cloned().unwrap_or_else(|| prior.branch.items.clone()),
                    evaluation: None,
                };
                self.shelves.insert(prior.branch.id, prior);
            }
            "switch" => {
                let Some(target) = self.shelves.remove(&id) else { return };
                let prior = self.take_branch();
                self.shelves.insert(prior.branch.id, prior);
                self.replies = target.replies;
                self.book = target.branch;
                self.past = target.past;
                self.question = target.question;
                self.guided_failure = target.failure;
                self.guided_action = target.action;
            }
            _ => return,
        }
        self.current = None;
        self.book_version = ev.seq;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn append(events: &mut Vec<Event>, kind: &str, payload: Value) -> u64 {
        let seq = events.len() as u64 + 1;
        events.push(Event {
            session: "test".into(), seq, ts_ms: 0, kind: kind.into(), schema_version: 1,
            payload, prev_hash: String::new(), event_hash: String::new(),
        });
        seq
    }

    fn session() -> Vec<Event> {
        let mut events = vec![];
        append(&mut events, "solve.setup", json!({"statement":"integrate", "work_together":true}));
        turn(&mut events, "approaches", "two routes");
        events
    }

    fn turn(events: &mut Vec<Event>, action: &str, text: &str) -> u64 {
        append(events, "session.start", json!({"guided_action":action, "prompt":"try substitution", "model":"A"}));
        let id = append(events, "model.text", json!({"text":text}));
        append(events, "session.end", json!({}));
        id
    }

    fn replay(events: &[Event]) -> SolveDiscussion {
        let mut d = SolveDiscussion::default();
        for event in events { d.apply(event); }
        d
    }

    fn command(events: &[Event], mut req: Value) -> Value {
        let d = replay(events);
        req["branch_id"] = json!(d.book.id);
        req["book_version"] = json!(d.book_version);
        req["setup_seq"] = json!(d.setup_seq);
        req["reply_to"] = json!(d.replies.back().map(|r| r.seq).unwrap_or_default());
        req
    }

    fn write(events: &mut Vec<Event>, req: Value) -> u64 {
        let payload = SolveDiscussion::notebook_command(events, &command(events, req)).unwrap();
        append(events, EVENT, payload)
    }

    #[test]
    fn historical_fork_restores_notes_before_edits_and_switch_preserves_both_futures() {
        let mut log = session();
        let item = write(&mut log, json!({"op":"save","kind":"assumption","text":"old assumption"}));
        let step = turn(&mut log, "step", "shared");
        write(&mut log, json!({"op":"save","id":item,"kind":"assumption","text":"new assumption"}));
        turn(&mut log, "step", "main only");
        let stale = command(&log, json!({"op":"remove","id":item}));
        let branch = write(&mut log, json!({"op":"fork","at":step,"name":"alternative"}));
        assert!(SolveDiscussion::notebook_command(&log, &stale).is_err());
        let d = replay(&log);
        assert_eq!(d.book.items[0]["text"], "old assumption");
        assert_eq!(d.guidance_view()["step_count"], 1);
        assert_eq!(d.last_step().unwrap().text, "shared");
        write(&mut log, json!({"op":"remove","id":item}));
        turn(&mut log, "step", "alternative only");
        write(&mut log, json!({"op":"switch","id":0}));
        let d = replay(&log);
        assert_eq!(d.book.items[0]["text"], "new assumption");
        assert_eq!(d.last_step().unwrap().text, "main only");
        assert!(!d.notebook_context().to_string().contains("alternative"));
        write(&mut log, json!({"op":"switch","id":branch}));
        let d = replay(&log);
        assert!(d.book.items.is_empty());
        assert_eq!(d.last_step().unwrap().text, "alternative only");
        assert_eq!(d.guidance_view()["step_count"], 2);
    }

    #[test]
    fn reviews_and_questions_pause_and_a_revision_requires_reconfirmation() {
        let mut log = session();
        let step = turn(&mut log, "step", "first proposal");
        let id = write(&mut log, json!({"op":"save","kind":"result","text":"claim"}));
        turn(&mut log, "challenge", "what about zero?");
        turn(&mut log, "review", "inconclusive");
        let d = replay(&log);
        assert_eq!(d.replies.back().unwrap().reviews, Some(step));
        assert_eq!(d.guidance_view()["step_count"], 1);
        assert!(d.notebook_context().to_string().contains("claim"));
        let revised = turn(&mut log, "revise", "exclude zero");
        let d = replay(&log);
        assert_eq!(d.book.items[0]["stale"], true);
        assert!(!d.notebook_context().to_string().contains("claim"));
        write(&mut log, json!({"op":"save","id":id,"kind":"result","text":"corrected claim"}));
        write(&mut log, json!({"op":"evaluate","ratings":[0,1,2,2],"comment":"private grading"}));
        let d = replay(&log);
        assert!(d.notebook_context().to_string().contains("corrected claim"));
        assert_eq!(d.book.items[0]["at"], revised);
        turn(&mut log, "revise", "also exclude negative values");
        assert_eq!(replay(&log).book.items[0]["stale"], true);
        assert!(!d.notebook_context().to_string().contains("private grading"));
        assert_eq!(d.notebook_view()["evaluation"]["model"], "A");
    }

    #[test]
    fn refused_revision_preserves_an_accepted_result_during_and_after_replay() {
        let mut log = session();
        let step = turn(&mut log, "step", "First proposal");
        write(&mut log, json!({"op":"save","kind":"result","text":"Accepted claim"}));
        let accepted = replay(&log).book.items[0].clone();

        append(&mut log, "session.resume", json!({"guided_action":"revise", "prompt":"Review the premise"}));
        append(&mut log, "model.response", json!({"stop_reason":"refusal"}));
        let reply = append(&mut log, "model.text", json!({"text":"Unable to revise this step."}));
        let partial = replay(&log);
        assert!(partial.replies.back().unwrap().refusal);
        assert_eq!(partial.book.items[0], accepted);

        append(&mut log, "model.refusal", json!({"text":"Unable to revise this step."}));
        append(&mut log, "session.end", json!({"stop_reason":"refusal"}));
        let refused = replay(&log);
        assert_eq!(refused.replies.back().unwrap().seq, reply);
        assert!(refused.replies.back().unwrap().refusal);
        assert_eq!(refused.last_step().unwrap().seq, step);
        assert_eq!(refused.book.items[0], accepted);

        let revised = turn(&mut log, "revise", "Corrected proposal");
        let corrected = replay(&log);
        assert_eq!(corrected.book.items[0]["stale"], true);
        assert_eq!(corrected.book.items[0]["replacement"], revised);
    }

    #[test]
    fn calculations_are_computed_on_the_server_and_assessments_are_bounded() {
        let mut log = session();
        turn(&mut log, "step", "square");
        let id = write(&mut log, json!({"op":"algebra","text":"(x+1)^2=x^2+1","outcome":"fabricated"}));
        assert!(replay(&log).book.items[0]["outcome"].as_str().unwrap().contains("disagree at"));
        for invalid in [
            json!({"op":"save","kind":"calculation","text":"unchecked"}),
            json!({"op":"save","id":id,"kind":"result","text":"rewrite receipt"}),
            json!({"op":"algebra","text":"x/x=1"}),
            json!({"op":"evaluate","ratings":[1,2,3,0]}),
            json!({"op":"fork","name":"main"}),
            json!({"op":"fork","name":"fake","at":555}),
        ] {
            assert!(SolveDiscussion::notebook_command(&log, &command(&log, invalid)).is_err());
        }
    }

    #[test]
    fn notes_survive_rollover_and_budget_changes_but_do_not_cross_problems() {
        let mut log = session();
        let at = turn(&mut log, "step", "still current");
        for _ in 0..70 { turn(&mut log, "explain", "clarification"); }
        write(&mut log, json!({"op":"save","kind":"failed","at":at,"text":"dead end"}));
        append(&mut log, "solve.setup", json!({"statement":"integrate","work_together":true,"budgets":{"max_model_calls":120}}));
        let d = replay(&log);
        assert_eq!(d.book.items.len(), 1);
        assert_eq!(d.guidance_view()["step_count"], 1);
        assert_eq!(d.last_step().unwrap().seq, at);
        append(&mut log, "solve.setup", json!({"statement":"different","work_together":true}));
        assert!(replay(&log).book.items.is_empty());
    }
}
