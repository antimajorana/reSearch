//! Pure incremental [`IdeaProjection`] (`H3`).

use std::collections::BTreeMap;

use ledger::{Event, SessionProjection};
use research_tools::lines_sent::CONTEXT_SUPPLIED_EVENT;
use research_tools::paper_key::Mode;
use research_tools::run_budget::{ExploreStageState, IDEA_EXCHANGE_EVENT};
use research_tools::run_budget_fold::ModelCallCounter;
use research_tools::tool_profile::{
    MARKER_INVESTIGATION_HANDOFF, MARKER_INVESTIGATION_STARTED, MARKER_SOLVE_STARTED,
};
use serde_json::{json, Value};

use crate::idea::{
    IdeaBudget, IdeaPreset, IdeaStage, EVENT_IDEA_ANSWER, EVENT_IDEA_BRIEF,
    EVENT_IDEA_BUDGET_RAISED, EVENT_IDEA_CANDIDATES, EVENT_IDEA_DIRECTIONS, EVENT_IDEA_MAP,
    EVENT_IDEA_NOTE, EVENT_IDEA_PAPER, EVENT_IDEA_SEARCH_FINISHED, EVENT_IDEA_SEARCH_PLANNED,
    EVENT_IDEA_STAGE, EVENT_IDEA_STARTED, EVENT_IDEA_STATED, EVENT_IDEA_TRIAGE,
    EVENT_IDEA_VERDICT, PIPELINE_VERSION,
};

#[path = "idea_projection_queries.rs"]
mod queries;

// Library-only search persists its results without an online Search stage.
// Both the cached view and the recorder gate must see the same evidence.
pub(crate) fn has_library_results(events: &[Event], revision: u64) -> bool {
    let mut recent = events.iter().rev().take_while(|ev| ev.seq > revision);
    let Some(candidates) = recent.find(|ev| ev.kind == EVENT_IDEA_CANDIDATES) else {
        return false;
    };
    candidates.payload["candidates"].as_array().is_some_and(|items| !items.is_empty())
        && recent.find(|ev| ev.kind == EVENT_IDEA_SEARCH_FINISHED)
            .is_some_and(|ev| ev.payload["offline"] == true)
}

#[derive(Debug, Clone, PartialEq)]
pub struct IdeaProjection {
    pub mode: Mode,
    pub pipeline_version: u64,
    pub preset: IdeaPreset,
    pub offline: bool,
    pub model_calls: ModelCallCounter,
    pub budget_cfg: IdeaBudget,
    pub queries_used: u64,
    pub screened_used: u64,
    pub used_by_stage: BTreeMap<String, u64>,
    pub last_budget_raise_seq: u64,
    pub last_cap_stop_seq: u64,
    pub first_handoff_packet_seq: Option<u64>,

    pub latest_statement: Option<Value>,
    pub statement_revisions: u64,
    pub latest_statement_seq: u64,
    pub latest_plan: Option<Value>,
    pub latest_search_finished: Option<Value>,
    pub latest_candidates: Vec<Value>,
    pub candidates_round: u64,
    pub latest_brief: Option<Value>,
    pub latest_brief_seq: u64,
    pub latest_triage: Option<Value>,
    pub latest_triage_seq: u64,
    pub latest_map: Option<Value>,
    pub latest_map_seq: u64,
    pub map_seq_in_rev: Option<u64>,
    pub latest_verdicts: Option<Value>,
    pub latest_directions: Vec<Value>,
    pub directions_seq_in_rev: Option<u64>,
    pub paper_statuses: BTreeMap<String, String>,
    pub paper_records: BTreeMap<String, Value>,
    pub source_pdf_pages: BTreeMap<String, Vec<(usize, usize, usize, String)>>,
    pub notes: Vec<Value>,

    pub query_order: Vec<String>,
    pub by_qid: BTreeMap<String, Value>,
    pub stages: BTreeMap<IdeaStage, (ExploreStageState, Option<String>, Option<String>, u64)>,
    pub latest_cands_seq_non_app: u64,
    pub reader_from_ctx: BTreeMap<String, u64>,
    pub reader_from_ex: BTreeMap<String, u64>,

    pub(super) question_answers: BTreeMap<String, String>,
    pub(super) sharpened_merged: Option<Value>,
    pub(super) reading_list_override: Option<Vec<String>>,
    pub(super) pause_before_reading: bool,

