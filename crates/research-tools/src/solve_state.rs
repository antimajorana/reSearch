//! Incremental state fold from ledger events to [`SolveState`] (package S2).
//!
//! Pure code: no I/O, no ledger writes, no tool definitions. Folding a sequence
//! one event at a time, all at once, or continuing from any prefix produces the
//! exact same [`SolveState`].

#[path = "solve_state_fold.rs"]
mod fold;

pub(crate) use self::fold::extract_exprs_out;
use self::fold::{
    parse_evidence_quote, parse_proof_entry, parse_proof_verification, parse_solve_ack,
    parse_solve_checkpoint, parse_solve_done, parse_solve_paused, parse_solve_target,
    parse_tool_result,
};
use crate::proof_dag::tool_reference_matches;
use crate::solve_checkpoint::{compute_all_node_states, StepNodeState};
use crate::solve_model::{
    event_kinds, EvidenceQuoteRecord, HandleRef, QuoteRef, ReceiptProcess, SolveAck, SolveArtifact,
    SolveCheck, SolveCheckpoint, SolveDone, SolveEntry, SolveExpr, SolveLockedTarget, SolvePaused,
    SolvePlan, SolveReceipt, SolveReview, SolveRunStatus, SolveSetup, StepEntryType,
};
use crate::solve_status::{badge_for_step, compute_all_tiers, StepBadge, StepTier};
use ledger::Event;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// A `tool.request` awaiting its matching `tool.result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InFlightTool {
    pub tool: String,
    pub request_seq: u64,
    #[serde(default)]
    pub caller: Option<String>,
}

/// Derived in-memory Solve session state (`solve.md` 4.2). Never stored in the ledger.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SolveState {
    pub started: bool,
    pub setup: Option<SolveSetup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked_target: Option<SolveLockedTarget>,
    pub plan: Option<SolvePlan>,
    pub entries: Vec<SolveEntry>,
    pub entry_index: BTreeMap<String, usize>,
    pub handles: BTreeMap<HandleRef, SolveExpr>,
    pub checks: Vec<SolveCheck>,
    pub reviews: Vec<SolveReview>,
    pub acks: Vec<SolveAck>,
    pub quotes: BTreeMap<u64, EvidenceQuoteRecord>,
    pub receipts: BTreeMap<String, SolveReceipt>,
    pub in_flight_tools: BTreeMap<String, InFlightTool>,
    pub tiers: BTreeMap<String, StepTier>,
    #[serde(default)]
    pub node_states: BTreeMap<String, StepNodeState>,
    pub pending_runs: Vec<String>,
    pub gate_bounces: u32,
    pub run_status: SolveRunStatus,
    pub last_paused: Option<SolvePaused>,
    pub last_checkpoint: Option<SolveCheckpoint>,
    pub done: Option<SolveDone>,
    #[serde(default)]
    pub done_history: Vec<SolveDone>,
    /// An automatic repair round started after the latest `solve.done` and has not finished:
    /// a pause inside it must not replace "Done with open items" (D6).
    #[serde(default)]
    pub repair_after_done: bool,
    pub artifacts: Vec<SolveArtifact>,
    pub upto_seq: u64,
}

