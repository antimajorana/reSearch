//! Pure Explore session view projection (package X3).
//!
//! Reads ledger events strictly through `serde_json::Value` so older or future
//! events with missing/unknown fields stay readable (`explore.md` 4, 8).
//! Maps every stage state through F9's `explore_stage_run_state` (`00-overview.md` 3.3),
//! returns the cost-line payload for F6's `run_bar.js`, candidate list, `"Where I looked"`
//! skeleton, and a `GraphView`-shaped map placeholder (`00-overview.md` 2.6).
//!
//! Rule S8: zero `"verified"`, `"new"`, or `"novel"` strings appear in any view label.

use crate::idea::{IdeaBudgetSnapshot, IdeaStage, StageRecord};
use crate::idea_projection::IdeaProjection;
use crate::idea_view_coverage::build_where_i_looked_from_projection;
pub use crate::idea_view_coverage::NOT_SEARCHED_ITEMS;
use ledger::{fold_events, Event, Ledger};
use research_tools::run_budget::{
    ExploreStageState, RunState, RunStateAction, RUN_STATE_LABEL_DONE, RUN_STATE_LABEL_RUNNING,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

// Named constants for owner-accepted on-screen strings (`explore.md` 3, `00-overview.md` 3.3 & 8.2).
pub const NO_MODEL_NOTICE: &str =
    "Search and library work without a model. Sharpening, reading and mapping need one.";
pub const EMPTY_OFFLINE_MESSAGE: &str =
    "Only your local library is searched. External paper searches are off.";
pub const EMPTY_ALL_FAILED_MESSAGE: &str = "All services failed: no result is shown";
pub const EMPTY_ZERO_CANDIDATES_MESSAGE: &str =
    "Zero candidates: try fewer or broader terms";
pub const BADGE_NOT_READ: &str = "not read";
pub const BADGE_IN_LIBRARY: &str = "in your library";
pub const STAGE_IDLE_LABEL: &str = "Idle";
pub const STAGE_OFFLINE_LABEL: &str = "Offline";

/// Pure projection of an Explore session's ledger events into the JSON payload attached
/// under `"idea"` on `GET /api/sessions/{id}` (`explore.md` 5.4).
pub fn view(events: &[Event], running: bool) -> Value {
    let proj = fold_events::<IdeaProjection>(events);
    let mut out = view_from_projection(&proj, running);
    attach_conversation(&mut out, events);
    out
}

/// Attach reconstructed conversation messages and chat citations onto a projected `"idea"` view.
pub fn attach_conversation(view: &mut Value, events: &[Event]) {
    let Some(obj) = view.as_object_mut() else {
        return;
    };
    let (messages, _, _) = crate::session_view::reconstruct_session_view(events);
    obj.insert("conversation".into(), Value::Array(messages));
    let cites_empty = obj
        .get("chat_citations")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    if cites_empty {
        let cites = crate::idea_chat_cites::chat_citations_from_events(events);
        obj.insert("chat_citations".into(), Value::Array(cites));
    }
}

/// Cached read-only projection lookup for `"idea"` view polling (`H3`).
pub fn view_cached(
    state: &crate::state::DesktopState,
    ledger: Option<&Ledger>,
    session_id: &str,
    running: bool,
) -> Result<Value, String> {
    let proj = crate::projection_cache::get_or_empty(&state.projections.idea, ledger, session_id)?;
    Ok(view_from_projection(&proj, running))
}

/// Render the `"idea"` view payload directly from a pure [`IdeaProjection`] (`H3`).
pub fn view_from_projection(proj: &IdeaProjection, running: bool) -> Value {
    let stage_records = proj.resolve_stages(running);
    let budget = proj.budget_snapshot(running);
    let next = proj.next_stage();
    let applied = proj.applied_answers();
    let sharpen_notes = stage_records.iter()
        .find(|rec| rec.stage == IdeaStage::Sharpen && rec.stored_state == Some(ExploreStageState::Failed))
        .and_then(|rec| rec.request_id.as_deref())
        .and_then(|id| proj.domain_events.iter().rev()
            .find(|ev| ev.kind == "idea.sharpen_notes" && ev.payload["request_id"] == id))
        .and_then(|ev| ev.payload["text"].as_str());

    let mut candidates = annotate_candidate_views(proj.latest_candidates.clone(), &proj.paper_statuses);
    crate::idea_view_map::annotate_origin_citations(&mut candidates, &proj.domain_events);
    let library_matches: Vec<Value> = candidates
        .iter()
        .filter(|c| c.get("in_library").and_then(Value::as_bool).unwrap_or(false))
        .cloned()
        .collect();

    let (where_i_looked, coverage) = build_where_i_looked_from_projection(proj, &candidates);

    let empty_state = compute_empty_state(
        proj.offline,
        &stage_records,
        proj.latest_search_finished.as_ref(),
        &candidates,
    );

    let run_bar = build_run_bar(&stage_records, &budget, next, running);
    let stages_json: Vec<Value> = stage_records
        .iter()
        .map(|rec| stage_record_to_json(rec, proj.offline))
        .collect();
    let search_awaiting_approval = stage_records.iter().any(|r| {
        r.stage == IdeaStage::Search && r.stored_state == Some(ExploreStageState::PlanApproval)
    });
    let plan_approval =
        crate::idea_view_coverage::build_plan_approval(proj.latest_plan.as_ref(), search_awaiting_approval);
    let map_stale = proj.latest_map_seq > 0 && proj.latest_statement_seq > proj.latest_map_seq;

    let abstract_evidence: Vec<Value> = proj
        .domain_events
        .iter()
        .filter(|e| {
            e.kind == research_tools::quote_core::EVIDENCE_ABSTRACT_EVENT
                && (e.seq > proj.latest_statement_seq || map_stale)
        })
        .map(|e| {
            json!({
                "id": format!("xa-{}", e.seq),
                "seq": e.seq,
                "paper_key": e.payload.get("paper_key").cloned().unwrap_or(Value::Null),
                "quote": e.payload.get("quote").cloned().unwrap_or(Value::Null),
                "start": e.payload.get("start").cloned().unwrap_or(Value::Null),
                "end": e.payload.get("end").cloned().unwrap_or(Value::Null),
                "provider": e.payload.get("provider").cloned().unwrap_or(Value::Null),
                "raw_blob": e.payload.get("raw_blob").cloned().unwrap_or(Value::Null),
            })
        })
        .collect();

    let mut quotes_by_paper: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let full_text_evidence: Vec<Value> = proj
        .domain_events
        .iter()
        .filter(|e| {
            e.kind == research_tools::quote_core::EVIDENCE_QUOTE_EVENT
                && (e.seq > proj.latest_statement_seq || map_stale)
        })
        .map(|e| {
            let p = &e.payload;
            let sid = p.get("source_id").and_then(Value::as_str).unwrap_or("");
            let start_line = p.get("start_line").and_then(Value::as_u64).unwrap_or(0) as usize;
            let pkey = p.get("paper_key").and_then(Value::as_str).unwrap_or("").to_string();
            let (page, page_basis) = proj
                .source_pdf_pages
                .get(sid)
                .and_then(|spans| {
                    spans
                        .iter()
                        .find(|(_, first, last, _)| start_line >= *first && start_line <= *last)
                        .map(|(pg, _, _, b)| (Some(*pg), Some(b.as_str())))
                })
                .unwrap_or((None, None));
            let paper_basis = proj
                .paper_records
                .get(&pkey)
                .and_then(|r| r.get("text_basis"))
                .and_then(Value::as_str)
                .unwrap_or("tex");
            let eff_basis = page_basis.unwrap_or(paper_basis);
            let ocr_tag = matches!(eff_basis, "scan_text_layer" | "ocr").then_some("OCR");
            let item = json!({
                "id": format!("xe-{}", e.seq),
                "seq": e.seq,
                "paper_key": p.get("paper_key").cloned().unwrap_or(Value::Null),
                "source_id": sid,
                "path": p.get("path").cloned().unwrap_or(Value::Null),
                "start_line": start_line,
                "end_line": p.get("end_line").cloned().unwrap_or(Value::Null),
                "quote": p.get("quote").cloned().unwrap_or(Value::Null),
                "excerpt": p.get("excerpt").cloned().unwrap_or(Value::Null),
                "role": p.get("role").cloned().unwrap_or(Value::Null),
                "gist": p.get("gist").cloned().unwrap_or(Value::Null),
                "subclaim_ids": p.get("subclaim_ids").cloned().unwrap_or_else(|| json!([])),
                "page": page,
                "text_basis": eff_basis,
                "ocr_tag": ocr_tag,
            });
            if !pkey.is_empty() {
                quotes_by_paper.entry(pkey).or_default().push(item.clone());
            }
            item
        })
        .collect();

    let papers_view: Vec<Value> = proj
        .paper_records
        .iter()
        .map(|(k, rec_ref)| {
            let mut rec = rec_ref.clone();
            let qs = quotes_by_paper.remove(k).unwrap_or_default();
            if let Some(obj) = rec.as_object_mut() {
                let st = obj.get("status").and_then(Value::as_str).unwrap_or("").to_string();
                obj.insert("row_state".into(), Value::String(st));
                obj.insert("quote_count".into(), json!(qs.len()));
                obj.insert("quotes".into(), Value::Array(qs));
            }
            rec
        })
        .collect();

    let effective_triage = proj.latest_triage.clone().map(|mut t| {
        if let Some(obj) = t.as_object_mut() {
            if budget.max_papers == 0 {
                obj.insert("reading_list".into(), json!([]));
                obj.insert("quick_abstract_only".into(), json!(true));
            } else if let Some(ref ov) = applied.reading_list_override {
                obj.insert("reading_list".into(), json!(ov));
            }
        }
        t
    });

    let map_view = crate::idea_view_map::build_explore_graph_view(
        proj.latest_map.as_ref(),
        &full_text_evidence,
        &proj.domain_events,
    );
    let verdicts_view = crate::idea_view_map::build_verdicts_view(
        proj.latest_verdicts.as_ref(),
        &proj.domain_events,
        proj.preset,
        budget.max_screened,
        budget.max_papers,
    );

    json!({
        "pipeline_version": proj.pipeline_version,
        "preset": proj.preset.as_str(),
        "preset_label": proj.preset.label(),
        "offline": proj.offline,
        "no_model_notice": NO_MODEL_NOTICE,
        "statement": proj.latest_statement,
        "statement_revisions": proj.statement_revisions,
        "next_stage": next.map(IdeaStage::as_str),
        "stages": stages_json,
        "run_bar": run_bar,
        "budget": budget,
        "candidates_round": proj.candidates_round,
        "candidates": candidates,
        "papers": papers_view,
        "library_matches": library_matches,
        "where_i_looked": where_i_looked,
        "coverage": coverage,
        "empty_state": empty_state,
        "brief": applied.sharpened_idea,
        "sharpened_idea": applied.sharpened_idea,
        "sharpened_seq": proj.latest_brief_seq,
        "sharpen_notes": sharpen_notes,
        "question_answers": applied.question_answers,
        "reading_list_override": if budget.max_papers == 0 { Value::Null } else { json!(applied.reading_list_override) },
        "pause_before_reading": applied.pause_before_reading,
        "search_plan": proj.latest_plan,
        "plan_approval": plan_approval,
        "triage": effective_triage,
        "abstract_evidence": abstract_evidence,
        "evidence": full_text_evidence,
        "verdicts": verdicts_view,
        "map": map_view,
        "map_stale": map_stale,
        "directions": proj.latest_directions,
        "notes": proj.notes,
        "chat_citations": crate::idea_chat_cites::chat_citations_from_events(&proj.domain_events),
        "conversation": json!([]),
    })
}

fn stage_record_to_json(rec: &StageRecord, offline: bool) -> Value {
    if offline
        && rec.stage == IdeaStage::Search
        && matches!(rec.stored_state, None | Some(ExploreStageState::Finished))
    {
        return json!({
            "id": rec.stage.as_str(),
            "label": rec.stage.label(),
            "stored_state": "offline",
            "run_state": Value::Null,
            "run_state_label": STAGE_OFFLINE_LABEL,
            "action": Value::Null,
            "reason": EMPTY_OFFLINE_MESSAGE,
            "request_id": rec.request_id,
            "updated_seq": rec.updated_seq,
        });
    }
    let run_state_str = rec.run_state.map(run_state_wire_key);
    let label = rec
        .run_state
        .map(RunState::label)
        .unwrap_or(STAGE_IDLE_LABEL);
    let action = rec.run_state.and_then(RunState::action).map(|a| match a {
        RunStateAction::Continue => "continue",
        RunStateAction::Retry => "retry",
    });
    json!({
        "id": rec.stage.as_str(),
        "label": rec.stage.label(),
        "stored_state": rec.stored_state.map_or("idle", ExploreStageState::as_str),
        "run_state": run_state_str,
        "run_state_label": label,
        "action": action,
        "reason": rec.reason,
        "request_id": rec.request_id,
        "updated_seq": rec.updated_seq,
    })
}

fn run_state_wire_key(state: RunState) -> &'static str {
    match state {
        RunState::Running => "running",
        RunState::WaitingForYou => "waiting",
        RunState::Paused => "paused",
        RunState::Interrupted => "interrupted",
        RunState::Failed => "failed",
        RunState::Done => "done",
        RunState::DoneWithOpenItems => "done_open_items",
    }
}