    pub domain_events: Vec<Event>,
}

impl Default for IdeaProjection {
    fn default() -> Self {
        Self {
            mode: Mode::Research,
            pipeline_version: u64::from(PIPELINE_VERSION),
            preset: IdeaPreset::Standard,
            offline: false,
            model_calls: ModelCallCounter::default(),
            budget_cfg: IdeaPreset::Standard.default_budget(),
            queries_used: 0,
            screened_used: 0,
            used_by_stage: BTreeMap::new(),
            last_budget_raise_seq: 0,
            last_cap_stop_seq: 0,
            first_handoff_packet_seq: None,
            latest_statement: None,
            statement_revisions: 0,
            latest_statement_seq: 0,
            latest_plan: None,
            latest_search_finished: None,
            latest_candidates: Vec::new(),
            candidates_round: 0,
            latest_brief: None,
            latest_brief_seq: 0,
            latest_triage: None,
            latest_triage_seq: 0,
            latest_map: None,
            latest_map_seq: 0,
            map_seq_in_rev: None,
            latest_verdicts: None,
            latest_directions: Vec::new(),
            directions_seq_in_rev: None,
            paper_statuses: BTreeMap::new(),
            paper_records: BTreeMap::new(),
            source_pdf_pages: BTreeMap::new(),
            notes: Vec::new(),
            query_order: Vec::new(),
            by_qid: BTreeMap::new(),
            stages: BTreeMap::new(),
            latest_cands_seq_non_app: 0,
            reader_from_ctx: BTreeMap::new(),
            reader_from_ex: BTreeMap::new(),
            question_answers: BTreeMap::new(),
            sharpened_merged: None,
            reading_list_override: None,
            pause_before_reading: false,
            domain_events: Vec::new(),
        }
    }
}

impl SessionProjection for IdeaProjection {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, ev: &Event) {
        self.model_calls.apply_event(ev);

        match ev.kind.as_str() {
            MARKER_INVESTIGATION_STARTED => self.mode = Mode::Investigate,
            MARKER_INVESTIGATION_HANDOFF => self.mode = Mode::Research,
            MARKER_SOLVE_STARTED => self.mode = Mode::Solve,
            _ => {}
        }

        if is_idea_domain_event(&ev.kind) {
            self.domain_events.push(ev.clone());
        }

        if ev.kind == "handoff.packet" && self.first_handoff_packet_seq.is_none() {
            self.first_handoff_packet_seq = Some(ev.seq);
        }

        if ev.kind == CONTEXT_SUPPLIED_EVENT && ev.seq > self.latest_statement_seq {
            if let Some(caller) = ev.payload["caller"].as_str() {
                if let Some(rest) = caller.strip_prefix("reader:") {
                    if let Some((_, pkey)) = rest.split_once(':') {
                        let k = pkey.trim();
                        if !k.is_empty() {
                            *self.reader_from_ctx.entry(k.to_string()).or_insert(0) += 1;
                        }
                    }
                }
            }
            return;
        }