impl SolveState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_events(events: &[Event]) -> Self {
        let mut state = Self::new();
        state.apply_slice(events);
        state
    }

    pub fn apply_slice(&mut self, events: &[Event]) {
        for ev in events {
            self.apply(ev);
        }
    }

    pub fn entry(&self, entry_id: &str) -> Option<&SolveEntry> {
        self.entry_index.get(entry_id).and_then(|&idx| self.entries.get(idx))
    }

    pub fn tier(&self, entry_id: &str) -> Option<&StepTier> {
        self.tiers.get(entry_id)
    }

    pub fn node_state(&self, entry_id: &str) -> Option<&StepNodeState> {
        self.node_states.get(entry_id)
    }

    pub fn checkpoint_summary(&self) -> crate::solve_checkpoint::SolveCheckpoint {
        crate::solve_checkpoint::SolveCheckpoint::from_state(self)
    }

    pub fn badge(&self, entry_id: &str) -> Option<StepBadge> {
        badge_for_step(self, entry_id)
    }

    pub fn active_entries(&self) -> Vec<&SolveEntry> {
        self.entries.iter().filter(|e| e.superseded_by.is_none()).collect()
    }

    /// The newest active `final_answer` recorded after `final_entry_id`, e.g. by a repair round
    /// that stopped before `solve_finish`; live views evaluate it instead of the older final.
    pub fn latest_active_final_after(&self, final_entry_id: &str) -> Option<&str> {
        let final_seq = self.entry(final_entry_id)?.seq;
        self.entries
            .iter()
            .filter(|e| e.superseded_by.is_none() && e.seq > final_seq)
            .filter(|e| e.entry_type == StepEntryType::FinalAnswer)
            .max_by_key(|e| e.seq)
            .map(|e| e.entry_id.as_str())
    }

    /// Recompute `self.tiers` and `self.node_states` from the current folded records.
    pub fn recompute_tiers(&mut self) {
        self.tiers = compute_all_tiers(self);
        self.node_states = compute_all_node_states(self);
    }

    /// Apply one ledger event incrementally.
    /// Events with a positive `seq <= self.upto_seq` are ignored so re-applying a prefix is a no-op.
    pub fn apply(&mut self, ev: &Event) {
        if ev.seq > 0 && ev.seq <= self.upto_seq {
            return;
        }
        if ev.seq > self.upto_seq {
            self.upto_seq = ev.seq;
        }

        let mut tiers_dirty = false;
        let p = &ev.payload;

        match ev.kind.as_str() {
            event_kinds::SOLVE_STARTED => {
                self.started = true;
                if self.run_status == SolveRunStatus::Idle {
                    self.run_status = SolveRunStatus::Running;
                }
            }
            event_kinds::SOLVE_SETUP => {
                if let Ok(setup) = serde_json::from_value::<SolveSetup>(p.clone()) {
                    self.setup = Some(setup);
                    tiers_dirty = true;
                }
            }
            event_kinds::SOLVE_TARGET => {
                if let Some(target) = parse_solve_target(ev.seq, p) {
                    self.locked_target = Some(target);
                }
            }
            event_kinds::SOLVE_PLAN => {
                if let Ok(plan) = serde_json::from_value::<SolvePlan>(p.clone()) {
                    self.plan = Some(plan);
                }
            }
            event_kinds::PROOF_ENTRY => {
                if let Some(entry) = parse_proof_entry(ev.seq, p) {
                    self.retire_cited_runs(&entry);
                    if let Some(&idx) = self.entry_index.get(&entry.entry_id) {
                        self.entries[idx] = entry;
                    } else {
                        let idx = self.entries.len();
                        self.entry_index.insert(entry.entry_id.clone(), idx);
                        self.entries.push(entry);
                    }
                    tiers_dirty = true;
                }
            }
            event_kinds::PROOF_SUPERSEDE => {
                if let (Some(eid), Some(repl)) = (
                    p.get("entry_id").and_then(Value::as_str),
                    p.get("replaced_by").and_then(Value::as_str),
                ) {
                    if let Some(&idx) = self.entry_index.get(eid) {
                        self.entries[idx].superseded_by = Some(repl.to_string());
                        tiers_dirty = true;
                    }
                }
            }
            event_kinds::SOLVE_EXPR => {
                if let Ok(expr) = serde_json::from_value::<SolveExpr>(p.clone()) {
                    if let Ok(handle) = expr.handle() {
                        self.handles.insert(handle, expr);
                        tiers_dirty = true;
                    }
                }
            }
            event_kinds::SOLVE_CHECK => {
                if let Ok(check) = serde_json::from_value::<SolveCheck>(p.clone()) {
                    self.checks.push(check);
                    tiers_dirty = true;
                }
            }
            event_kinds::PROOF_VERIFICATION => {
                if let Some(review) = parse_proof_verification(ev.seq, p) {
                    self.reviews.push(review);
                    tiers_dirty = true;
                }
            }
            event_kinds::SOLVE_ACK => {
                if let Some(ack) = parse_solve_ack(ev.seq, p) {
                    self.acks.push(ack);
                    tiers_dirty = true;
                }
            }
            event_kinds::EVIDENCE_QUOTE => {
                if let Some(rec) = parse_evidence_quote(ev.seq, p) {
                    if rec.user_attached {
                        if let Some(target_id) = p
                            .get("target_entry_id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            if let Some(&idx) = self.entry_index.get(target_id) {
                                self.entries[idx].source_ref = Some(QuoteRef {
                                    source_id: rec.source_id.clone(),
                                    path: rec.path.clone(),
                                    start_line: rec.start_line,
                                    end_line: rec.end_line,
                                    file_sha256: rec.file_sha256.clone(),
                                    quote_sha256: rec.quote_sha256.clone(),
                                    evidence_seq: Some(rec.seq),
                                });
                            }
                        }
                    }
                    self.quotes.insert(ev.seq, rec);
                    tiers_dirty = true;
                }
            }
            event_kinds::TOOL_REQUEST => {
                if let (Some(call_id), Some(tool)) = (
                    p.get("call_id").and_then(Value::as_str),
                    p.get("tool").and_then(Value::as_str),
                ) {
                    let caller = p.get("caller").and_then(Value::as_str).map(str::to_string);
                    self.in_flight_tools.insert(
                        call_id.to_string(),
                        InFlightTool {
                            tool: tool.to_string(),
                            request_seq: ev.seq,
                            caller,
                        },
                    );
                }
            }
            event_kinds::TOOL_RESULT => {
                if let Some((receipt, sympy_succeeded)) =
                    parse_tool_result(ev.seq, p, &mut self.in_flight_tools)
                {
                    let call_id = receipt.call_id.clone();
                    let ok = receipt.ok;
                    let is_sympy = receipt.tool == "sympy_eval";
                    let is_verifier_or_check = matches!(
                        receipt.process,
                        Some(ReceiptProcess::Verifier | ReceiptProcess::Check)
                    );
                    self.receipts.insert(call_id.clone(), receipt);
                    if ok && !is_verifier_or_check {
                        self.gate_bounces = 0;
                    }
                    if is_sympy
                        && sympy_succeeded
                        && !is_verifier_or_check
                        && !self.pending_runs.contains(&call_id)
                    {
                        self.pending_runs.push(call_id);
                    }
                    tiers_dirty = true;
                }
            }
            event_kinds::NOTE => {
                if let Some(text) = p.get("text").and_then(Value::as_str) {
                    self.apply_discard_note(text);
                }
            }
            event_kinds::GUARDRAIL_BLOCKED => {
                self.gate_bounces = self.gate_bounces.saturating_add(1);
            }
            event_kinds::SOLVE_PAUSED => {
                if let Some(paused) = parse_solve_paused(ev.seq, p) {
                    self.run_status = match (&self.done, self.repair_after_done) {
                        (Some(done), true) => SolveRunStatus::Done(done.status),
                        _ => SolveRunStatus::Paused(paused.reason),
                    };
                    self.last_paused = Some(paused);
                    self.gate_bounces = 0;
                }
            }
            event_kinds::SOLVE_CHECKPOINT => {
                if let Some(cp) = parse_solve_checkpoint(ev.seq, p) {
                    self.last_checkpoint = Some(cp);
                    self.gate_bounces = 0;
                }
            }
            event_kinds::SESSION_RESUME => {
                self.gate_bounces = 0;
                // The CLI repair continuation resumes inside the round; a user Continue ends it.
                if p.get("repair_round").and_then(Value::as_bool) != Some(true) {
                    self.repair_after_done = false;
                }
                if self.started {
                    self.run_status = SolveRunStatus::Running;
                }
            }
            "session.end" if self.repair_after_done => {
                // D6: the repair round ran out of budget after an in-round auto checkpoint
                // (`session.resume` set Running); the run stays "Done with open items".
                let exhausted = p.get("stop_reason").and_then(Value::as_str)
                    == Some(crate::solve_repair::REPAIR_BUDGET_EXHAUSTED);
                if let (true, Some(done)) = (exhausted, &self.done) {
                    self.run_status = SolveRunStatus::Done(done.status);
                }
            }
            event_kinds::SOLVE_DONE => {
                if let Some(done) = parse_solve_done(ev.seq, p) {
                    self.run_status = SolveRunStatus::Done(done.status);
                    self.repair_after_done = false;
                    self.done_history.push(done.clone());
                    self.done = Some(done);
                }
            }
            event_kinds::SOLVE_DONE_CALLS => {
                if let Some((done_seq, calls)) = crate::solve_done_calls::parse_done_calls(p) {
                    let target = self.done.iter_mut().chain(self.done_history.iter_mut());
                    for done in target.filter(|d| d.seq == done_seq) {
                        done.model_calls = calls;
                    }
                }
            }
            event_kinds::SOLVE_REPAIR_ROUND => {
                self.repair_after_done = matches!(self.run_status, SolveRunStatus::Done(_));
            }
            event_kinds::SOLVE_ARTIFACT => {
                if let Ok(artifact) = serde_json::from_value::<SolveArtifact>(p.clone()) {
                    self.artifacts.push(artifact);
                }
            }
            _ => {}
        }

        if tiers_dirty {
            self.recompute_tiers();
        }
    }

    fn retire_cited_runs(&mut self, entry: &SolveEntry) {
        let refs: Vec<&str> = entry
            .tool_call_ref
            .iter()
            .chain(entry.tool_call_refs.iter())
            .map(String::as_str)
            .collect();
        if refs.is_empty() || self.pending_runs.is_empty() {
            return;
        }
        let receipts = &self.receipts;
        self.pending_runs.retain(|cid| {
            let seq = receipts.get(cid).map_or(0, |r| r.result_seq);
            !refs.iter().any(|r| tool_reference_matches(r, cid, seq))
        });
    }

    fn apply_discard_note(&mut self, text: &str) {
        let trimmed = text.trim();
        let Some(rest) = trimmed.strip_prefix("discard:") else {
            return;
        };
        if self.pending_runs.is_empty() {
            return;
        }
        let receipts = &self.receipts;
        let tokens: Vec<&str> = rest
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')'))
            .filter(|t| !t.is_empty())
            .collect();
        let mut matched_any = false;
        let kept: Vec<String> = self
            .pending_runs
            .iter()
            .filter(|cid| {
                let seq = receipts.get(*cid).map_or(0, |r| r.result_seq);
                let hit = tokens.iter().any(|tok| tool_reference_matches(tok, cid, seq));
                if hit {
                    matched_any = true;
                }
                !hit
            })
            .cloned()
            .collect();
        if matched_any {
            self.pending_runs = kept;
        } else {
            // A blanket "discard: <reason>" without naming a call_id discards all pending runs.
            self.pending_runs.clear();
        }
    }
}

impl ledger::SessionProjection for SolveState {
    fn empty() -> Self {
        Self::new()
    }

    fn apply(&mut self, event: &Event) {
        SolveState::apply(self, event);
    }
}

#[cfg(test)]
#[path = "solve_state_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "solve_state_repair_tests.rs"]
mod repair_tests;
