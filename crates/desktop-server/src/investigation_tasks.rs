//! Host task lifecycle and HTTP handler for Investigate v2 tasks
//! (`POST /api/sessions/{id}/investigation/tasks`, package V6).
//!
//! Enforces deterministic-first gating (rule 6.1), task call caps and F9 model-call
//! accounting (rule 6.15), F4 `context.supplied` recording (rule 6.17), and explicit
//! `investigation.task_requested` / `investigation.task_finished` lifecycle markers
//! (`investigate.md` §4.4, §5.2–5.3).

#[path = "investigation_tasks_pilot.rs"]
pub mod pilot;

use crate::investigation::is_investigation;
use crate::investigation_task_context::{
    build_task_context_with_events, compute_unresolved_rejected, parse_and_resolve_continue_from,
    record_context_supplied, DEFAULT_CONTEXT_CHAR_BUDGET,
};
use crate::routes_session::{bad, conflict, internal, not_found, parse_json_body, ApiResult};
use crate::state::DesktopState;
use ledger::Event;
use research_tools::investigation_markers::{
    InvestigationTaskKind, EVENT_INVESTIGATION_READING, MARKER_TASK_FINISHED,
    MARKER_TASK_REQUESTED,
};
use research_tools::lines_sent::SuppliedRange;
use research_tools::run_budget::{
    count_model_calls, investigate_task_run_state, InvestigateTaskState, RunScope,
};
use research_tools::validate_session_id;
use serde_json::{json, Value};
use std::sync::Arc;

/// Internal request field carrying the validated Investigate v2 task spec from `handle`
/// to `prepare_task` (`investigate.md` §5.2). Stripped from untrusted HTTP callers.
pub const TASK_SPEC_FIELD: &str = "_investigation_task_spec";
/// Internal request field storing the `investigation.task_requested` ledger sequence number
/// (`investigate.md` §4.4).
pub const TASK_REQUEST_SEQ_FIELD: &str = "_investigation_task_request";
/// Internal request field storing the task's full model-call cap (`investigate.md` §5.3, rule 6.15).
pub const TASK_CAP_FIELD: &str = "_investigation_task_cap";
/// Internal request field carrying serialized [`SuppliedRange`] entries injected into the
/// turn prompt (`investigate.md` §5.1, rule 6.17).
pub const TASK_SUPPLIED_RANGES_FIELD: &str = "_investigation_task_supplied_ranges";

/// Returns `true` when `req` represents an Investigate v2 task turn.
pub fn is_task_turn(req: &Value) -> bool {
    req.get(TASK_SPEC_FIELD).is_some() || req.get(TASK_REQUEST_SEQ_FIELD).is_some()
}

/// Default model-call cap for `task` (`investigate.md` §5.3).
pub fn task_cap_for(task: InvestigationTaskKind) -> u32 {
    task.default_call_cap()
}

/// Effective model-call cap for `task`, honoring `InvestigateSettings::orient_call_cap` for Orient.
pub fn task_cap_for_state(state: &DesktopState, task: InvestigationTaskKind) -> u32 {
    match task {
        InvestigationTaskKind::Orient => crate::investigation_settings::orient_call_cap(state),
        _ => task.default_call_cap(),
    }
}

