//! Pure incremental [`DesktopInvestigationProjection`] and [`ChildStatusProjection`] (`H3`).

use export::handoff::{
    ExploreQuestionKind, HandoffAsk, HandoffPacket, HANDOFF_PACKET_EVENT, HANDOFF_SENT_EVENT,
};
use ledger::{Event, SessionProjection};
use research_tools::investigation_projection::InvestigationProjection;
use research_tools::paper_key::Mode;
use research_tools::prior_work::PriorWorkStatus;
use research_tools::tool_profile::{
    MARKER_IDEA_STARTED, MARKER_INVESTIGATION_HANDOFF, MARKER_INVESTIGATION_STARTED,
    MARKER_SOLVE_STARTED,
};
use serde_json::{json, Value};

/// Pure incremental projection for Investigate session views (`/investigation/mapview`,
/// `investigation::view`, legacy embed, cited lookup, PDF receipts, and handoff status links).
///
/// Ignores high-volume streaming/model/tool events outside Investigation's domain vocabulary
/// while feeding [`InvestigationProjection`] incrementally in `O(1)` per event.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopInvestigationProjection {
    pub map_proj: InvestigationProjection,
    pub mode: Mode,
    pub head_hash: String,
    pub domain_events: Vec<Event>,
}

impl Default for DesktopInvestigationProjection {
    fn default() -> Self {
        Self::empty()
    }
}

impl SessionProjection for DesktopInvestigationProjection {
    fn empty() -> Self {
        Self {
            map_proj: InvestigationProjection::empty(),
            mode: Mode::Research,
            head_hash: String::new(),
            domain_events: Vec::new(),
        }
    }

    fn apply(&mut self, ev: &Event) {
        self.map_proj.apply(ev);
        self.head_hash = ev.event_hash.clone();
        match ev.kind.as_str() {
            MARKER_INVESTIGATION_STARTED => self.mode = Mode::Investigate,
            MARKER_INVESTIGATION_HANDOFF => self.mode = Mode::Research,
            MARKER_IDEA_STARTED => self.mode = Mode::Explore,
            MARKER_SOLVE_STARTED => self.mode = Mode::Solve,
            _ => {}
        }
        if is_investigation_domain_event(&ev.kind) {
            self.domain_events.push(ev.clone());
        }
    }
}

fn is_investigation_domain_event(kind: &str) -> bool {
    kind.starts_with("investigation.")
        || matches!(
            kind,
            "source.ingested"
                | HANDOFF_SENT_EVENT
                | HANDOFF_PACKET_EVENT
                | "session.end"
                | "session.abort"
                | "evidence.quote"
                | MARKER_IDEA_STARTED
                | MARKER_SOLVE_STARTED
        )
}

/// Pure incremental projection of a child session's handoff action & summary status (`H3`),
/// used by `mapview` polling so attached child sessions do not re-read full child histories.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChildStatusProjection {
    pub has_events: bool,
    pub saw_packet: bool,
    pub packet_kind: Option<String>,
    pub solve_done: Option<(String, String, u64)>,
    pub solve_paused: Option<(String, String, u64)>,
    pub solve_active: bool,
    pub idea_verdict: Option<(String, String, u64)>,
    pub inv_marker: Option<(bool, String, u64)>,
}

impl SessionProjection for ChildStatusProjection {
    fn empty() -> Self {
        Self::default()
    }

    fn apply(&mut self, ev: &Event) {
        self.has_events = true;
        match ev.kind.as_str() {
            HANDOFF_PACKET_EVENT if !self.saw_packet => {
                self.saw_packet = true;
                if let Ok(pkt) = serde_json::from_value::<HandoffPacket>(ev.payload.clone()) {
                    let kind = match pkt.ask {
                        HandoffAsk::Solve(_) => "derive_solve",
                        HandoffAsk::Explore(e) => match e.question_kind {
                            ExploreQuestionKind::Extended => "extend_explore",
                            ExploreQuestionKind::PriorWork => "prior_work_explore",
                        },
                        HandoffAsk::Investigate(_) => "investigate",
                    };
                    self.packet_kind = Some(kind.to_string());
                }
            }
            "solve.done" => {
                let outcome = ev.payload["outcome"]
                    .as_str()
                    .unwrap_or("finished")
                    .to_string();
                self.solve_done = Some((outcome, ev.kind.clone(), ev.seq));
            }
            "solve.paused" => {
                let reason = ev.payload["reason"]
                    .as_str()
                    .unwrap_or("paused")
                    .to_string();
                self.solve_paused = Some((reason, ev.kind.clone(), ev.seq));
            }
            "session.start" | "session.resume" | "model.request" | "tool.request" => {
                self.solve_active = true;
            }
            "idea.verdict" => {
                let (st, txt) = format_explore_verdict(&ev.payload);
                self.idea_verdict = Some((st, txt, ev.seq));
            }
            "investigation.map" => {
                self.inv_marker = Some((true, ev.kind.clone(), ev.seq));
            }
            "investigation.skeleton" => {
                self.inv_marker = Some((false, ev.kind.clone(), ev.seq));
            }
            _ => {}
        }
    }
}

