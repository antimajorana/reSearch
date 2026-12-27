//! Query methods (`resolve_stages`, `budget_snapshot`, `next_stage`, `applied_answers`, etc.)
//! on [`super::IdeaProjection`], extracted to keep every source module <= 600 lines.

use research_tools::idea_brief::UI_SHARPENED_IDEA_LABEL;
use research_tools::paper_fetch::{check_fetch_budget_since, fetched_sources_since};
use research_tools::run_budget::{explore_stage_run_state, ExploreStageState, ModelCallBudget};
use serde_json::{Map, Value};

use super::IdeaProjection;
use crate::idea::{IdeaBudgetSnapshot, IdeaStage, StageRecord};
use crate::idea_view_coverage::AppliedAnswers;

impl IdeaProjection {
    pub fn resolve_stages(&self, running: bool) -> Vec<StageRecord> {
        IdeaStage::ALL
            .iter()
            .map(|&stage| {
                if let Some((raw_state, reason, request_id, seq)) = self.stages.get(&stage) {
                    let effective = if *raw_state == ExploreStageState::Requested && !running {
                        ExploreStageState::Interrupted
                    } else {
                        *raw_state
                    };
                    let effective_reason =
                        if effective == ExploreStageState::Interrupted && reason.is_none() {
                            Some(
                                "Interrupted before completion; click Retry to run again"
                                    .to_string(),
                            )
                        } else {
                            reason.clone()
                        };
                    StageRecord {
                        stage,
                        stored_state: Some(effective),
                        run_state: Some(explore_stage_run_state(effective)),
                        reason: effective_reason,
                        request_id: request_id.clone(),
                        updated_seq: Some(*seq),
                    }
                } else if stage == IdeaStage::Idea && self.latest_statement_seq > 0 {
                    StageRecord {
                        stage,
                        stored_state: Some(ExploreStageState::Finished),
                        run_state: Some(explore_stage_run_state(ExploreStageState::Finished)),
                        reason: None,
                        request_id: None,
                        updated_seq: Some(self.latest_statement_seq),
                    }
                } else {
                    StageRecord {
                        stage,
                        stored_state: None,
                        run_state: None,
                        reason: None,
                        request_id: None,
                        updated_seq: None,
                    }
                }
            })
            .collect()
    }

    pub fn budget_snapshot(&self, running: bool) -> IdeaBudgetSnapshot {
        let cfg = &self.budget_cfg;
        let stages = self.resolve_stages(running);
        let directions_done = stages
            .iter()
            .find(|r| r.stage == IdeaStage::Directions)
            .is_some_and(|r| r.stored_state == Some(ExploreStageState::Finished));
        let model_calls = ModelCallBudget::new(cfg.max_model_calls, self.model_calls.total());
        let packet_seq = self.first_handoff_packet_seq.unwrap_or(0);
        let papers_fetched = fetched_sources_since(&self.domain_events, packet_seq);
        let fetch_capped = cfg.max_papers > 0
            && check_fetch_budget_since(&self.domain_events, packet_seq, cfg.max_papers).is_err();
        let active_cap_stop = self.last_cap_stop_seq > self.last_budget_raise_seq
            && stages
                .iter()
                .any(|r| r.stored_state == Some(ExploreStageState::StoppedAtCap));
        let state = if directions_done {
            "done"
        } else if running {
            "running"
        } else if active_cap_stop || model_calls.is_exhausted() || fetch_capped {
            "stopped_at_cap"
        } else {
            "idle"
        };
        IdeaBudgetSnapshot {
            preset: cfg.preset.as_str().to_string(),
            preset_label: cfg.preset.label().to_string(),
            max_queries: cfg.max_queries,
            queries_used: self.queries_used,
            max_screened: cfg.max_screened,
            screened_used: self.screened_used,
            max_papers: cfg.max_papers,
            papers_fetched,
            calls_per_paper: cfg.calls_per_paper,
            model_calls,
            used_by_stage: self.used_by_stage.clone(),
            state: state.to_string(),
        }
    }

    pub fn next_stage(&self) -> Option<IdeaStage> {
        if self.latest_statement_seq == 0 {
            return Some(IdeaStage::Idea);
        }
        let stages = self.resolve_stages(false);
        if let Some(rec) = stages
            .iter()
            .find(|r| r.stored_state.is_some_and(|st| st != ExploreStageState::Finished))
        {
            return Some(rec.stage);
        }
        let stage_of = |t: IdeaStage| stages.iter().find(|r| r.stage == t);
        let brief_seq =
            (self.latest_brief_seq > self.latest_statement_seq).then_some(self.latest_brief_seq);
        if stage_of(IdeaStage::Sharpen).and_then(|r| r.stored_state)
            != Some(ExploreStageState::Finished)
            || brief_seq.is_none()
        {
            return Some(IdeaStage::Sharpen);
        }
        let search_rec = stage_of(IdeaStage::Search);
        let search_ready = search_rec.is_some_and(|r| {
            r.stored_state == Some(ExploreStageState::Finished)
                && (self.offline || r.updated_seq.unwrap_or(0) > brief_seq.unwrap_or(0))
        });
        let triage_seq = (self.latest_triage_seq > self.latest_statement_seq)
            .then_some(self.latest_triage_seq);
        let triage_done = stage_of(IdeaStage::Triage).and_then(|r| r.stored_state)
            == Some(ExploreStageState::Finished)
            && triage_seq.is_some_and(|ts| ts > self.latest_cands_seq_non_app);
        if !search_ready && !triage_done {
            if self.offline {
                return super::has_library_results(&self.domain_events, self.latest_statement_seq)
                    .then_some(IdeaStage::Triage);
            }
            return Some(IdeaStage::Search);
        }
        if !triage_done {
            return Some(IdeaStage::Triage);
        }
        if self.budget_cfg.max_papers > 0
            && stage_of(IdeaStage::Read).and_then(|r| r.stored_state)
                != Some(ExploreStageState::Finished)
        {
            return Some(IdeaStage::Read);
        }
        if stage_of(IdeaStage::Map).and_then(|r| r.stored_state)
            != Some(ExploreStageState::Finished)
            || self.map_seq_in_rev.is_none()
        {
            return Some(IdeaStage::Map);
        }
        if stage_of(IdeaStage::Directions).and_then(|r| r.stored_state)
            != Some(ExploreStageState::Finished)
            || self.directions_seq_in_rev.is_none()
        {
            return Some(IdeaStage::Directions);
        }
        None
    }

    pub fn applied_answers(&self) -> AppliedAnswers {
        let mut merged = self.sharpened_merged.clone();
        if let Some(Value::Object(ref mut bobj)) = merged {
            bobj.insert(
                "heading".into(),
                Value::String(UI_SHARPENED_IDEA_LABEL.to_string()),
            );
            let ans_map: Map<String, Value> = self
                .question_answers
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect();
            bobj.insert("answers".into(), Value::Object(ans_map));
        }
        AppliedAnswers {
            sharpened_idea: merged,
            question_answers: self.question_answers.clone(),
            reading_list_override: self.reading_list_override.clone(),
            pause_before_reading: self.pause_before_reading,
        }
    }

    pub fn max_reader_calls_per_paper(&self) -> u64 {
        let mut merged = self.reader_from_ctx.clone();
        for (k, &v) in &self.reader_from_ex {
            let entry = merged.entry(k.clone()).or_insert(0);
            *entry = (*entry).max(v);
        }
        merged.into_values().max().unwrap_or(0)
    }
}