/// HTTP handler for `POST /api/sessions/{id}/investigation/tasks` (`investigate.md` §5.2).
pub fn handle(state: &Arc<DesktopState>, session_id: &str, body: &[u8]) -> ApiResult {
    validate_session_id(session_id).map_err(|e| bad(e.to_string()))?;
    if !state.session_exists(session_id).map_err(storage)? {
        return Err(not_found("Session missing."));
    }
    let mut req_json = parse_json_body(body)?;
    if !req_json.is_object() {
        return Err(bad("Task request body must be a JSON object."));
    }

    let task = pilot::parse_task_kind(req_json.get("task").and_then(Value::as_str))?;
    if let Some(p) = req_json.get("provider").and_then(Value::as_str).map(str::trim) {
        if matches!(p, crate::state::CLAUDE_CLI_ROUTE | crate::state::ANTIGRAVITY_ROUTE | "claude-code-cli") {
            return Err(bad("Background Investigate tasks require an in-core API or ChatGPT provider (subscription CLI routes are not supported)."));
        }
    }
    let depth = pilot::parse_optional_text(req_json.get("depth"), "depth", pilot::MAX_DEPTH_CHARS)?;
    let raw_focus = pilot::parse_optional_text(req_json.get("focus"), "focus", pilot::MAX_FOCUS_CHARS)?;
    let focus = crate::investigation_context_tasks::canonicalize_task_focus(task, raw_focus);

    let ledger = state.open_ledger_readwrite().map_err(storage)?;
    let events = ledger.read_session(session_id).map_err(storage)?;
    if !is_investigation(&events) {
        return Err(bad("Open an Investigation session before starting an Investigate task."));
    }
    require_map_tools_profile(&events)?;

    // Rule 6.1 (deterministic first): refuse any task until a pinned skeleton exists
    // (auto-building from hash-verified ingested source on older pinned Investigation sessions per §8.4).
    let (source_id, skeleton_seq, skeleton) =
        pilot::load_pinned_skeleton(state, session_id, &ledger, &events, None)?;
    let tags = pilot::parse_and_validate_tags(req_json.get("tags"), task, &skeleton, &events)?;
    let continue_from = parse_and_resolve_continue_from(req_json.get("continue_from"), &events, task)?;
    let cap = pilot::clamp_cap(req_json.get("max_turns").and_then(Value::as_u64), task_cap_for_state(state, task));
    let stage_caps = pilot::resolve_stage_caps(cap, req_json.get("stage").and_then(Value::as_str), continue_from);
    let prev_last_seq = events.last().map_or(0, |e| e.seq).max(skeleton_seq);

    strip_internal_task_fields(&mut req_json);
    crate::turn_runner::strip_internal_paper_fields(&mut req_json);
    pilot::require_task_provider_configured(state, session_id, &req_json)?;
    req_json[TASK_SPEC_FIELD] = json!({
        "task": task.as_str(), "tags": tags, "depth": depth, "focus": focus,
        "source_id": source_id, "skeleton_seq": skeleton_seq, "cap": cap,
        "stage": stage_caps.stage.as_str(),
        "pilot_cap": stage_caps.pilot_max_turns,
        "full_cap": stage_caps.full_max_turns,
        "continue_from": continue_from,
    });
    req_json["max_turns"] = json!(stage_caps.active_cap);

    let prompt = build_task_prompt(task, &tags, focus.as_deref());
    drop(ledger);
    crate::turn_runner::spawn_task_turn_thread(Arc::clone(state), session_id.to_owned(), req_json, prompt)?;

    let req_seq = state.open_ledger_readonly().ok().flatten()
        .and_then(|l| l.read_session(session_id).ok())
        .and_then(|evs| {
            evs.iter().rev()
                .find(|e| e.seq > prev_last_seq && e.kind == MARKER_TASK_REQUESTED)
                .or_else(|| evs.iter().rev().find(|e| e.kind == MARKER_TASK_REQUESTED))
                .map(|e| e.seq)
        });

    Ok((202, json!({
        "session": session_id, "status": "running", "task": task.as_str(),
        "request_seq": req_seq, "source_id": source_id, "skeleton_seq": skeleton_seq,
        "cap": cap,
        "stage": stage_caps.stage.as_str(),
        "pilot_cap": stage_caps.pilot_max_turns,
        "full_cap": stage_caps.full_max_turns,
    })))
}

