//! A guided session waits at a durable boundary between requests. No open
//! approval, live worker or browser connection is necessary while the user thinks.
use super::{SolveDiscussion, SolveReply};
use agent::solve_prompts::GuidedSolveTurn;
use ledger::Event;
use research_tools::solve_model::{event_kinds, SolveSetup};
use serde_json::{json, Value};

/// When the visible history rolls over, retain the current method, the
/// researcher's initial choice and the numbering of the remaining steps.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct EarlierProgress {
    comparison: Option<SolveReply>,
    pub(super) last_step: Option<SolveReply>,
    direction: Option<String>,
    steps: usize,
}

impl EarlierProgress {
    pub(super) fn remember(&mut self, reply: SolveReply) {
        if reply.refusal {
            return;
        }
        match reply.guided_action.as_deref() {
            Some("approaches") => {
                *self = Self {
                    comparison: Some(reply),
                    ..Self::default()
                };
            }
            Some("step") => {
                self.steps += 1;
                self.direction.get_or_insert_with(|| reply.question.clone());
                self.last_step = Some(reply);
            }
            Some("revise") => self.last_step = Some(reply),
            _ => {}
        }
    }
}

fn excerpt(text: &str, limit: usize) -> String {
    let mut result: String = text.chars().take(limit).collect();
    if result.len() < text.len() {
        result.push('…');
    }
    result
}

fn exchange(reply: &SolveReply) -> Value {
    json!({
        "action": reply.guided_action,
        "user_direction": excerpt(&reply.question, 1800),
        "proposed_work": excerpt(&reply.text, 3600),
    })
}

impl SolveDiscussion {
    pub(crate) fn enabled(events: &[Event]) -> bool {
        events
            .iter()
            .rev()
            .find(|e| e.kind == event_kinds::SOLVE_SETUP)
            .is_some_and(|e| e.payload["work_together"] == true)
    }

    fn last_comparison(&self) -> Option<&SolveReply> {
        self.replies
            .iter()
            .rev()
            .find(|r| !r.refusal && r.guided_action.as_deref() == Some("approaches"))
            .or(self.past.comparison.as_ref())
    }

    pub(super) fn last_step(&self) -> Option<&SolveReply> {
        let start = self.last_comparison()?.seq;
        self.replies
            .iter()
            .rev()
            .find(|r| !r.refusal && matches!(r.guided_action.as_deref(), Some("step" | "revise")))
            .or(self.past.last_step.as_ref())
            .filter(|r| r.seq > start)
    }

    fn earlier_steps(&self) -> usize {
        if self.last_comparison() == self.past.comparison.as_ref() {
            self.past.steps
        } else {
            0
        }
    }

    fn chosen_direction(&self) -> Option<&str> {
        if self.earlier_steps() > 0 {
            self.past.direction.as_deref()
        } else {
            self.current_steps().next().map(|r| r.question.as_str())
        }
    }

    fn current_steps(&self) -> impl Iterator<Item = &SolveReply> {
        let start = self.last_comparison().map_or(0, |row| row.seq);
        self.replies.iter().filter(move |r| {
            r.seq > start && !r.refusal && r.guided_action.as_deref() == Some("step")
        })
    }

    pub(crate) fn guidance_view(&self) -> Value {
        if !self.work_together {
            return Value::Null;
        }
        json!({
            "notebook": self.notebook_view(),
            "setup_seq": self.setup_seq,
            "approaches_seq": self.last_comparison().map(|r| r.seq),
            "step_count": self.earlier_steps() + self.current_steps().count(),
            "steps_before_window": self.past.steps,
            "direction": self.chosen_direction(),
            "last_seq": self.replies.back().map(|r| r.seq),
            "failure": self.guided_failure,
            "pending_action": self.guided_action,
            "pending_note": self.question,
        })
    }

