//! Solve runtime gates (`G1`, `G3`, `G4`, `G5`, `G6`, `G7`) implementing [`tools::Gate`]
//! plus Lesson 4 staged solve budgets (pilot/full/direct caps and debug-depth cap).

use crate::policy_preset::{SOLVE_CHECK_CALLER, SOLVE_VERIFIER_CALLER};
use crate::run_budget::{count_model_calls, RunScope};
use crate::solve_badge::Tier;
use crate::solve_checks::{check_run_handler, AutoCheckGate, CheckProcessRunner};
use crate::solve_defs::{EXPR_SHOW, SOLVE_FINISH, STEP_RECORD};
use crate::solve_done::validate_solve_finish_preconditions;
use crate::solve_model::{
    event_kinds, CheckOutcome, PauseReason, ReviewVerdict, SolveBudgets, SolvePaused, StepEntryType,
};
use crate::solve_state::SolveState;
use crate::solve_steps::step_record_handler;
use crate::tool_profile::SolveCheckHost;
use crate::ResearchEnv;
use ledger::{Event, Ledger};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tools::{Gate, GateChain, GateDecision, GateRefusal, GateRequest, WorkerEpoch};

#[path = "solve_gates_cli.rs"]
mod cli_inflight;
#[path = "solve_gates_cli_reserve.rs"]
mod cli_reserve;
#[path = "solve_gates_progress.rs"]
mod progress;
#[path = "solve_gates_run_budget.rs"]
mod run_budget_preflight;
pub use progress::{
    check_search_without_steps, MAX_RESUME_SEARCHES_WITHOUT_ANY_STEP, MAX_SEARCHES_WITHOUT_STEP,
};
pub use run_budget_preflight::{exhausted_run_budget, run_budget_exhausted_message};

const DEFAULT_MAX_GATE_BOUNCES: u32 = 3;
const EVENT_SCHEMA_VERSION: u32 = 1;

pub const EVENT_SOLVE_STAGE_ESCALATED: &str = "solve.stage_escalated";
pub const DEFAULT_PILOT_MAX_MODEL_CALLS: u32 = 6;
pub const DEFAULT_CALCULATE_PILOT_MAX_MODEL_CALLS: u32 = 4;
pub const DEFAULT_MAX_DEBUG_DEPTH: u32 = 2;
pub const DIRECT_MODE_MAX_MODEL_CALLS: u32 = 2;

/// Host-handled blind compute tool id (`solve.md` 5.2, 5.4; package S20).
pub const COMPUTE_BLIND: &str = "compute_blind";
/// Maximum character length allowed for `compute_blind.operation` (`solve.md` 5.2).
pub const COMPUTE_BLIND_MAX_OPERATION_CHARS: usize = 600;
/// Tools still allowed by Gate G1 once un-cited `sympy_eval` runs exceed 3 (`solve.md` 5.4).
pub const ALLOW_G1_CLEANUP_TOOLS: &[&str] = &[
    STEP_RECORD, EXPR_SHOW, "ledger_query", "ledger_note", "fs_read", "fs_list",
    "read_paper_lines", "search_paper_passages",
];

/// Execution stage for staged Solve budgets (Lesson 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SolveStage {
    Direct,
    Pilot,
    Full,
}

impl SolveStage {
    pub fn as_str(self) -> &'static str {
        match self { Self::Direct => "direct", Self::Pilot => "pilot", Self::Full => "full" }
    }
}

/// Staged model-call and debug-depth budgets for Solve runs (Lesson 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedSolveBudget {
    pub pilot_max_model_calls: u32,
    pub full_max_model_calls: u32,
    pub max_debug_depth: u32,
    pub direct_max_model_calls: u32,
}

impl StagedSolveBudget {
    pub fn from_budgets(budgets: SolveBudgets) -> Self {
        let full = budgets.max_model_calls.max(1);
        let default_pilot = if budgets.max_model_calls <= 24 {
            DEFAULT_CALCULATE_PILOT_MAX_MODEL_CALLS
        } else {
            DEFAULT_PILOT_MAX_MODEL_CALLS
        };
        Self {
            pilot_max_model_calls: default_pilot.clamp(1, full),
            full_max_model_calls: full,
            max_debug_depth: DEFAULT_MAX_DEBUG_DEPTH,
            direct_max_model_calls: DIRECT_MODE_MAX_MODEL_CALLS.min(full),
        }
    }