        match ev.kind.as_str() {
            "source.ingested" => self.record_source_ingested(ev),
            EVENT_IDEA_STARTED => {
                self.mode = Mode::Explore;
                if let Some(v) = ev.payload.get("pipeline_version").and_then(Value::as_u64) {
                    self.pipeline_version = v;
                }
                if let Some(p) = ev
                    .payload
                    .get("preset")
                    .and_then(Value::as_str)
                    .and_then(|s| IdeaPreset::parse(s).ok())
                {
                    self.preset = p;
                    self.budget_cfg = p.default_budget();
                }
                if let Some(b) = ev.payload.get("budget").and_then(Value::as_object) {
                    if let Some(v) = b.get("max_queries").and_then(Value::as_u64) {
                        self.budget_cfg.max_queries = v;
                    }
                    if let Some(v) = b.get("max_screened").and_then(Value::as_u64) {
                        self.budget_cfg.max_screened = v;
                    }
                    if let Some(v) = b.get("max_papers").and_then(Value::as_u64) {
                        self.budget_cfg.max_papers = v as usize;
                    }
                    if let Some(v) = b.get("calls_per_paper").and_then(Value::as_u64) {
                        self.budget_cfg.calls_per_paper = v;
                    }
                    if let Some(v) = b.get("max_model_calls").and_then(Value::as_u64) {
                        self.budget_cfg.max_model_calls = v;
                    }
                }
                if let Some(off) = ev.payload.get("offline").and_then(Value::as_bool) {
                    self.offline = off;
                }
            }
            EVENT_IDEA_BUDGET_RAISED => {
                self.last_budget_raise_seq = ev.seq;
                self.budget_cfg.max_queries = self
                    .budget_cfg
                    .max_queries
                    .saturating_add(ev.payload["extra_queries"].as_u64().unwrap_or(0));
                self.budget_cfg.max_papers = self
                    .budget_cfg
                    .max_papers
                    .saturating_add(ev.payload["extra_papers"].as_u64().unwrap_or(0) as usize);
                self.budget_cfg.max_model_calls = self
                    .budget_cfg
                    .max_model_calls
                    .saturating_add(ev.payload["extra_model_calls"].as_u64().unwrap_or(0));
            }
            EVENT_IDEA_STATED => self.handle_idea_stated(ev),
            EVENT_IDEA_STAGE if ev.seq >= self.latest_statement_seq => {
                if ev.payload.get("state").and_then(Value::as_str) == Some("stopped_at_cap") {
                    self.last_cap_stop_seq = ev.seq;
                }
                if let (Some(stage), Some(state)) = (
                    ev.payload
                        .get("stage")
                        .and_then(Value::as_str)
                        .and_then(IdeaStage::parse),
                    ev.payload
                        .get("state")
                        .and_then(Value::as_str)
                        .and_then(ExploreStageState::from_stored),
                ) {
                    let reason = ev
                        .payload
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let req_id = ev
                        .payload
                        .get("request_id")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    self.stages.insert(stage, (state, reason, req_id, ev.seq));
                }
            }
            EVENT_IDEA_STAGE => {
                if ev.payload.get("state").and_then(Value::as_str) == Some("stopped_at_cap") {
                    self.last_cap_stop_seq = ev.seq;
                }
            }
            IDEA_EXCHANGE_EVENT => {
                let key = ev
                    .payload
                    .get("stage")
                    .or_else(|| ev.payload.get("exchange"))
                    .and_then(Value::as_str)
                    .unwrap_or("exchange")
                    .to_string();
                *self.used_by_stage.entry(key).or_insert(0) += 1;
                if ev.seq > self.latest_statement_seq {
                    if let Some(pk) = ev
                        .payload
                        .get("paper_key")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        *self.reader_from_ex.entry(pk.to_string()).or_insert(0) += 1;
                    }
                }
            }
            EVENT_IDEA_SEARCH_PLANNED => {
                if let Some(off) = ev.payload.get("offline").and_then(Value::as_bool) {
                    self.offline = off;
                }
                self.latest_plan = Some(ev.payload.clone());
            }
            EVENT_IDEA_SEARCH_FINISHED => self.record_search_finished(ev),
            EVENT_IDEA_CANDIDATES => {
                self.candidates_round = ev.payload.get("round").and_then(Value::as_u64).unwrap_or(1);
                self.latest_candidates = ev
                    .payload
                    .get("candidates")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if ev.seq > self.latest_statement_seq
                    && ev.payload.get("origin").and_then(Value::as_str) != Some("app")
                {
                    self.latest_cands_seq_non_app = ev.seq;
                }
            }
            EVENT_IDEA_PAPER => {
                if let Some(k) = ev.payload.get("key").and_then(Value::as_str) {
                    if let Some(st) = ev.payload.get("status").and_then(Value::as_str) {
                        self.paper_statuses.insert(k.to_string(), st.to_string());
                    }
                    self.paper_records.insert(k.to_string(), ev.payload.clone());
                }
            }
            EVENT_IDEA_BRIEF => {
                self.latest_brief_seq = ev.seq;
                self.latest_brief = Some(ev.payload.clone());
                self.question_answers.clear();
                self.sharpened_merged = Some(ev.payload.clone());
            }
            EVENT_IDEA_TRIAGE => {
                let n = ev
                    .payload
                    .get("items")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len) as u64;
                self.screened_used = self.screened_used.max(n);
                self.latest_triage_seq = ev.seq;
                self.latest_triage = Some(ev.payload.clone());
                self.reading_list_override = None;
            }
            EVENT_IDEA_ANSWER if ev.seq > self.latest_statement_seq => self.apply_answer(ev),
            EVENT_IDEA_MAP => {
                self.latest_map_seq = ev.seq;
                self.map_seq_in_rev = Some(ev.seq);
                self.latest_map = Some(ev.payload.clone());
                self.latest_directions.clear();
            }
            EVENT_IDEA_VERDICT => self.latest_verdicts = Some(ev.payload.clone()),
            EVENT_IDEA_DIRECTIONS => {
                self.directions_seq_in_rev = Some(ev.seq);
                self.latest_directions = ev
                    .payload
                    .get("directions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            }
            EVENT_IDEA_NOTE => {
                self.notes.push(json!({
                    "seq": ev.seq,
                    "ts_ms": ev.ts_ms,
                    "target_kind": ev.payload.get("target_kind").and_then(Value::as_str).unwrap_or(""),
                    "target_id": ev.payload.get("target_id").and_then(Value::as_str).unwrap_or(""),
                    "action": ev.payload.get("action").and_then(Value::as_str).unwrap_or(""),
                    "comment": ev.payload.get("comment").and_then(Value::as_str).unwrap_or(""),
                    "subclaim_id": ev.payload.get("subclaim_id").cloned().unwrap_or(Value::Null),
                    "map_seq": ev.payload.get("map_seq").cloned().unwrap_or(Value::Null),
                }));
            }
            _ => {}
        }
    }
}

