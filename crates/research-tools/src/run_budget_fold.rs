//! Incremental O(1)-per-event [`ModelCallCounter`] matching [`crate::run_budget::count_model_calls_breakdown`].

use std::collections::BTreeMap;

use ledger::{Event, SessionProjection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::run_budget::{
    cli_tool_generation_id, is_cli_route, is_housekeeping_cli_tool, ModelCallBreakdown,
    IDEA_EXCHANGE_EVENT,
};

/// Pure incremental accumulator equivalent to [`crate::run_budget::count_model_calls_breakdown`]
/// over `RunScope::All`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallCounter {
    pub main_loop: u64,
    pub verifier: u64,
    pub strategist: u64,
    pub narrator: u64,
    pub exchange: u64,
    delegate_calls: BTreeMap<String, (u64, u64)>,
    explore_calls: BTreeMap<String, (u64, u64)>,
    unkeyed_delegated: u64,
    #[serde(default)]
    cli_turn: bool,
    #[serde(default)]
    cli_steps_this_turn: u64,
    #[serde(default)]
    last_cli_gen_id: Option<String>,
}

impl SessionProjection for ModelCallCounter {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, event: &Event) {
        ModelCallCounter::apply_event(self, event);
    }
}

impl ModelCallCounter {
    pub fn apply_event(&mut self, ev: &Event) {
        if matches!(ev.kind.as_str(), "session.start" | "session.resume") {
            self.cli_turn = is_cli_route(&ev.payload);
            self.cli_steps_this_turn = 0;
            self.last_cli_gen_id = None;
            return;
        }
        match ev.kind.as_str() {
            "model.request" => self.main_loop = self.main_loop.saturating_add(1),
            "model.tool_use" if self.cli_turn => {
                if is_housekeeping_cli_tool(&ev.payload) {
                    return;
                }
                if let Some(gid) = cli_tool_generation_id(&ev.payload) {
                    if self.last_cli_gen_id.as_deref() == Some(gid) {
                        return;
                    }
                    self.last_cli_gen_id = Some(gid.to_string());
                } else {
                    self.last_cli_gen_id = None;
                }
                self.main_loop = self.main_loop.saturating_add(1);
                self.cli_steps_this_turn = self.cli_steps_this_turn.saturating_add(1);
            }
            "cli.result" if self.cli_turn => {
                let num_turns = payload_u64(&ev.payload, "num_turns");
                let target = num_turns.max(self.cli_steps_this_turn.saturating_add(1));
                self.main_loop = self
                    .main_loop
                    .saturating_add(target.saturating_sub(self.cli_steps_this_turn));
                self.cli_steps_this_turn = 0;
                self.last_cli_gen_id = None;
            }
            "verifier.request" => self.verifier = self.verifier.saturating_add(1),
            "strategist.request" => self.strategist = self.strategist.saturating_add(1),
            "narrator.request" => self.narrator = self.narrator.saturating_add(1),
            IDEA_EXCHANGE_EVENT => self.exchange = self.exchange.saturating_add(1),
            "delegate.turn" => {
                add_turns(&mut self.delegate_calls, &mut self.unkeyed_delegated, &ev.payload, 1, false);
            }
            "delegate.end" => {
                let turns = payload_u64(&ev.payload, "turns");
                add_turns(&mut self.delegate_calls, &mut self.unkeyed_delegated, &ev.payload, turns, true);
            }
            "explore.branch" => {
                let turns = payload_u64(&ev.payload, "turns");
                add_turns(&mut self.explore_calls, &mut self.unkeyed_delegated, &ev.payload, turns, false);
            }
            "explore.end" => {
                let turns = payload_u64(&ev.payload, "turns");
                add_turns(&mut self.explore_calls, &mut self.unkeyed_delegated, &ev.payload, turns, true);
            }
            _ => {}
        }
    }

    pub fn breakdown(&self) -> ModelCallBreakdown {
        let mut delegated = self.unkeyed_delegated;
        for &(turn_events, end_turns) in self.delegate_calls.values() {
            delegated = delegated.saturating_add(turn_events.max(end_turns));
        }
        for &(branch_turns, end_turns) in self.explore_calls.values() {
            delegated = delegated.saturating_add(branch_turns.max(end_turns));
        }
        ModelCallBreakdown {
            main_loop: self.main_loop,
            verifier: self.verifier,
            strategist: self.strategist,
            narrator: self.narrator,
            delegated,
            exchange: self.exchange,
        }
    }

    pub fn total(&self) -> u64 {
        self.breakdown().total()
    }
}

fn non_empty_str<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn payload_u64(payload: &Value, key: &str) -> u64 {
    payload.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn add_turns(
    calls: &mut BTreeMap<String, (u64, u64)>,
    unkeyed: &mut u64,
    payload: &Value,
    turns: u64,
    is_end: bool,
) {
    match non_empty_str(payload, "call_id") {
        Some(id) => {
            if let Some(e) = calls.get_mut(id) {
                if is_end {
                    e.1 = e.1.max(turns);
                } else {
                    e.0 = e.0.saturating_add(turns);
                }
            } else {
                let entry = if is_end { (0, turns) } else { (turns, 0) };
                calls.insert(id.to_string(), entry);
            }
        }
        None => *unkeyed = unkeyed.saturating_add(turns),
    }
}