    pub fn from_setup_events(events: &[Event], budgets: SolveBudgets) -> Self {
        let mut staged = Self::from_budgets(budgets);
        if let Some(b) = latest_setup_budgets_json(events) {
            if let Some(p) = b.get("pilot_max_model_calls").and_then(Value::as_u64) {
                staged = staged.with_pilot_max_model_calls(u32::try_from(p).unwrap_or(u32::MAX));
            }
            if let Some(d) = b.get("max_debug_depth").and_then(Value::as_u64) {
                staged = staged.with_max_debug_depth(u32::try_from(d).unwrap_or(u32::MAX));
            }
        }
        staged
    }

    pub fn with_pilot_max_model_calls(mut self, n: u32) -> Self {
        self.pilot_max_model_calls = n.clamp(1, self.full_max_model_calls.max(1)); self
    }
    pub fn with_max_debug_depth(mut self, n: u32) -> Self { self.max_debug_depth = n.max(1); self }
    pub fn with_direct_max_model_calls(mut self, n: u32) -> Self {
        self.direct_max_model_calls = n.clamp(1, self.full_max_model_calls.max(1)); self
    }
    pub fn active_call_cap(&self, stage: SolveStage) -> u32 {
        match stage {
            SolveStage::Direct => self.direct_max_model_calls,
            SolveStage::Pilot => self.pilot_max_model_calls,
            SolveStage::Full => self.full_max_model_calls,
        }
    }
}

fn latest_setup_budgets_json(events: &[Event]) -> Option<&Value> {
    events.iter().rev().find(|ev| ev.kind == event_kinds::SOLVE_SETUP).and_then(|e| e.payload.get("budgets"))
}

fn pause(reason: PauseReason, message: String, item: Value) -> PauseTrigger {
    PauseTrigger { reason, message, open_items: vec![item] }
}

/// Active Solve stage: `Full` if `solve.stage_escalated` (`seq > run_start_seq`) escalated to `"full"`, else `Pilot`.
pub fn current_solve_stage(events: &[Event], run_start_seq: u64) -> SolveStage {
    let target = events
        .iter()
        .rev()
        .find(|ev| ev.seq > run_start_seq && ev.kind == EVENT_SOLVE_STAGE_ESCALATED)
        .and_then(|ev| ev.payload.get("to_stage").or_else(|| ev.payload.get("to")).or_else(|| ev.payload.get("stage")))
        .and_then(Value::as_str);
    if target.is_some_and(|s| s.eq_ignore_ascii_case("full")) { SolveStage::Full } else { SolveStage::Pilot }
}

/// True if `state.done.is_some()` or an active `FinalAnswer` reached Verified/CheckedNumerically/ModelAgreed/CheckedByYou.
pub fn is_solve_target_settled(state: &SolveState) -> bool {
    state.done.is_some()
        || state.entries.iter().any(|e| {
            e.superseded_by.is_none()
                && e.entry_type == StepEntryType::FinalAnswer
                && state.tier(&e.entry_id).is_some_and(|t| {
                    matches!(t.effective, Tier::Verified | Tier::CheckedNumerically | Tier::ModelAgreed | Tier::CheckedByYou)
                })
        })
}

/// Emit `solve.stage_escalated` ONLY when still in `Pilot` and `!is_solve_target_settled(&state)`.
pub fn escalate_solve_stage_if_unsettled(
    ledger: &Ledger, session: &str, run_start_seq: u64, staged: StagedSolveBudget, reason: &str,
) -> Result<bool, String> {
    let events = ledger.read_session(session).map_err(|e| e.to_string())?;
    if current_solve_stage(&events, run_start_seq) != SolveStage::Pilot || is_solve_target_settled(&SolveState::from_events(&events)) {
        return Ok(false);
    }
    let payload = json!({
        "from_stage": "pilot", "to_stage": "full", "stage": "full", "run_start_seq": run_start_seq,
        "pilot_max_model_calls": staged.pilot_max_model_calls, "full_max_model_calls": staged.full_max_model_calls, "reason": reason,
    });
    ledger
        .append_with_hash(session, EVENT_SOLVE_STAGE_ESCALATED, EVENT_SCHEMA_VERSION, &payload)
        .map_err(|e| format!("failed to write `{EVENT_SOLVE_STAGE_ESCALATED}`: {e}"))?;
    Ok(true)
}