/// Host prepare hook called before starting a turn thread for an Investigate v2 task.
///
/// Re-verifies the pinned paper, skeleton blob hash, and source receipt, appends
/// `investigation.task_requested`, builds quoted source context, and populates internal
/// turn fields on `req`. Returns `Ok(false)` if `req` is not an Investigate v2 task.
pub(crate) fn prepare_task(
    state: &DesktopState,
    session_id: &str,
    req: &mut Value,
) -> Result<bool, (u16, String)> {
    let Some(spec) = req.get(TASK_SPEC_FIELD).cloned() else {
        strip_internal_task_fields(req);
        return Ok(false);
    };

    let task = pilot::parse_task_kind(spec.get("task").and_then(Value::as_str))?;
    let expected_source = spec.get("source_id").and_then(Value::as_str)
        .map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| bad("Investigate task spec missing `source_id`."))?.to_string();
    let expected_skel_seq = spec.get("skeleton_seq").and_then(Value::as_u64)
        .ok_or_else(|| bad("Investigate task spec missing `skeleton_seq`."))?;
    let depth = pilot::parse_optional_text(spec.get("depth"), "depth", pilot::MAX_DEPTH_CHARS)?;
    let raw_focus = pilot::parse_optional_text(spec.get("focus"), "focus", pilot::MAX_FOCUS_CHARS)?;
    let focus = crate::investigation_context_tasks::canonicalize_task_focus(task, raw_focus);
    let cap = pilot::clamp_cap(spec.get("cap").and_then(Value::as_u64), task_cap_for_state(state, task));

    let ledger = state.open_ledger_readwrite().map_err(storage)?;
    let events = ledger.read_session(session_id).map_err(storage)?;
    if !is_investigation(&events) {
        return Err(bad("Open an Investigation session before starting an Investigate task."));
    }
    require_map_tools_profile(&events)?;
    let (source_id, skeleton_seq, skeleton) =
        pilot::load_pinned_skeleton(state, session_id, &ledger, &events, Some(expected_skel_seq))?;
    if source_id != expected_source {
        return Err(conflict("The pinned paper changed before the Investigate task started."));
    }
    let tags = pilot::parse_and_validate_tags(spec.get("tags"), task, &skeleton, &events)?;
    let continue_from = parse_and_resolve_continue_from(spec.get("continue_from"), &events, task)?;
    let stage_caps = pilot::resolve_stage_caps(cap, spec.get("stage").and_then(Value::as_str), continue_from);
    let receipt = pilot::find_source_receipt(&events, &source_id, Some(skeleton.source_seq))
        .or_else(|| pilot::find_source_receipt(&events, &source_id, None))
        .ok_or_else(|| not_found(format!("source receipt `{source_id}` not found")))?;
    let env = state.research_env_for_session(session_id).map_err(internal)?;

    let mut marker_payload = json!({
        "task": task.as_str(), "tags": tags, "depth": depth, "focus": focus,
        "source_id": source_id, "skeleton_seq": skeleton_seq, "cap": cap,
        "stage": stage_caps.stage.as_str(),
        "pilot_cap": stage_caps.pilot_max_turns,
        "full_cap": stage_caps.full_max_turns,
    });
    if let Some(prev_seq) = continue_from {
        marker_payload["continue_from"] = json!(prev_seq);
    }
    let request_seq = {
        let _lock = state.ledger_write_lock.lock().map_err(|_| internal("ledger lock poisoned"))?;
        ledger.append(session_id, MARKER_TASK_REQUESTED, 1, &marker_payload).map_err(storage)?
    };

    let built = match build_task_context_with_events(
        &env.sandbox(), session_id, receipt, &events, &skeleton, skeleton_seq, request_seq,
        task, cap, continue_from, &tags, depth.as_deref(), focus.as_deref(), DEFAULT_CONTEXT_CHAR_BUDGET,
    ) {
        Ok(ctx) => ctx,
        Err(err) => {
            // Close the just-opened marker so no dangling active task remains.
            let fail_payload = json!({
                "request_seq": request_seq,
                "status": InvestigateTaskState::Failed.as_str(),
                "run_state": investigate_task_run_state(InvestigateTaskState::Failed),
                "stage": stage_caps.stage.as_str(),
                "escalated": false,
                "counts": {
                    "items": 0, "edges": 0, "rejected_items": 0, "rejected_edges": 0,
                    "model_calls": 0, "cap": cap,
                    "pilot_cap": stage_caps.pilot_max_turns, "full_cap": stage_caps.full_max_turns,
                },
                "error": err,
            });
            if let Ok(_lock) = state.ledger_write_lock.lock() {
                let _ = ledger.append(session_id, MARKER_TASK_FINISHED, 1, &fail_payload);
            }
            return Err(internal(err));
        }
    };

    let ranges_json = serde_json::to_value(&built.supplied_ranges).map_err(storage)?;
    strip_internal_task_fields(req);
    req[TASK_REQUEST_SEQ_FIELD] = json!(request_seq);
    req[TASK_CAP_FIELD] = json!(cap);
    req[pilot::TASK_STAGE_FIELD] = json!(stage_caps.stage.as_str());
    req[pilot::TASK_PILOT_CAP_FIELD] = json!(stage_caps.pilot_max_turns);
    req[pilot::TASK_FULL_CAP_FIELD] = json!(stage_caps.full_max_turns);
    req[TASK_SUPPLIED_RANGES_FIELD] = ranges_json;
    req["_paper_context"] = json!(built.instructions);
    req["max_turns"] = json!(stage_caps.active_cap);
    req["verification_mode"] = json!(false);
    req["calculation_mode"] = json!(false);
    req["use_strategist"] = json!(false);
    Ok(true)
}