impl IdeaProjection {
    fn handle_idea_stated(&mut self, ev: &Event) {
        self.statement_revisions += 1;
        self.latest_statement_seq = ev.seq;
        self.latest_brief = None;
        self.latest_brief_seq = 0;
        self.latest_triage = None;
        self.latest_triage_seq = 0;
        self.latest_plan = None;
        self.latest_search_finished = None;
        self.latest_candidates.clear();
        self.candidates_round = 0;
        self.latest_verdicts = None;
        self.latest_directions.clear();
        self.paper_statuses.clear();
        self.paper_records.clear();

        self.map_seq_in_rev = None;
        self.directions_seq_in_rev = None;
        self.query_order.clear();
        self.by_qid.clear();
        self.stages.clear();
        self.latest_cands_seq_non_app = 0;
        self.reader_from_ctx.clear();
        self.reader_from_ex.clear();
        self.question_answers.clear();
        self.sharpened_merged = None;
        self.reading_list_override = None;
        self.pause_before_reading = false;

        self.latest_statement = Some(json!({
            "seq": ev.seq,
            "rev": ev.payload.get("rev").and_then(Value::as_u64).unwrap_or(self.statement_revisions),
            "text": ev.payload.get("text").and_then(Value::as_str).unwrap_or(""),
            "text_sha256": ev.payload.get("text_sha256").and_then(Value::as_str).unwrap_or(""),
            "fields": ev.payload.get("fields").and_then(Value::as_array).cloned().unwrap_or_default(),
            "seeds": ev.payload.get("seeds").and_then(Value::as_array).cloned().unwrap_or_default(),
            "author": ev.payload.get("author").and_then(Value::as_str).unwrap_or("user"),
        }));
    }

    fn record_source_ingested(&mut self, ev: &Event) {
        if let (Some(sid), Some(pages)) = (
            ev.payload.get("source_id").and_then(Value::as_str),
            ev.payload.get("pdf_pages").and_then(Value::as_array),
        ) {
            let spans: Vec<(usize, usize, usize, String)> = pages
                .iter()
                .filter_map(|p| {
                    Some((
                        p.get("page")?.as_u64()? as usize,
                        p.get("first_line")?.as_u64()? as usize,
                        p.get("last_line")?.as_u64()? as usize,
                        p.get("basis")
                            .and_then(Value::as_str)
                            .unwrap_or("text_layer")
                            .to_string(),
                    ))
                })
                .collect();
            if !spans.is_empty() {
                self.source_pdf_pages.insert(sid.to_string(), spans);
            }
        }
    }