/// Enforce the tight 1–2 call cap for Direct mode.
pub fn check_direct_mode_cap(events: &[Event], run_start_seq: u64, max_calls: u32) -> Option<PauseTrigger> {
    let cap = max_calls.clamp(1, DIRECT_MODE_MAX_MODEL_CALLS);
    let used = count_model_calls(events, RunScope::AfterSeq(run_start_seq));
    (used >= u64::from(cap)).then(|| pause(
        PauseReason::Budget,
        format!("direct mode model call cap reached ({used} / {cap}); pause required (`budget`)"),
        json!({ "kind": "direct_mode_cap", "stage": "direct", "used": used, "max": cap }),
    ))
}

fn last_verification_stuck_seq(events: &[Event]) -> u64 {
    events.iter().rev()
        .find(|ev| ev.kind == event_kinds::SOLVE_PAUSED && ev.payload.get("reason").and_then(Value::as_str) == Some("verification_stuck"))
        .map_or(0, |ev| ev.seq)
}

/// Cap repeated `CheckOutcome::Fail` retry loops on the same `(claim_sha256, check_name)` since the last `verification_stuck` pause.
pub fn detect_debug_depth_exceeded(state: &SolveState, events: &[Event], max_debug_depth: u32) -> Option<PauseTrigger> {
    let (limit, stuck_seq) = (max_debug_depth.max(1), last_verification_stuck_seq(events));
    let mut fails: BTreeMap<(String, String), u32> = BTreeMap::new();
    if events.iter().any(|ev| ev.kind == event_kinds::SOLVE_CHECK) {
        for ev in events.iter().filter(|e| e.kind == event_kinds::SOLVE_CHECK && (stuck_seq == 0 || e.seq > stuck_seq)) {
            if ev.payload.get("outcome").and_then(Value::as_str) == Some("fail") {
                if let (Some(csha), Some(name)) = (ev.payload.get("claim_sha256").and_then(Value::as_str), ev.payload.get("name").and_then(Value::as_str)) {
                    *fails.entry((csha.to_string(), name.to_string())).or_insert(0) += 1;
                }
            }
        }
    } else {
        for chk in &state.checks {
            if chk.outcome == CheckOutcome::Fail && (stuck_seq == 0 || chk.receipt.result_seq > stuck_seq) {
                *fails.entry((chk.claim_sha256.clone(), chk.name.clone())).or_insert(0) += 1;
            }
        }
    }
    fails.into_iter().find(|(_, count)| *count >= limit).map(|((csha, name), count)| pause(
        PauseReason::VerificationStuck,
        format!("check `{name}` failed {count} times on claim `{csha}` (debug depth limit {limit}); pause required (`verification_stuck`)"),
        json!({ "kind": "debug_depth_exceeded", "claim_sha256": csha, "check": name, "failures": count, "limit": limit }),
    ))
}

/// Pause condition detected by host gates G4, G5, or G6 (`solve.md` 5.4 & 5.5).
#[derive(Debug, Clone, PartialEq)]
pub struct PauseTrigger {
    pub reason: PauseReason,
    pub message: String,
    pub open_items: Vec<Value>,
}

/// Host router gate enforcing Solve rules G1, G3, G4, G5, G6, and G7 before tool execution.
pub struct SolveGate {
    env: Arc<ResearchEnv>,
    run_start_seq: AtomicU64,
    leg_start_seq: AtomicU64,
    started_at: Instant,
    elapsed_fn: Option<Arc<dyn Fn() -> Duration + Send + Sync>>,
    staged: Option<StagedSolveBudget>,
}

impl SolveGate {
    pub fn new(env: Arc<ResearchEnv>, run_start_seq: u64, leg_start_seq: u64) -> Self {
        Self {
            env,
            run_start_seq: AtomicU64::new(run_start_seq),
            leg_start_seq: AtomicU64::new(leg_start_seq),
            started_at: Instant::now(),
            elapsed_fn: None,
            staged: None,
        }
    }

    pub fn with_elapsed_fn(mut self, f: Arc<dyn Fn() -> Duration + Send + Sync>) -> Self {
        self.elapsed_fn = Some(f);
        self
    }