impl ChildStatusProjection {
    pub fn action_kind(&self, target_mode: Mode) -> String {
        if let Some(ref kind) = self.packet_kind {
            return kind.clone();
        }
        match target_mode {
            Mode::Solve => "derive_solve".into(),
            Mode::Explore => "extend_explore".into(),
            Mode::Investigate | Mode::Research => "investigate".into(),
        }
    }

    pub fn summarize(&self, mode: Mode) -> (String, String, Option<String>, Option<u64>) {
        if !self.has_events {
            return ("missing".into(), "Session not found".into(), None, None);
        }
        match mode {
            Mode::Solve => {
                if let Some((ref outcome, ref kind, seq)) = self.solve_done {
                    let label = if outcome == "finished_open_items" {
                        "Opened in Solve: Done with open items"
                    } else {
                        "Opened in Solve: Done"
                    };
                    return (
                        outcome.clone(),
                        label.into(),
                        Some(kind.clone()),
                        Some(seq),
                    );
                }
                if let Some((ref reason, ref kind, seq)) = self.solve_paused {
                    return (
                        format!("paused:{reason}"),
                        format!("Opened in Solve: Paused ({reason})"),
                        Some(kind.clone()),
                        Some(seq),
                    );
                }
                let label = if self.solve_active {
                    "Opened in Solve: in progress"
                } else {
                    "Opened in Solve: Not run yet"
                };
                ("opened".into(), label.into(), None, None)
            }
            Mode::Explore => {
                if let Some((ref state, ref text, seq)) = self.idea_verdict {
                    return (
                        state.clone(),
                        format!("Opened in Explore: {text}"),
                        Some("idea.verdict".into()),
                        Some(seq),
                    );
                }
                ("opened".into(), "Opened in Explore: not finished".into(), None, None)
            }
            Mode::Investigate | Mode::Research => {
                if let Some((is_map, ref kind, seq)) = self.inv_marker {
                    let (state, label) = if is_map {
                        ("mapped", "Opened in Investigate: Mapped")
                    } else {
                        ("skeleton", "Opened in Investigate: Skeleton ready")
                    };
                    return (
                        state.into(),
                        label.into(),
                        Some(kind.clone()),
                        Some(seq),
                    );
                }
                (
                    "opened".into(),
                    "Opened in Investigate: Not run yet".into(),
                    None,
                    None,
                )
            }
        }
    }
}

fn format_explore_verdict(payload: &Value) -> (String, String) {
    if let Some(raw_status) = payload.get("status").and_then(Value::as_str) {
        if let Ok(st) = serde_json::from_value::<PriorWorkStatus>(json!(raw_status)) {
            return (raw_status.to_string(), explore_status_phrase(st).to_string());
        }
        return (raw_status.to_string(), raw_status.to_string());
    }
    if let Some(summary) = payload.get("summary").and_then(Value::as_str) {
        return (summary.to_string(), summary.to_string());
    }
    if let Some(first) = payload
        .get("verdicts")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        if let Some(raw_status) = first.get("status").and_then(Value::as_str) {
            if let Ok(st) = serde_json::from_value::<PriorWorkStatus>(json!(raw_status)) {
                return (raw_status.to_string(), explore_status_phrase(st).to_string());
            }
            return (raw_status.to_string(), raw_status.to_string());
        }
    }
    ("verdict_recorded".into(), "verdict recorded".into())
}

fn explore_status_phrase(st: PriorWorkStatus) -> &'static str {
    match st {
        PriorWorkStatus::JudgedSame => "Model judges: same",
        PriorWorkStatus::JudgedPartial => "Model judges: partly the same",
        PriorWorkStatus::JudgedOtherName => "Model judges: same under other names",
        PriorWorkStatus::AbstractOnly => "Model judges: overlap on abstract only",
        PriorWorkStatus::NoneInScope => "not found in the searched scope",
        PriorWorkStatus::Incomplete => "search incomplete",
    }
}