/// Closes an opened `investigation.task_requested` marker as `failed` if spawning the
/// background solver thread fails before the worker starts.
pub(crate) fn fail_task_on_spawn_error(
    state: &DesktopState,
    session_id: &str,
    req: &Value,
    err: &str,
) {
    let Some(request_seq) = req.get(TASK_REQUEST_SEQ_FIELD).and_then(Value::as_u64) else {
        return;
    };
    let cap = req.get(TASK_CAP_FIELD).and_then(Value::as_u64).unwrap_or(8);
    let full_cap = req.get(pilot::TASK_FULL_CAP_FIELD).and_then(Value::as_u64).unwrap_or(cap) as u32;
    let pilot_cap = req
        .get(pilot::TASK_PILOT_CAP_FIELD)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or_else(|| pilot::PILOT_MAX_TURNS.min(full_cap.max(1)));
    let stage = pilot::InvestigationStage::from_str_opt(
        req.get(pilot::TASK_STAGE_FIELD).and_then(Value::as_str),
    );
    let payload = json!({
        "request_seq": request_seq,
        "status": InvestigateTaskState::Failed.as_str(),
        "run_state": investigate_task_run_state(InvestigateTaskState::Failed),
        "stage": stage.as_str(),
        "escalated": false,
        "counts": {
            "items": 0, "edges": 0, "rejected_items": 0, "rejected_edges": 0,
            "model_calls": 0, "cap": cap, "pilot_cap": pilot_cap, "full_cap": full_cap,
        },
        "error": err,
    });
    if let (Ok(ledger), Ok(_lock)) = (state.open_ledger(), state.ledger_write_lock.lock()) {
        let _ = ledger.append(session_id, MARKER_TASK_FINISHED, 1, &payload);
    }
}

/// Records the F4 `context.supplied` ledger event crediting injected lines to `caller`.
pub(crate) fn record_supplied_for_caller(
    state: &DesktopState,
    session_id: &str,
    req: &Value,
    caller: &str,
) -> Result<(), String> {
    let Some(request_seq) = req.get(TASK_REQUEST_SEQ_FIELD).and_then(Value::as_u64) else {
        return Ok(());
    };
    let Some(ranges_val) = req.get(TASK_SUPPLIED_RANGES_FIELD) else {
        return Ok(());
    };
    let ranges: Vec<SuppliedRange> = serde_json::from_value(ranges_val.clone())
        .map_err(|e| format!("invalid supplied ranges in task request: {e}"))?;
    if ranges.is_empty() {
        return Ok(());
    }
    let ledger = state.open_ledger()?;
    let _lock = state.ledger_write_lock.lock().map_err(|_| "ledger lock poisoned".to_string())?;
    let _ = record_context_supplied(&ledger, session_id, request_seq, caller, &ranges)?;
    Ok(())
}