    pub fn with_staged_budgets(mut self, staged: StagedSolveBudget) -> Self {
        self.staged = Some(staged);
        self
    }

    pub fn set_leg_start_seq(&self, seq: u64) {
        self.leg_start_seq.store(seq, Ordering::SeqCst);
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed_fn.as_ref().map_or_else(|| self.started_at.elapsed(), |f| f())
    }

    pub fn active_stage_budget(&self, events: &[Event], state: &SolveState) -> Option<StagedSolveBudget> {
        if let Some(staged) = self.staged {
            return Some(staged);
        }
        let b = latest_setup_budgets_json(events)?;
        (b.get("pilot_max_model_calls").is_some() || b.get("max_debug_depth").is_some()).then(|| {
            let budgets = state.setup.as_ref().map(|s| s.budgets).unwrap_or_default();
            StagedSolveBudget::from_setup_events(events, budgets)
        })
    }

    fn inspect_triggers(&self, state: &SolveState, events: &[Event]) -> Option<PauseTrigger> {
        let leg_start = self.leg_start_seq.load(Ordering::SeqCst);
        let run_start = self.run_start_seq.load(Ordering::SeqCst);
        let mut g6 = detect_g6_verification_stuck(state, events);
        let mut staged_budget = None;
        if let Some(staged) = self.active_stage_budget(events, state) {
            g6 = g6.or_else(|| detect_debug_depth_exceeded(state, events, staged.max_debug_depth));
            let stage = current_solve_stage(events, run_start);
            let cap = staged.active_call_cap(stage);
            let used = count_model_calls(events, RunScope::AfterSeq(run_start));
            if used >= u64::from(cap) {
                staged_budget = Some(pause(
                    PauseReason::Budget,
                    format!("solve `{}` stage model call cap reached ({used} / {cap}); pause or escalate required (`budget`)", stage.as_str()),
                    json!({ "kind": "stage_budget_model_calls", "stage": stage.as_str(), "used": used, "max": cap }),
                ));
            }
        }
        progress::prioritize_pause_triggers(state, events, leg_start, run_start, self.elapsed(), g6, staged_budget)
    }

    pub fn check_pause_trigger(&self, session: &str) -> Result<Option<PauseTrigger>, String> {
        let Some(ledger) = Ledger::open_readonly(&self.env.data_dir).map_err(|e| e.to_string())? else { return Ok(None); };
        let events = ledger.read_session(session).map_err(|e| e.to_string())?;
        Ok(self.inspect_triggers(&SolveState::from_events(&events), &events))
    }

    pub fn check_and_emit_pause(&self, session: &str, leg: u32, turn: u32) -> Result<Option<SolvePaused>, String> {
        let ledger = Ledger::open(&self.env.data_dir).map_err(|e| e.to_string())?;
        let events = ledger.read_session(session).map_err(|e| e.to_string())?;
        let Some(trigger) = self.inspect_triggers(&SolveState::from_events(&events), &events) else { return Ok(None); };
        let used = count_model_calls(&events, RunScope::All) as u32;
        Ok(Some(emit_solve_paused(&ledger, session, &trigger, leg, turn, used)?))
    }
}