fn build_run_bar(
    stages: &[StageRecord],
    budget: &IdeaBudgetSnapshot,
    next: Option<IdeaStage>,
    running: bool,
) -> Value {
    // Priority order matches overview 3.3: active running/waiting > interrupted > failed > paused > done.
    let active_rec = stages
        .iter()
        .find(|r| r.run_state == Some(RunState::Running))
        .or_else(|| stages.iter().find(|r| r.run_state == Some(RunState::WaitingForYou)))
        .or_else(|| stages.iter().find(|r| r.run_state == Some(RunState::Interrupted)))
        .or_else(|| stages.iter().find(|r| r.run_state == Some(RunState::Failed)))
        .or_else(|| stages.iter().find(|r| r.run_state == Some(RunState::Paused)));

    let (state_key, state_label, reason, action, stage_id) = if let Some(rec) = active_rec {
        let rs = rec.run_state.unwrap_or(RunState::Done);
        let act = rs.action().map(|a| match a {
            RunStateAction::Continue => "continue",
            RunStateAction::Retry => "retry",
        });
        (
            run_state_wire_key(rs),
            rs.label(),
            rec.reason.clone(),
            act,
            Some(rec.stage.as_str()),
        )
    } else if running {
        ("running", RUN_STATE_LABEL_RUNNING, None, None, None)
    } else if budget.state == "stopped_at_cap" {
        (
            "paused",
            RunState::Paused.label(),
            Some("Budget cap reached".to_string()),
            Some("continue"),
            None,
        )
    } else if budget.state == "idle" {
        (
            "idle",
            "Not started",
            None,
            next.map(|_| "continue"),
            next.map(IdeaStage::as_str),
        )
    } else {
        ("done", RUN_STATE_LABEL_DONE, None, None, None)
    };

    let queries_part = format!("{} of {} queries", budget.queries_used, budget.max_queries);
    let papers_part = format!("{} of {} papers", budget.papers_fetched, budget.max_papers);
    let calls_part = format!(
        "{} of at most {} model calls",
        budget.model_calls.used, budget.model_calls.cap
    );
    let cost_line = format!(
        "{} - {} - {} - {}",
        budget.preset_label, queries_part, papers_part, calls_part
    );

    json!({
        "state": state_key,
        "label": state_label,
        "reason": reason,
        "action": action,
        "stage": stage_id,
        "preset_label": budget.preset_label,
        "queries_used": budget.queries_used,
        "queries_max": budget.max_queries,
        "papers_read": budget.papers_fetched,
        "papers_max": budget.max_papers,
        "model_calls_used": budget.model_calls.used,
        "model_calls_max": budget.model_calls.cap,
        // F6 run_bar.js camelCase fields so `idea.run_bar` can be passed straight to `renderRunBar`.
        "modelCallsUsed": budget.model_calls.used,
        "modelCallsMax": budget.model_calls.cap,
        "extras": [budget.preset_label, queries_part, papers_part],
        "cost_line": cost_line,
    })
}