/// Host finish hook recording `investigation.task_finished` with F9 model-call counts,
/// saved reading counts, Lesson 4 pilot escalation, and rule 6.15 / overview 3.3 transitions.
pub(crate) fn finish_task(
    state: &DesktopState,
    session_id: &str,
    req: &Value,
    outcome: Result<String, String>,
    cancelled: bool,
) -> Result<String, String> {
    let Some(request_seq) = req.get(TASK_REQUEST_SEQ_FIELD).and_then(Value::as_u64) else {
        return outcome;
    };
    let cap = req.get(TASK_CAP_FIELD).and_then(Value::as_u64).unwrap_or(8);
    let full_cap = req.get(pilot::TASK_FULL_CAP_FIELD).and_then(Value::as_u64).unwrap_or(cap) as u32;
    let pilot_cap = req
        .get(pilot::TASK_PILOT_CAP_FIELD)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or_else(|| pilot::PILOT_MAX_TURNS.min(full_cap.max(1)));
    let stage = pilot::InvestigationStage::from_str_opt(
        req.get(pilot::TASK_STAGE_FIELD).and_then(Value::as_str),
    );

    let ledger = state.open_ledger()?;
    let events = ledger.read_session(session_id).map_err(|e| e.to_string())?;
    let model_calls = count_model_calls(&events, RunScope::AfterSeq(request_seq));
    let task_kind = events
        .iter()
        .find(|e| e.seq == request_seq && e.kind == MARKER_TASK_REQUESTED)
        .and_then(|e| e.payload["task"].as_str())
        .and_then(InvestigationTaskKind::from_str_exact)
        .unwrap_or(InvestigationTaskKind::Orient);

    let (mut saved_items, mut saved_edges, mut saved_limitations) = (0u64, 0u64, 0u64);
    let (mut rejected_items, mut rejected_edges, mut any_done) = (0u64, 0u64, false);
    for ev in events.iter().filter(|e| {
        e.kind == EVENT_INVESTIGATION_READING
            && e.seq > request_seq
            && e.payload["request_seq"].as_u64() == Some(request_seq)
    }) {
        saved_items += ev.payload["items"].as_array().map_or(0, Vec::len) as u64;
        saved_edges += ev.payload["edges"].as_array().map_or(0, Vec::len) as u64;
        saved_limitations += ev.payload["limitations"]
            .as_array()
            .map_or(0, |a| a.iter().filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())).count())
            as u64;
        rejected_items += ev.payload["rejected"]["items"].as_array().map_or(0, Vec::len) as u64;
        rejected_edges += ev.payload["rejected"]["edges"].as_array().map_or(0, Vec::len) as u64;
        if ev.payload["done"].as_bool() == Some(true) {
            any_done = true;
        }
    }
    crate::investigation_context_tasks::accumulate_context_event_counts(
        &events,
        request_seq,
        &mut saved_items,
        &mut rejected_items,
    );
    let unresolved_rejected_items =
        compute_unresolved_rejected(&ledger, &events, request_seq, rejected_items);

    let has_saved = saved_items > 0 || saved_edges > 0;
    let has_documented_done = any_done && (has_saved || saved_limitations > 0);
    let stopped_by_user = cancelled
        || outcome.as_ref().err().is_some_and(|e| {
            let low = e.to_ascii_lowercase();
            low.contains("stopped by user") || low.contains("stopped by the user")
        });
    let settled = has_documented_done || (outcome.is_ok() && has_saved);
    let hit_turn_cap = outcome
        .as_ref()
        .err()
        .is_some_and(|e| e.starts_with("reached max_turns ("));
    let escalated = !stopped_by_user
        && pilot::should_escalate_pilot(stage, settled, model_calls, pilot_cap, full_cap, hit_turn_cap);

    let (status, final_outcome, ledger_error) = if stopped_by_user {
        let err = outcome.as_ref().err().cloned();
        (InvestigateTaskState::Stopped, outcome, err)
    } else {
        match outcome {
            Ok(reply) if has_saved || has_documented_done => (InvestigateTaskState::Done, Ok(reply), None),
            Ok(_) => {
                let msg = "The model finished without saving any source-anchored reading records.".to_string();
                (InvestigateTaskState::Failed, Err(msg.clone()), Some(msg))
            }
            Err(err) if has_documented_done && err.starts_with("reached max_turns (") => {
                (InvestigateTaskState::Done, Ok(String::new()), None)
            }
            Err(err) if has_saved => (InvestigateTaskState::Partial, Ok(String::new()), Some(err)),
            Err(err) if pilot::is_interruption_error(&err) => {
                (InvestigateTaskState::Interrupted, Err(err.clone()), Some(err))
            }
            Err(err) => (InvestigateTaskState::Failed, Err(err.clone()), Some(err)),
        }
    };

    let run_state = investigate_task_run_state(status);
    let payload = json!({
        "request_seq": request_seq,
        "status": status.as_str(),
        "run_state": run_state,
        "stage": stage.as_str(),
        "escalated": escalated,
        "counts": {
            "items": saved_items, "edges": saved_edges,
            "rejected_items": rejected_items,
            "unresolved_rejected_items": unresolved_rejected_items,
            "rejected_edges": rejected_edges,
            "model_calls": model_calls, "cap": cap,
            "pilot_cap": pilot_cap, "full_cap": full_cap,
        },
        "error": ledger_error,
    });
    {
        let _lock = state.ledger_write_lock.lock().map_err(|_| "ledger lock poisoned".to_string())?;
        if escalated {
            let reason = if hit_turn_cap { "pilot_turn_cap_reached" } else { "pilot_unsettled_at_cap" };
            pilot::emit_stage_escalated(
                &ledger, session_id, request_seq, task_kind, pilot_cap, full_cap, model_calls, reason,
            )?;
        }
        ledger.append(session_id, MARKER_TASK_FINISHED, 1, &payload).map_err(|e| e.to_string())?;
    }
    final_outcome
}

