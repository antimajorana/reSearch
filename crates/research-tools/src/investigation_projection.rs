//! Pure incremental [`InvestigationProjection`] for [`crate::map_fold::FoldedMap`] (`H3`).

use std::collections::BTreeMap;

use ledger::{Event, SessionProjection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::investigation_markers::{
    is_investigation_marker, InvestigationTaskKind, EVENT_INVESTIGATION_CONTEXT,
    EVENT_INVESTIGATION_NOTE, EVENT_INVESTIGATION_READING, EVENT_INVESTIGATION_SKELETON,
    MARKER_TASK_FINISHED, MARKER_TASK_REQUESTED,
};
use crate::map_defs::RECORD_MAP_READING;
use crate::map_fold::{
    fold_context_event, fold_note_event, fold_reading_event, record_reading_tool_request, FoldAcc,
    FoldedMap, FoldedNodeReading, FoldedTask, TaskCounts,
};
use crate::run_budget::{investigate_task_run_state, InvestigateTaskState, ModelCallBudget};
use crate::run_budget_fold::ModelCallCounter;
use crate::skeleton::{PaperSkeleton, SkNode};
use crate::tool_profile::MARKER_INVESTIGATION_STARTED;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TaskFinishSnapshot {
    seq: u64,
    stored_status: InvestigateTaskState,
    error: Option<String>,
    calls_total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ProjectedTaskRecord {
    req_seq: u64,
    task: String,
    tags: Vec<String>,
    depth: Option<String>,
    focus: Option<String>,
    source_id: Option<String>,
    skeleton_seq: Option<u64>,
    cap: u64,
    next_marker_seq: Option<u64>,
    calls_until_next_marker: ModelCallCounter,
    calls_after_req: ModelCallCounter,
    finish: Option<TaskFinishSnapshot>,
}

/// Pure incremental projection of an Investigation slice (from latest `investigation.started` onward).
///
/// Decouples event ingestion from [`PaperSkeleton`] and live `running: bool` so polling
/// `mapview` folds new events incrementally in `O(new events)` instead of re-reading all events.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InvestigationProjection {
    latest_marker_seq: Option<u64>,
    skeleton_events: Vec<(u64, Option<String>)>,
    map_events: Vec<Event>,
    tasks: Vec<ProjectedTaskRecord>,
}

impl SessionProjection for InvestigationProjection {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, ev: &Event) {
        if ev.kind == MARKER_INVESTIGATION_STARTED {
            *self = Self::default();
            return;
        }

        let is_marker = is_investigation_marker(&ev.kind);
        for task in &mut self.tasks {
            if ev.seq > task.req_seq {
                task.calls_after_req.apply_event(ev);
                if task.next_marker_seq.is_none() {
                    task.calls_until_next_marker.apply_event(ev);
                    if is_marker {
                        task.next_marker_seq = Some(ev.seq);
                    }
                }
            }
        }
        if is_marker {
            self.latest_marker_seq = Some(ev.seq);
        }

        match ev.kind.as_str() {
            MARKER_TASK_REQUESTED => self.push_task_request(ev),
            MARKER_TASK_FINISHED => self.record_task_finish(ev),
            EVENT_INVESTIGATION_SKELETON => {
                let sid = ev
                    .payload
                    .get("source_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.skeleton_events.push((ev.seq, sid));
            }
            "tool.request" => {
                if ev.payload.get("tool").and_then(Value::as_str) == Some(RECORD_MAP_READING) {
                    self.map_events.push(ev.clone());
                }
            }
            EVENT_INVESTIGATION_READING
            | EVENT_INVESTIGATION_CONTEXT
            | EVENT_INVESTIGATION_NOTE => self.map_events.push(ev.clone()),
            _ => {}
        }
    }
}

impl InvestigationProjection {
    fn push_task_request(&mut self, ev: &Event) {
        let task = ev.payload["task"].as_str().unwrap_or_default().to_string();
        let tags = ev
            .payload
            .get("tags")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let depth = ev
            .payload
            .get("depth")
            .and_then(Value::as_str)
            .map(str::to_string);
        let focus = ev
            .payload
            .get("focus")
            .and_then(Value::as_str)
            .map(str::to_string);
        let source_id = ev
            .payload
            .get("source_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let skeleton_seq = ev.payload.get("skeleton_seq").and_then(Value::as_u64);
        let cap = ev
            .payload
            .get("cap")
            .and_then(Value::as_u64)
            .or_else(|| ev.payload.get("max_calls").and_then(Value::as_u64))
            .or_else(|| ev.payload.get("call_cap").and_then(Value::as_u64))
            .or_else(|| {
                InvestigationTaskKind::from_str_exact(&task).map(|k| u64::from(k.default_call_cap()))
            })
            .unwrap_or(8);
        self.tasks.push(ProjectedTaskRecord {
            req_seq: ev.seq,
            task,
            tags,
            depth,
            focus,
            source_id,
            skeleton_seq,
            cap,
            next_marker_seq: None,
            calls_until_next_marker: ModelCallCounter::default(),
            calls_after_req: ModelCallCounter::default(),
            finish: None,
        });
    }

    fn record_task_finish(&mut self, ev: &Event) {
        let Some(req_seq) = ev.payload.get("request_seq").and_then(Value::as_u64) else {
            return;
        };
        if ev.seq <= req_seq {
            return;
        }
        let Some(task) = self.tasks.iter_mut().rev().find(|t| t.req_seq == req_seq) else {
            return;
        };
        let stored_status = ev
            .payload
            .get("status")
            .and_then(Value::as_str)
            .and_then(InvestigateTaskState::from_stored)
            .unwrap_or(InvestigateTaskState::Done);
        let error = ev
            .payload
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        task.finish = Some(TaskFinishSnapshot {
            seq: ev.seq,
            stored_status,
            error,
            calls_total: task.calls_after_req.total(),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.latest_marker_seq.is_none()
            && self.skeleton_events.is_empty()
            && self.map_events.is_empty()
            && self.tasks.is_empty()
    }
}

/// Complete [`crate::map_fold::FoldedMap`] derivation from a cached [`InvestigationProjection`],
/// producing output identical to [`crate::map_fold::fold_map`].
pub fn fold_map_from_projection(
    skeleton: &PaperSkeleton,
    proj: &InvestigationProjection,
    running: bool,
) -> FoldedMap {
    let skeleton_seq = proj
        .skeleton_events
        .iter()
        .rev()
        .find(|(_, sid)| sid.as_deref().is_none_or(|s| s == skeleton.source_id))
        .map(|(seq, _)| *seq);

    let nodes_by_tag: BTreeMap<&str, &SkNode> = skeleton
        .nodes
        .iter()
        .filter_map(|n| Some((n.tag.as_deref()?, n)))
        .collect();
    let mut acc = FoldAcc::default();

    for ev in &proj.map_events {
        match ev.kind.as_str() {
            "tool.request" => record_reading_tool_request(ev, skeleton, &mut acc),
            EVENT_INVESTIGATION_READING => {
                fold_reading_event(ev, skeleton, skeleton_seq, &nodes_by_tag, &mut acc)
            }
            EVENT_INVESTIGATION_CONTEXT => {
                fold_context_event(ev, skeleton, skeleton_seq, &nodes_by_tag, &mut acc)
            }
            EVENT_INVESTIGATION_NOTE => {
                fold_note_event(ev, skeleton, &nodes_by_tag, &mut acc.nodes)
            }
            _ => {}
        }
    }

    for (parent, child) in acc.child_links {
        let entry = acc
            .nodes
            .entry(parent.clone())
            .or_insert_with(|| FoldedNodeReading::new(parent));
        if !entry.children.contains(&child) {
            entry.children.push(child);
        }
    }
    for node in acc.nodes.values_mut() {
        node.finalize();
    }

    let edges = acc.edges_map.into_values().collect();
    let tasks = proj
        .tasks
        .iter()
        .filter_map(|t| {
            let sid = t.source_id.as_deref().unwrap_or(&skeleton.source_id);
            if sid != skeleton.source_id {
                return None;
            }
            let (stored_status, error, calls_used) = match &t.finish {
                Some(fin) => (fin.stored_status, fin.error.clone(), fin.calls_total),
                None => {
                    let st = if running && proj.latest_marker_seq == Some(t.req_seq) {
                        InvestigateTaskState::Requested
                    } else {
                        InvestigateTaskState::Interrupted
                    };
                    let used = if t.next_marker_seq.is_some() {
                        t.calls_until_next_marker.total()
                    } else {
                        t.calls_after_req.total()
                    };
                    (st, None, used)
                }
            };
            let run_state = investigate_task_run_state(stored_status);
            let counts = acc.task_counts.get(&t.req_seq);
            Some(FoldedTask {
                request_seq: t.req_seq,
                task: t.task.clone(),
                tags: t.tags.clone(),
                depth: t.depth.clone(),
                focus: t.focus.clone(),
                source_id: sid.to_string(),
                skeleton_seq: t.skeleton_seq,
                stored_status,
                run_state,
                run_state_label: run_state.label().to_string(),
                run_state_action: run_state.action(),
                model_calls: ModelCallBudget::new(t.cap, calls_used),
                saved_items: counts.map_or(0, |c| c.saved_items),
                saved_edges: counts.map_or(0, |c| c.saved_edges),
                rejected_items: counts.map_or(0, |c| c.rejected_items),
                unresolved_rejected_items: counts
                    .map_or(0, TaskCounts::unresolved_rejected_items),
                rejected_edges: counts.map_or(0, |c| c.rejected_edges),
                error,
            })
        })
        .collect();

    FoldedMap {
        skeleton_seq,
        nodes: acc.nodes,
        edges,
        tasks,
        limitations: acc.limitations,
    }
}