impl Gate for SolveGate {
    fn before(&self, req: &GateRequest<'_>) -> GateDecision {
        if req.caller == SOLVE_CHECK_CALLER { return GateDecision::Allow; }
        let events = match Ledger::open_readonly(&self.env.data_dir) {
            Ok(Some(ledger)) => match ledger.read_session(req.session) {
                Ok(events) => events,
                Err(_) => return GateDecision::Block(GateRefusal::new("G0", "failed to read session ledger for Solve gate inspection")),
            },
            Ok(None) => Vec::new(),
            Err(_) => return GateDecision::Block(GateRefusal::new("G0", "failed to open ledger for Solve gate inspection")),
        };
        let state = SolveState::from_events(&events);
        let leg_start = self.leg_start_seq.load(Ordering::SeqCst);
        let run_start = self.run_start_seq.load(Ordering::SeqCst);
        if !matches!(req.caller, "user" | SOLVE_CHECK_CALLER) {
            let (gate_events, reserved) = cli_reserve::events_for_gate(&events, req, leg_start);
            if let Some(mut trigger) = self.inspect_triggers(&state, &gate_events) {
                let counted = trigger.open_items.first().and_then(|i| i["used"].as_u64()).is_some();
                if reserved && counted {
                    trigger.message.push_str(" (this count includes 1 call reserved for the CLI's closing reply)");
                }
                let at_cap = matches!(trigger.reason, PauseReason::LegCap | PauseReason::Budget);
                let g5_active = detect_g5_gate_bounces(&state).is_some();
                let allow_at_cap = at_cap && !g5_active
                    && (req.tool_id == SOLVE_FINISH
                        || (req.tool_id == STEP_RECORD && progress::step_record_allowed_at_cap(&state, &events, leg_start, run_start)));
                if !allow_at_cap {
                    let gate_id = match trigger.reason {
                        PauseReason::GateBounces => "G5",
                        PauseReason::VerificationStuck => "G6",
                        _ => "G4",
                    };
                    return GateDecision::Block(GateRefusal::new(gate_id, trigger.message));
                }
            }
        }
        if req.tool_id == COMPUTE_BLIND {
            if let Err(msg) = check_g3_blind_compute(req.args) { return GateDecision::Block(GateRefusal::new("G3", msg)); }
        }
        if req.tool_id == SOLVE_FINISH {
            let final_id = req.args.get("final_entry_id").and_then(Value::as_str).map(str::trim).unwrap_or("");
            let summary = req.args.get("summary_markdown").and_then(Value::as_str).unwrap_or("");
            if let Err(msg) = validate_solve_finish_preconditions(&state, final_id, summary) {
                return GateDecision::Block(GateRefusal::new("G7", msg));
            }
        }
        if let Err(msg) = check_g1_pending_runs(&state, req.caller, req.tool_id)
            .and_then(|()| progress::check_search_without_steps(&state, &events, req.caller, req.tool_id, leg_start, Some(req.call_id)))
        {
            return GateDecision::Block(GateRefusal::new("G1", msg));
        }
        GateDecision::Allow
    }
}

/// Evaluate pause triggers with G4 budget/leg-cap preserved over cascading G5 bounces.
pub fn inspect_pause_triggers(
    state: &SolveState, events: &[Event], leg_start_seq: u64, run_start_seq: u64, elapsed: Duration,
) -> Option<PauseTrigger> {
    progress::prioritize_pause_triggers(state, events, leg_start_seq, run_start_seq, elapsed, detect_g6_verification_stuck(state, events), None)
}

/// G5 (`solve.md` 5.4, rule R12): `max_gate_bounces` consecutive gate refusals pause the run.
pub fn detect_g5_gate_bounces(state: &SolveState) -> Option<PauseTrigger> {
    let limit = state.setup.as_ref().map(|s| s.budgets.max_gate_bounces).unwrap_or(DEFAULT_MAX_GATE_BOUNCES).max(1);
    (state.gate_bounces >= limit).then(|| {
        pause(
            PauseReason::GateBounces,
            format!("{} consecutive guardrail refusals reached limit ({limit}); pause required (`gate_bounces`)", state.gate_bounces),
            json!({ "kind": "gate_bounces", "count": state.gate_bounces, "limit": limit }),
        )
    })
}

/// G6 (`solve.md` 5.4): 2 rejected reviews on the same step lineage since the last `verification_stuck` pause.
pub fn detect_g6_verification_stuck(state: &SolveState, events: &[Event]) -> Option<PauseTrigger> {
    let last_stuck_seq = last_verification_stuck_seq(events);
    let replaced_from: BTreeMap<&str, &str> = state
        .entries
        .iter()
        .filter_map(|e| e.superseded_by.as_deref().map(|rep| (rep, e.entry_id.as_str())))
        .collect();
    let lineage_root = |start: &str| -> String {
        let (mut cur, mut seen) = (start, BTreeSet::new());
        while let Some(&prev) = replaced_from.get(cur) {
            if !seen.insert(cur) {
                break;
            }
            cur = prev;
        }
        cur.to_string()
    };
    let mut by_lineage: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for rev in &state.reviews {
        if rev.seq > last_stuck_seq && rev.verdict == ReviewVerdict::Rejected {
            by_lineage.entry(lineage_root(&rev.target_entry_id)).or_default().push(rev.target_entry_id.clone());
        }
    }
    by_lineage.into_iter().find(|(_, targets)| targets.len() >= 2).map(|(root, targets)| {
        pause(
            PauseReason::VerificationStuck,
            format!("step lineage `{root}` was rejected {} times by verifier ({}); pause required (`verification_stuck`)", targets.len(), targets.join(" -> ")),
            json!({ "kind": "verification_stuck", "lineage_root": root, "rejected_targets": targets }),
        )
    })
}

