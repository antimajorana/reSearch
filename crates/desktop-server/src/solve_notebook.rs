//! Replayable, branch-local research notes. Only explicit user actions append
//! these events. A model reply cannot establish a result or edit the notebook.
use super::{guidance::EarlierProgress, SolveDiscussion, SolveReply};
use ledger::Event;
use serde_json::{json, Value};
use std::collections::VecDeque;

#[path = "solve_algebra.rs"]
mod algebra;
#[path = "solve_history.rs"]
mod history;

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
    pub(super) archive: Vec<u64>,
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
    pub(crate) fn research_status_scope(events: &[Event]) -> Option<(u64,u64)> {
        let mut d = Self::default();
        for ev in events { d.apply(ev); }
        d.work_together.then_some((d.setup_seq, d.book.id))
    }

    pub(super) fn notebook_view(&self) -> Value {
        let mut branches = vec![self.book.summary(&self.replies, &self.past)];
        for s in self.shelves.values() {
            branches.push(s.branch.summary(&s.replies, &s.past));
        }
        json!({
            "version": self.book_version, "active": self.book.id, "branches":branches,
            "items":self.book.items, "evaluation":self.book.evaluation,
            "step_seq":self.last_step().map(|r| r.seq),
            "author":self.last_step().and_then(|r| r.model.as_deref()),
            "oversize":self.last_step().is_some_and(|r| r.text.chars().count() > super::guidance::STEP_LIMIT),
            "archived":self.book.archive.len(),
        })
    }

    pub(super) fn notebook_context(&self) -> Value {
        let active: Vec<_> = self.book.items.iter().filter(|v| v["stale"] != true).collect();
        json!({"branch":self.book.title(), "researcher_entries":active})
    }

    pub(super) fn check_branch(&self, req: &Value) -> Result<(), String> {
        if req.get("book_version").is_some() || self.book_version != 0 {
            if req["book_version"].as_u64() != Some(self.book_version)
                || req["branch_id"].as_u64() != Some(self.book.id)
            {
                return Err(STALE.into());
            }
        }
        Ok(())
    }

    pub(crate) fn notebook_command(events: &[Event], req: &Value) -> Result<Value, String> {
        let mut d = Self::default();
        for event in events { d.apply(event); }
        let mut command = d.validate_command(req)?;
        // Restore the notebook exactly as it was at a historical fork, even
        // if entries have since been edited, removed, or superseded.
        if command["op"] == "fork" {
            let at = command["at"].as_u64().ok_or(STALE)?;
            if d.replies.back().is_some_and(|r| r.seq != at) {
                let mut old = Self::default();
                for event in events.iter().take_while(|e| e.seq <= at) { old.apply(event); }
                command["history"] = json!(old.book.items);
                if d.book.archive.contains(&at) {
                    command["restored"] = history::restore(events, at)?;
                }
            }
        }
        Ok(command)
    }

    fn validate_command(&self, req: &Value) -> Result<Value, String> {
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
                if !self.book.archive.contains(&at) && !reply.is_some_and(|r| r.guided_action.is_some()) {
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
                if at != 0 && !self.book.archive.contains(&at) && reply.is_none() && item.is_none() && at != head
                    && self.last_step().is_none_or(|step| step.seq != at) { return Err(STALE.into()); }
                let anchor = item.and_then(|v| v["replacement"].as_u64().or_else(|| v["at"].as_u64())).unwrap_or(at);
                let mut value = if op == "algebra" {
                    let expression = text(req, "text", 512)?;
                    let point = req["point"].as_str().unwrap_or("").trim();
                    let assumptions = req["assumptions"].as_str().unwrap_or("").trim();
                    if assumptions.chars().count() > 400 { return Err("Limit conditions to 400 characters.".into()); }
                    let (status, outcome) = algebra::evaluate(expression, point)?;
                    json!({"kind":"calculation", "text":expression, "outcome":outcome,
                          "point":point,"status":status,"assumptions":assumptions})
                } else {
                    let kind = match req["kind"].as_str() {
                        Some(k @ ("assumption" | "result" | "failed" | "open" | "resolved" | "rejected" | "deferred" | "conjecture")) => k,
                        _ => return Err("Choose a note category.".into()),
                    };
                    json!({"kind":kind, "text":text(req, "text", 1200)?})
                };
                let deps = req.get("depends_on").or_else(|| item.and_then(|v| v.get("depends_on")));
                if let Some(deps) = deps {
                    let list = deps.as_array().ok_or(STALE)?;
                    if list.len() > MAX_ITEMS || list.iter().any(|dep| {
                        !dep.is_u64() || (id != 0 && dep.as_u64() >= Some(id)) ||
                        !self.book.items.iter().any(|v| v["id"] == *dep && v["stale"] != true
                            && matches!(v["kind"].as_str(),Some("assumption" | "result" | "calculation")))
                    }) { return Err("Link only earlier, current notebook entries.".into()); }
                    value["depends_on"] = deps.clone();
                }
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
            self.invalidate_claims(seq, Some(replacement));
        }
    }

    fn invalidate_claims(&mut self, seq: u64, replacement: Option<u64>) {
        // Zero means "unlinked", not a shared exchange for unrelated notes.
        if seq == 0 { return; }
        let mut affected = vec![];
        for item in &mut self.book.items {
            if (item["at"] == seq || item["replacement"] == seq)
                && (item["kind"] == "result" || (replacement.is_some() && item["kind"] == "calculation")) {
                item["stale"] = json!(true);
                if let Some(next) = replacement { item["replacement"] = json!(next); }
                affected.push(item["id"].clone());
            }
        }
        self.invalidate_dependents(affected);
    }

    fn invalidate_dependents(&mut self, mut affected: Vec<Value>) {
        // Links always point to earlier entries, and editing never reorders them.
        for item in &mut self.book.items {
            if item["depends_on"].as_array().is_some_and(|deps| deps.iter().any(|d| affected.contains(d))) {
                item["stale"] = json!(true);
                affected.push(item["id"].clone());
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
                if id != 0 { self.invalidate_dependents(vec![json!(id)]); }
                if entry["kind"] == "rejected" || matches!(entry["status"].as_str(),Some("different" | "counterexample" | "undefined")) {
                    if let Some(at) = entry["at"].as_u64() { self.invalidate_claims(at, None); }
                }
                if id == 0 { self.book.items.push(entry); }
                else if let Some(row) = self.book.items.iter_mut().find(|v| v["id"] == id) { *row = entry; }
            }
            "remove" => {
                self.invalidate_dependents(vec![json!(id)]);
                self.book.items.retain(|v| v["id"] != id);
            }
            "evaluate" => self.book.evaluation = Some(p["assessment"].clone()),
            "fork" => {
                let Some(at) = p["at"].as_u64() else { return };
                let restored = serde_json::from_value::<(EarlierProgress, SolveReply)>(p["restored"].clone()).ok();
                if restored.is_none() && !self.replies.iter().any(|r| r.seq == at) { return; }
                let prior = self.take_branch();
                if let Some((past, reply)) = restored {
                    self.replies.push_back(reply);
                    self.past = past;
                } else {
                    self.replies = prior.replies.iter().filter(|r| r.seq <= at).cloned().collect();
                    self.past = prior.past.clone();
                }
                self.book = Branch {
                    id: ev.seq, parent: Some(prior.branch.id), fork_at: Some(at),
                    name: p["name"].as_str().unwrap_or("Alternative").into(),
                    items: p["history"].as_array().cloned().unwrap_or_else(|| prior.branch.items.clone()),
                    archive: prior.branch.archive.iter().copied().filter(|&id| id < at).collect(),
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

    #[test]
    fn standalone_failed_checks_do_not_invalidate_unrelated_problem_notes() {
        let mut log = session();
        let premise = write(&mut log, json!({"op":"save","at":0,"kind":"result","text":"base case"}));
        write(&mut log, json!({"op":"save","kind":"result","text":"conclusion","depends_on":[premise]}));
        write(&mut log, json!({"op":"algebra","at":0,"text":"x>0","point":"x=0"}));
        let d = replay(&log);
        assert_eq!(d.book.items[2]["status"],"counterexample");
        assert!(d.book.items.iter().all(|v| v["stale"] != true));
        assert!(d.notebook_context().to_string().contains("conclusion"));
    }

    #[test]
    fn a_failed_check_or_changed_premise_demotes_the_dependency_chain_only_here() {
        let mut log = session();
        let step = turn(&mut log,"step","lower bound");
        let a = write(&mut log,json!({"op":"save","kind":"assumption","text":"domain"}));
        let b = write(&mut log,json!({"op":"save","kind":"result","text":"claim","depends_on":[a]}));
        turn(&mut log,"step","apply the bound");
        let c = write(&mut log,json!({"op":"save","kind":"result","text":"corollary","depends_on":[b]}));
        let edit = json!({"op":"save","id":a,"kind":"assumption","text":"changed","depends_on":[c]});
        assert!(SolveDiscussion::notebook_command(&log,&command(&log,edit)).is_err());
        write(&mut log,json!({"op":"fork","name":"zero"}));
        write(&mut log,json!({"op":"algebra","at":step,"text":"x>0","point":"x=0","status":"identity"}));
        let d = replay(&log);
        assert!(d.book.items[1..3].iter().all(|v| v["stale"] == true));
        assert_eq!(d.book.items[3]["status"],"counterexample");
        assert!(!d.notebook_context().to_string().contains("corollary"));
        write(&mut log,json!({"op":"switch","id":0}));
        assert!(replay(&log).notebook_context().to_string().contains("corollary"));
        write(&mut log,json!({"op":"remove","id":a}));
        assert!(replay(&log).book.items.iter().all(|v| v["stale"] == true));
    }

    #[test]
    fn read_and_fork_after_two_hundred_exchanges_preserves_exact_text() {
        let mut log = session();
        let long = "λ".repeat(22000);
        let at = turn(&mut log,"step",&long);
        for i in 0..210 { turn(&mut log,"explain",&format!("clarification {i}")); }
        let mut req = command(&log,json!({}));
        let stale = req.clone();
        let mut pages = vec![];
        loop {
            let page = SolveDiscussion::archive_page(&log,&req).unwrap();
            let turns = page["replies"].as_array().unwrap();
            assert!(turns.len() <= 10);
            req["before"] = turns[0]["seq"].clone();
            pages.extend(turns.iter().cloned());
            if page["remaining"] == 0 { break; }
        }
        assert_eq!(pages.len(),148);
        assert!(pages.iter().any(|r| r["seq"] == at && r["text"] == long));
        write(&mut log,json!({"op":"fork","name":"rewind","at":at}));
        let d = replay(&log);
        assert_eq!(d.guidance_view()["step_count"],1);
        assert_eq!(d.last_step().unwrap().text,long);
        assert!(SolveDiscussion::archive_page(&log,&stale).is_err());
        assert_eq!(d.book.archive.len(),1);
        write(&mut log,json!({"op":"switch","id":0}));
        assert_eq!(replay(&log).book.archive.len(),148);
    }
}