    fn record_search_finished(&mut self, ev: &Event) {
        if let Some(off) = ev.payload.get("offline").and_then(Value::as_bool) {
            self.offline = off;
        }
        self.latest_search_finished = Some(ev.payload.clone());
        if let Some(list) = ev.payload.get("results").and_then(Value::as_array) {
            let attempted = list
                .iter()
                .filter(|r| {
                    !matches!(
                        r.get("status").and_then(Value::as_str),
                        Some("skipped_budget" | "disabled" | "not_configured" | "unsupported")
                    )
                })
                .count() as u64;
            self.queries_used = self.queries_used.saturating_add(attempted);
        }
        if ev.seq > self.latest_statement_seq {
            if let Some(arr) = ev
                .payload
                .get("queries")
                .or_else(|| ev.payload.get("results"))
                .and_then(Value::as_array)
            {
                for r in arr {
                    let qid = r
                        .get("qid")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let key = if qid.is_empty() {
                        format!("seq-{}-{}", ev.seq, self.query_order.len())
                    } else {
                        qid.clone()
                    };
                    if !self.by_qid.contains_key(&key) {
                        self.query_order.push(key.clone());
                    }
                    let count = r
                        .get("count")
                        .or_else(|| r.get("hits"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    self.by_qid.insert(
                        key,
                        json!({
                            "qid": qid,
                            "provider": r.get("provider").and_then(Value::as_str).unwrap_or("unknown"),
                            "q": r.get("q").and_then(Value::as_str).unwrap_or(""),
                            "status": r.get("status").and_then(Value::as_str).unwrap_or("unknown"),
                            "http_status": r.get("http_status").cloned().unwrap_or(Value::Null),
                            "count": count,
                            "error": r.get("error").cloned().unwrap_or(Value::Null),
                            "request_url": r.get("request_url").cloned().unwrap_or(Value::Null),
                        }),
                    );
                }
            }
        }
    }

    fn apply_answer(&mut self, ev: &Event) {
        let p = &ev.payload;
        if let Some(pause) = p.get("pause_before_reading").and_then(Value::as_bool) {
            self.pause_before_reading = pause;
        }
        if ev.seq >= self.latest_triage_seq {
            if let Some(rl) = p.get("reading_list").and_then(Value::as_array) {
                let keys: Vec<String> = rl
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                self.reading_list_override = Some(keys);
            }
        }
        if ev.seq < self.latest_brief_seq {
            return;
        }
        if let Some(ans_obj) = p.get("answers").and_then(Value::as_object) {
            for (qid, ans) in ans_obj {
                if let Some(text) = ans.as_str() {
                    self.question_answers.insert(qid.clone(), text.to_string());
                }
            }
        } else if let Some(ans_arr) = p.get("answers").and_then(Value::as_array) {
            for item in ans_arr {
                if let (Some(qid), Some(ans)) = (
                    item.get("question_id").and_then(Value::as_str),
                    item.get("answer").and_then(Value::as_str),
                ) {
                    self.question_answers
                        .insert(qid.to_string(), ans.to_string());
                }
            }
        } else if let (Some(qid), Some(ans)) = (
            p.get("question_id").and_then(Value::as_str),
            p.get("answer").and_then(Value::as_str),
        ) {
            self.question_answers
                .insert(qid.to_string(), ans.to_string());
        }
        if let Some(Value::Object(ref mut bobj)) = self.sharpened_merged {
            if let Some(restatement) = p.get("restatement").and_then(Value::as_str) {
                bobj.insert("restatement".into(), Value::String(restatement.to_string()));
            }
            if let Some(assumptions) = p.get("assumptions").and_then(Value::as_array) {
                bobj.insert("assumptions".into(), Value::Array(assumptions.clone()));
            }
            if let Some(perspectives) = p.get("perspectives").and_then(Value::as_array) {
                bobj.insert("perspectives".into(), Value::Array(perspectives.clone()));
            }
            if let Some(exclusions) = p.get("exclusions").and_then(Value::as_array) {
                bobj.insert("exclusions".into(), Value::Array(exclusions.clone()));
            }
        }
    }
}

fn is_idea_domain_event(kind: &str) -> bool {
    (kind.starts_with("idea.") && kind != IDEA_EXCHANGE_EVENT)
        || matches!(
            kind,
            "source.ingested"
                | "handoff.packet"
                | "literature.fetched"
                | "evidence.abstract"
                | "evidence.quote"
        )
}