fn require_map_tools_profile(events: &[Event]) -> Result<(), (u16, String)> {
    let profile = crate::session_mode::profile_for_session(events).map_err(bad)?;
    if profile.def_for(research_tools::map_defs::READ_MAP_NODE).is_none()
        || profile.def_for(research_tools::map_defs::RECORD_MAP_READING).is_none()
        || profile.def_for(research_tools::map_defs::RECORD_CONTEXT_CARDS).is_none()
    {
        return Err(bad(format!(
            "Session profile `{}` does not include Investigate v2 tools (`read_map_node`, `record_map_reading`, `record_context_cards`); open a new Investigate session (`investigation/2`) to run v2 tasks.",
            profile.name
        )));
    }
    Ok(())
}

fn storage(err: impl ToString) -> (u16, String) {
    internal(err.to_string())
}

pub(crate) fn strip_internal_task_fields(req: &mut Value) {
    if let Some(obj) = req.as_object_mut() {
        obj.retain(|k, _| {
            k != TASK_SPEC_FIELD
                && k != TASK_REQUEST_SEQ_FIELD
                && k != TASK_CAP_FIELD
                && k != TASK_SUPPLIED_RANGES_FIELD
                && !k.starts_with("_investigation_task_")
        });
    }
}

fn build_task_prompt(task: InvestigationTaskKind, tags: &[String], focus: Option<&str>) -> String {
    crate::investigation_task_prompts::build_user_task_prompt(task, tags, focus)
}