/// G4 (`solve.md` 5.4, 5.5, package F9): model calls per leg/run & wall-clock limits.
pub fn detect_g4_budget(
    state: &SolveState,
    events: &[Event],
    leg_start_seq: u64,
    run_start_seq: u64,
    elapsed: Duration,
) -> Option<PauseTrigger> {
    let budgets = state.setup.as_ref().map(|s| s.budgets).unwrap_or_default();
    let total_calls = count_model_calls(events, RunScope::AfterSeq(run_start_seq));
    if total_calls >= u64::from(budgets.max_model_calls) {
        return Some(pause(
            PauseReason::Budget,
            format!("model call budget reached ({total_calls} / {}); pause required (`budget`)", budgets.max_model_calls),
            json!({ "kind": "budget_model_calls", "used": total_calls, "max": budgets.max_model_calls }),
        ));
    }
    if elapsed >= Duration::from_secs(u64::from(budgets.max_wall_minutes) * 60) {
        return Some(pause(
            PauseReason::Budget,
            format!("wall-clock budget reached ({}m / {}m); pause required (`budget`)", elapsed.as_secs() / 60, budgets.max_wall_minutes),
            json!({ "kind": "budget_wall_minutes", "elapsed_secs": elapsed.as_secs(), "max_minutes": budgets.max_wall_minutes }),
        ));
    }
    let leg_calls = count_model_calls(events, RunScope::AfterSeq(leg_start_seq));
    if leg_calls >= u64::from(budgets.max_model_calls_per_leg) {
        return Some(pause(
            PauseReason::LegCap,
            format!("per-leg model call cap reached ({leg_calls} / {}); checkpoint & pause required (`leg_cap`)", budgets.max_model_calls_per_leg),
            json!({ "kind": "leg_cap", "used": leg_calls, "max": budgets.max_model_calls_per_leg }),
        ));
    }
    None
}

/// G1 (`solve.md` 5.4): record or discard exploratory `sympy_eval` runs before running a 4th.
pub fn check_g1_pending_runs(state: &SolveState, caller: &str, tool_id: &str) -> Result<(), String> {
    if matches!(caller, SOLVE_CHECK_CALLER | SOLVE_VERIFIER_CALLER | "user") {
        return Ok(());
    }
    let pending = state.pending_runs.len();
    if (pending >= 3 && tool_id == "sympy_eval") || (pending > 3 && !ALLOW_G1_CLEANUP_TOOLS.contains(&tool_id)) {
        return Err(format!(
            "{pending} un-cited `sympy_eval` run(s) pending ({}); record one via `step_record` or discard via `ledger_note` (`\"discard:...\"`) before calling `{tool_id}`",
            state.pending_runs.join(", ")
        ));
    }
    Ok(())
}

fn contains_identifier_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let (abs, end) = (start + pos, start + pos + needle.len());
        if (abs == 0 || !is_ident(bytes[abs - 1])) && (end == bytes.len() || !is_ident(bytes[end])) {
            return true;
        }
        start = abs + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// G3 (`solve.md` 5.2 & 5.4, package S20): refuse `compute_blind` if `compare_with` leaks into `inputs`/`operation` or `operation` > 600 chars.
