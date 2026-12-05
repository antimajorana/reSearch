//! Pure incremental [`SolveViewProjection`] (`H3`).

use std::collections::BTreeMap;

use ledger::{Event, SessionProjection};
use research_tools::lessons_prompt::{
    SuppliedLessonsRecord, SuppliedNoteSummary, LESSONS_SUPPLIED_EVENT,
};
use research_tools::paper_key::Mode;
use research_tools::run_budget_fold::ModelCallCounter;
use research_tools::solve_draft::SolveDraftProjection;
use research_tools::solve_model::event_kinds;
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::{
    MARKER_IDEA_STARTED, MARKER_INVESTIGATION_HANDOFF, MARKER_INVESTIGATION_STARTED,
    MARKER_SOLVE_STARTED,
};
use serde_json::Value;

/// Unresolved code source from a `tool.request` (`sympy_eval`) event.
///
/// Stored inline when `args.code` or `args.inline` provides it directly, or as a content-addressed
/// blob digest resolved lazily at view time via `ledger.get_blob(...)` (preserving projection purity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SympyCodeSource {
    Inline(String),
    Blob(String),
}

/// Complete, pure deterministic projection covering everything needed to render Solve views and
/// verify `Mode::Solve` membership without reading raw ledger events on cached `GET` requests.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveViewProjection {
    pub solve: SolveState,
    pub draft: SolveDraftProjection,
    pub mode: Mode,
    pub model_calls: ModelCallCounter,
    has_leg_start: bool,
    current_leg_stop_reason: Option<String>,
    current_leg_abort_reason: Option<String>,
    current_leg_is_antigravity: bool,
    has_orphan_before_start: bool,
    pub antigravity_init_builtin_count: Option<usize>,
    pub ask_before_running: bool,
    pub sympy_code_sources: BTreeMap<String, SympyCodeSource>,
    pub supplied_records: Vec<SuppliedLessonsRecord>,
}

impl Default for SolveViewProjection {
    fn default() -> Self {
        Self {
            solve: SolveState::new(),
            draft: SolveDraftProjection::default(),
            mode: Mode::Research,
            model_calls: ModelCallCounter::default(),
            has_leg_start: false,
            current_leg_stop_reason: None,
            current_leg_abort_reason: None,
            current_leg_is_antigravity: false,
            has_orphan_before_start: false,
            antigravity_init_builtin_count: None,
            ask_before_running: false,
            sympy_code_sources: BTreeMap::new(),
            supplied_records: Vec::new(),
        }
    }
}

impl SessionProjection for SolveViewProjection {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, ev: &Event) {
        self.solve.apply(ev);
        self.draft.apply(ev);
        self.model_calls.apply_event(ev);

        match ev.kind.as_str() {
            MARKER_INVESTIGATION_STARTED => self.mode = Mode::Investigate,
            MARKER_INVESTIGATION_HANDOFF => self.mode = Mode::Research,
            MARKER_IDEA_STARTED => self.mode = Mode::Explore,
            MARKER_SOLVE_STARTED => self.mode = Mode::Solve,
            "session.start" | "session.resume" => {
                self.has_leg_start = true;
                self.current_leg_stop_reason = None;
                self.current_leg_abort_reason = None;
                self.current_leg_is_antigravity =
                    ev.payload.get("route").and_then(Value::as_str) == Some("antigravity")
                        || ev.payload.get("provider").and_then(Value::as_str) == Some("antigravity");
            }
            "cli.init" if self.current_leg_is_antigravity => {
                if let Some(n) = ev
                    .payload
                    .get("builtin_tools")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .filter(|&n| n > 0)
                {
                    self.antigravity_init_builtin_count = Some(n);
                }
            }
            "session.abort" if self.has_leg_start => {
                self.current_leg_abort_reason = ev
                    .payload
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            "session.end" if self.has_leg_start => {
                let reason = ev
                    .payload
                    .get("stop_reason")
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn")
                    .to_string();
                self.current_leg_stop_reason = Some(reason);
                self.current_leg_abort_reason = None;
            }
            "model.request" if !self.has_leg_start => {
                self.has_orphan_before_start = true;
            }
            event_kinds::TOOL_REQUEST => {
                if !self.has_leg_start
                    && !matches!(
                        ev.payload.get("caller").and_then(Value::as_str),
                        Some("user" | "host:check")
                    )
                {
                    self.has_orphan_before_start = true;
                }
                self.record_sympy_tool_request(ev);
            }
            event_kinds::SOLVE_SETUP => {
                self.ask_before_running = ev
                    .payload
                    .get("ask_before_running")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            }
            LESSONS_SUPPLIED_EVENT => {
                self.supplied_records.push(parse_supplied_lesson_record(ev));
            }
            _ => {}
        }
    }
}

impl SolveViewProjection {
    /// Incremental parity equivalent of `solve_view::last_leg_stop_reason`.
    pub fn last_leg_stop_reason(&self) -> Option<Option<&str>> {
        if self.has_leg_start {
            Some(self.current_leg_stop_reason.as_deref())
        } else if self.has_orphan_before_start {
            Some(None)
        } else {
            None
        }
    }

    /// Abort reason recorded by `session.abort` on the current Solve leg, if any.
    pub fn last_abort_reason(&self) -> Option<&str> {
        self.current_leg_abort_reason.as_deref()
    }

    fn record_sympy_tool_request(&mut self, ev: &Event) {
        let p = &ev.payload;
        if p.get("tool").and_then(Value::as_str) != Some("sympy_eval") {
            return;
        }
        let Some(call_id) = p.get("call_id").and_then(Value::as_str) else {
            return;
        };
        let Some(args) = p.get("args") else {
            return;
        };
        if let Some(code) = args.get("code").and_then(Value::as_str) {
            if !code.trim().is_empty() {
                self.sympy_code_sources
                    .insert(call_id.to_string(), SympyCodeSource::Inline(code.to_string()));
            }
            return;
        }
        if let Some(inline) = args.get("inline").and_then(Value::as_str) {
            if let Ok(parsed) = serde_json::from_str::<Value>(inline) {
                if let Some(code) = parsed.get("code").and_then(Value::as_str) {
                    if !code.trim().is_empty() {
                        self.sympy_code_sources
                            .insert(call_id.to_string(), SympyCodeSource::Inline(code.to_string()));
                    }
                    return;
                }
            }
        }
        if let Some(blob) = args.get("blob").and_then(Value::as_str) {
            self.sympy_code_sources
                .insert(call_id.to_string(), SympyCodeSource::Blob(blob.to_string()));
        }
    }
}

fn parse_supplied_lesson_record(ev: &Event) -> SuppliedLessonsRecord {
    let run_id = ev
        .payload
        .get("run_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let raw_blob = ev
        .payload
        .get("raw_blob")
        .or_else(|| ev.payload.get("blob_sha256"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let blob = ev
        .payload
        .get("blob")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let lesson_ids = ev
        .payload
        .get("lesson_ids")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let notes = ev
        .payload
        .get("notes")
        .and_then(|v| serde_json::from_value::<Vec<SuppliedNoteSummary>>(v.clone()).ok())
        .unwrap_or_default();
    SuppliedLessonsRecord {
        run_id,
        lesson_ids,
        blob,
        raw_blob,
        notes,
    }
}