fn annotate_candidate_views(
    raw_candidates: Vec<Value>,
    paper_statuses: &BTreeMap<String, String>,
) -> Vec<Value> {
    raw_candidates
        .into_iter()
        .map(|item| {
            let mut obj = match item {
                Value::Object(m) => m,
                other => {
                    let mut m = Map::new();
                    m.insert("raw".into(), other);
                    m
                }
            };
            let key = obj.get("key").and_then(Value::as_str).unwrap_or("").to_string();
            let read_status = paper_statuses
                .get(&key)
                .cloned()
                .unwrap_or_else(|| "not_read".to_string());
            let read_badge = if read_status == "not_read" {
                BADGE_NOT_READ.to_string()
            } else {
                read_status.replace('_', " ")
            };
            obj.insert("read_status".into(), Value::String(read_status));
            obj.insert("read_badge".into(), Value::String(read_badge));
            if obj.get("in_library").and_then(Value::as_bool).unwrap_or(false) {
                obj.insert("library_badge".into(), Value::String(BADGE_IN_LIBRARY.into()));
            }
            Value::Object(obj)
        })
        .collect()
}

fn compute_empty_state(
    offline: bool,
    stages: &[StageRecord],
    finished: Option<&Value>,
    candidates: &[Value],
) -> Value {
    for rec in stages {
        if rec.stage != IdeaStage::Idea
            && rec.stage != IdeaStage::Search
            && rec.run_state == Some(RunState::Failed)
        {
            let msg = if candidates.is_empty() {
                format!("Model call failed at {}: Retry", rec.stage.label())
            } else {
                format!(
                    "Model call failed at {}: candidates are still listed; Retry",
                    rec.stage.label()
                )
            };
            return json!({
                "code": "stage_failed",
                "stage": rec.stage.as_str(),
                "message": msg,
            });
        }
    }

    if offline {
        return json!({
            "code": "offline_library_only",
            "message": EMPTY_OFFLINE_MESSAGE,
        });
    }

    let results = finished
        .and_then(|f| f.get("results").or_else(|| f.get("queries")))
        .and_then(Value::as_array);
    if let Some(arr) = results {
        let attempted = arr
            .iter()
            .filter(|r| {
                !matches!(
                    r.get("status").and_then(Value::as_str),
                    Some("skipped_budget" | "not_configured" | "disabled")
                )
            })
            .count();
        let ok = arr
            .iter()
            .filter(|r| r.get("status").and_then(Value::as_str) == Some("ok"))
            .count();
        if attempted > 0 && ok == 0 {
            return json!({
                "code": "all_services_failed",
                "message": EMPTY_ALL_FAILED_MESSAGE,
            });
        }
        if ok > 0 && candidates.is_empty() {
            return json!({
                "code": "zero_candidates",
                "message": EMPTY_ZERO_CANDIDATES_MESSAGE,
            });
        }
    }

    Value::Null
}