pub fn check_g3_blind_compute(args: &Value) -> Result<(), String> {
    let obj = args.as_object().ok_or("`compute_blind` arguments must be a JSON object")?;
    let compare_raw = obj.get("compare_with").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or("`compute_blind` requires a non-empty `compare_with` handle")?;
    let compare_base = compare_raw.split('@').next().unwrap_or(compare_raw).trim();
    if compare_base.is_empty() {
        return Err("`compute_blind` requires a valid `compare_with` handle name".into());
    }
    let operation = obj.get("operation").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or("`compute_blind` requires a non-empty `operation` description")?;
    if operation.chars().count() > COMPUTE_BLIND_MAX_OPERATION_CHARS {
        return Err(format!("`compute_blind.operation` exceeds {COMPUTE_BLIND_MAX_OPERATION_CHARS} characters; shorten it to the minimal blind calculation"));
    }
    let inputs = obj.get("inputs").and_then(Value::as_array)
        .ok_or("`compute_blind` requires `inputs` (an array of input handle strings)")?;
    for item in inputs {
        let inp = item.as_str().map(str::trim).filter(|s| !s.is_empty())
            .ok_or("every item in `compute_blind.inputs` must be a non-empty handle string")?;
        if inp == compare_raw || inp.split('@').next().unwrap_or(inp).trim() == compare_base {
            return Err(format!("`compare_with` handle `{compare_raw}` must not appear in `inputs` (found `{inp}`); remove it so the blind worker computes independently"));
        }
    }
    if (compare_raw.contains('@') && operation.contains(compare_raw)) || contains_identifier_token(operation, compare_base) {
        return Err(format!("`compare_with` handle `{compare_raw}` must not appear in `operation`; state only the calculation to perform from `inputs`"));
    }
    Ok(())
}

/// Host-side Gate G3 enforcement for `compute_blind`: records `guardrail.blocked` on refusal.
pub fn enforce_g3_blind_compute(ledger: &Ledger, session: &str, call_id: &str, args: &Value) -> Result<(), String> {
    if let Err(reason) = check_g3_blind_compute(args) {
        let message = format!("GATE G3: {reason}");
        ledger
            .append_with_hash(
                session,
                event_kinds::GUARDRAIL_BLOCKED,
                EVENT_SCHEMA_VERSION,
                &json!({ "gate": "G3", "tool": COMPUTE_BLIND, "call_id": call_id, "message": message }),
            )
            .map_err(|e| format!("failed to record G3 guardrail.blocked: {e}"))?;
        return Err(message);
    }
    Ok(())
}

/// Append `solve.paused` v1 to `ledger` for a triggered pause condition.
pub fn emit_solve_paused(
    ledger: &Ledger,
    session: &str,
    trigger: &PauseTrigger,
    leg: u32,
    turn: u32,
    model_calls_used: u32,
) -> Result<SolvePaused, String> {
    let payload = json!({
        "reason": trigger.reason, "leg": leg, "turn": turn,
        "model_calls_used": model_calls_used, "open_items": trigger.open_items,
    });
    let ev = ledger
        .append_with_hash(session, event_kinds::SOLVE_PAUSED, EVENT_SCHEMA_VERSION, &payload)
        .map_err(|e| format!("failed to write `solve.paused`: {e}"))?;
    Ok(SolvePaused {
        seq: ev.seq, reason: trigger.reason, leg, turn, model_calls_used, open_items: trigger.open_items.clone(),
    })
}

/// Wire `check_run`, `step_record`, and `solve_finish` into [`SolveCheckHost`].
pub fn solve_check_host_v1(
    check_epoch: Arc<dyn WorkerEpoch>,
    env: Arc<ResearchEnv>,
    runner: Arc<dyn CheckProcessRunner>,
) -> SolveCheckHost {
    SolveCheckHost::new(check_epoch)
        .with_check_handler(check_run_handler(Arc::clone(&env), runner))
        .with_step_record_handler(step_record_handler(Arc::clone(&env)))
        .with_solve_finish_handler(crate::solve_done::solve_finish_handler(env))
}

/// Build the composite Solve [`GateChain`] (`SolveGate` pre-hooks + `AutoCheckGate` post-hooks).
pub fn solve_gate_chain(
    env: Arc<ResearchEnv>,
    runner: Arc<dyn CheckProcessRunner>,
    run_start_seq: u64,
    leg_start_seq: u64,
) -> (Arc<SolveGate>, Arc<GateChain>) {
    let solve_gate = Arc::new(SolveGate::new(Arc::clone(&env), run_start_seq, leg_start_seq));
    let auto_check = Arc::new(AutoCheckGate::new(env, runner));
    let chain = Arc::new(GateChain::new(vec![solve_gate.clone() as Arc<dyn Gate>, auto_check as Arc<dyn Gate>]));
    (solve_gate, chain)
}

#[cfg(test)]
#[path = "solve_gates_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "solve_gates_staged_tests.rs"]
mod staged_tests;

#[cfg(test)]
#[path = "solve_gates_cli_reserve_tests.rs"]
mod cli_reserve_tests;