    fn action(&self, req: &Value, note: &str) -> Result<&'static str, String> {
        self.check_branch(req)?;
        if req.get("setup_seq").is_some() && req["setup_seq"].as_u64() != Some(self.setup_seq) {
            return Err("The problem setup changed. Reopen this session.".into());
        }
        if let Some(seq) = req.get("reply_to") {
            if seq.as_u64() != Some(self.replies.back().map_or(0, |r| r.seq)) {
                return Err(
                    "The conversation changed. Reopen this session before sending your direction."
                        .into(),
                );
            }
        }
        let first = self.last_comparison().is_none();
        let requested = match req.get("guided_action") {
            None if first => "approaches",
            None => "step",
            Some(action) => action.as_str().ok_or("Choose a valid discussion action.")?,
        };
        match requested {
            "approaches" => Ok("approaches"),
            _ if first => Err("Compare approaches before taking a step.".into()),
            "step" if note.trim().is_empty() && self.chosen_direction().is_none() => {
                Err("Choose an approach or write your own direction first.".into())
            }
            "step" => Ok("step"),
            "revise" if self.last_step().is_none() => Err("Take a step before revising it.".into()),
            "revise" if note.trim().is_empty() => {
                Err("Describe what needs to change in this step.".into())
            }
            "revise" => Ok("revise"),
            "explain" => Ok("explain"),
            "check" => Ok("check"),
            "challenge" => Ok("challenge"),
            "review" if self.last_step().is_none() => Err("Take a step before requesting a review.".into()),
            "review" => Ok("review"),
            "recap" => Ok("recap"),
            _ => Err("Choose a valid discussion action.".into()),
        }
    }

    pub(crate) fn prepare_turn(
        events: &[Event],
        setup: &SolveSetup,
        req: &Value,
        note: &str,
    ) -> Result<Option<GuidedSolveTurn>, String> {
        if !Self::enabled(events) {
            if req.get("guided_action").is_some() {
                return Err(
                    "Enable Work together in Solve setup before taking a guided step.".into(),
                );
            }
            return Ok(None);
        }
        let mut discussion = Self::default();
        for event in events {
            discussion.apply(event);
        }
        let action = discussion.action(req, note)?;
        if action == "review" {
            let step = discussion.last_step().ok_or("Choose a step to review.")?;
            let verifier = &setup.roles.verifier;
            let name = verifier.model.trim();
            if name.is_empty() || verifier.provider.trim().is_empty() {
                return Err("Select a second model in Edit setup first.".into());
            }
            let provider = agent::ProviderKind::parse(&verifier.provider)?;
            let chosen = provider.resolve_model(name);
            let author = step.model.as_deref().ok_or("The author of this step is unknown. Use Check my work instead.")?;
            if chosen.eq_ignore_ascii_case(author) || name.eq_ignore_ascii_case(author)
                || name.eq_ignore_ascii_case(setup.roles.solver.model.trim()) {
                return Err("Select a different model for a second opinion in Edit setup.".into());
            }
            if step.text.chars().count() > 16000 {
                return Err("This step is too long to review intact. Ask for a shorter revision.".into());
            }
        }
        // Pin the chosen method and the user's corrections even when the initial
        // exchange has fallen outside the recent history window.
        let mut turns: Vec<_> = discussion
            .replies
            .iter()
            .rev()
            .filter(|r| !r.refusal)
            .take(5)
            .collect();
        turns.reverse();
        let oldest = turns.first().map_or(0, |r| r.seq);
        let earlier: Vec<_> = discussion
            .replies
            .iter()
            .filter(|r| r.seq < oldest && !r.refusal && !r.question.trim().is_empty())
            .rev()
            .take(12)
            .map(|r| excerpt(&r.question, 400))
            .collect();
        let earlier_steps: Vec<_> = discussion
            .replies
            .iter()
            .rev()
            .filter(|r| {
                r.seq < oldest
                    && !r.refusal
                    && matches!(
                        r.guided_action.as_deref(),
                        Some("step" | "revise" | "recap")
                    )
            })
            .take(12)
            .map(|r| json!({"action":r.guided_action, "excerpt":excerpt(&r.text, 800)}))
            .collect();
        let problem = json!({
            "statement": setup.statement, "task": setup.task_kind, "target": setup.target,
            "conventions": setup.conventions, "assumptions": setup.assumptions,
            "symbols": setup.symbols, "dimensions": setup.dimensions,
        });
        // Give a reviewer the step and its premises, without earlier review verdicts.
        let history = if action == "review" {
            let step = discussion.last_step().ok_or("There is no step to review.")?;
            let mut prior = discussion.replies.iter().rev()
                .filter(|r| r.seq < step.seq && !r.refusal &&
                    matches!(r.guided_action.as_deref(), Some("step" | "revise")))
                .take(5).map(exchange).collect::<Vec<_>>();
            prior.reverse();
            json!({"notebook":discussion.notebook_context(), "prior_proposals":prior,
                   "step_to_review":step.text, "question":step.question, "step_id":step.seq})
        } else { json!({
            "notebook":discussion.notebook_context(),
            "earlier_approaches": discussion.last_comparison().filter(|r| r.seq < oldest).map(exchange),
            "initial_direction": discussion.chosen_direction().map(|s| excerpt(s, 1800)),
            "current_step_if_outside_recent_exchanges": discussion.last_step().filter(|r| r.seq < oldest).map(exchange),
            "earlier_step_excerpts": earlier_steps.into_iter().rev().collect::<Vec<_>>(),
            "earlier_user_notes": earlier.into_iter().rev().collect::<Vec<_>>(),
            "recent_exchanges": turns.into_iter().map(exchange).collect::<Vec<_>>(),
        }) };
        let message = format!(
            "Problem and assumptions\n{problem}\n\nQuoted work so far (tentative)\n{history}\n\n\
             Requested action: {action}\nUser direction for this turn\n{}",
            note.trim()
        );
        Ok(Some(GuidedSolveTurn { action, message }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(d: &mut SolveDiscussion, seq: u64, action: &str, question: &str, refusal: bool) {
        d.guided_action = Some(action.into());
        d.question = question.into();
        d.push(seq, "Public response", refusal);
    }

    #[test]
    fn solve_waits_for_a_real_choice_and_rejects_stale_turns() {
        let mut d = SolveDiscussion {
            work_together: true,
            ..Default::default()
        };
        let blank = json!({});
        let step = json!({"guided_action":"step"});
        assert_eq!(d.action(&blank, "").unwrap(), "approaches");
        assert!(d.action(&step, "skip ahead").is_err());
        answer(&mut d, 4, "approaches", "", true);
        assert!(d.action(&step, "skip ahead").is_err());
        answer(&mut d, 8, "approaches", "", false);
        assert!(d
            .action(&json!({"guided_action":"revise"}), "Tighten this.")
            .is_err());
        assert!(d.action(&blank, " ").is_err());
        assert!(d.action(&json!({"guided_action":"finish"}), "").is_err());
        assert!(d.action(&json!({"reply_to":4}), "Substitute").is_err());
        assert_eq!(
            d.action(&json!({"reply_to":8}), "Substitute").unwrap(),
            "step"
        );
        answer(&mut d, 10, "explain", "Why?", false);
        answer(&mut d, 14, "step", "Substitute", true);
        assert_eq!(d.guidance_view()["step_count"], 0);
        assert!(d.action(&blank, "").is_err());
    }

    #[test]
    fn solve_keeps_the_method_when_history_rolls_over_and_resets_it_on_request() {
        let mut d = SolveDiscussion {
            work_together: true,
            ..Default::default()
        };
        answer(&mut d, 1, "approaches", "", false);
        answer(&mut d, 2, "step", "Use an elementary bound", false);
        for n in 3..=72 {
            answer(
                &mut d,
                n,
                if n % 2 == 0 { "step" } else { "check" },
                "",
                false,
            );
        }
        let view = d.guidance_view();
        assert_eq!(view["direction"], "Use an elementary bound");
        assert_eq!(view["approaches_seq"], 1);
        assert_eq!(view["step_count"], 36);
        assert_eq!(view["steps_before_window"], 4);
        assert_eq!(d.action(&json!({}), "").unwrap(), "step");
        answer(&mut d, 73, "approaches", "Try something else", false);
        assert_eq!(d.guidance_view()["step_count"], 0);
        assert!(d.guidance_view()["direction"].is_null());
        assert!(d.action(&json!({}), "").is_err());
        answer(&mut d, 74, "step", "Use induction", false);
        assert_eq!(d.guidance_view()["direction"], "Use induction");
        let revise = json!({"guided_action":"revise"});
        assert!(d.action(&revise, "").is_err());
        assert_eq!(
            d.action(&revise, "Include the base case.").unwrap(),
            "revise"
        );
        answer(&mut d, 75, "revise", "Include the base case.", false);
        assert_eq!(d.guidance_view()["step_count"], 1);
        assert_eq!(d.last_step().unwrap().seq, 75);
    }
}
