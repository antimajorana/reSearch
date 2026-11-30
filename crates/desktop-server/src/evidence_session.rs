//! Claim evidence traversal across verified session ledger events (`evidence.rs` split).

#[path = "evidence_sources.rs"]
mod sources;

use super::{sha256, EvidenceText, MAX_ENTRY_SUPPORT_BYTES, MAX_REVIEWS, MAX_SUPPORT};
use crate::projects::Project;
use ledger::{Event, Ledger};
use research_tools::proof_dag::tool_reference_matches;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) struct Node<'a> {
    pub(super) event: &'a Event,
    pub(super) retired: bool,
    pub(super) reviews: VecDeque<&'a Event>,
    validation_decisions: VecDeque<&'a Event>,
}

pub(super) struct ToolCall<'a> {
    pub(super) request: &'a Event,
    pub(super) outcome: Option<&'a Event>,
}

pub(super) struct SessionEvidence<'a> {
    pub(super) ledger: &'a Ledger,
    pub(super) nodes: HashMap<&'a str, Node<'a>>,
    pub(super) tools: HashMap<&'a str, ToolCall<'a>>,
    pub(super) sources: HashMap<&'a str, &'a Event>,
    pub(super) source_receipts: HashMap<u64, &'a Event>,
    pub(super) project: Option<&'a Project>,
    pub(super) scrub: &'a EvidenceText,
}

impl<'a> SessionEvidence<'a> {
    pub(super) fn new(
        ledger: &'a Ledger,
        events: &'a [Event],
        project: Option<&'a Project>,
        scrub: &'a EvidenceText,
    ) -> Self {
        let mut index = Self {
            ledger,
            nodes: HashMap::new(),
            tools: HashMap::new(),
            sources: HashMap::new(),
            source_receipts: HashMap::new(),
            project,
            scrub,
        };
        for event in events {
            let data = &event.payload;
            let entry_id = data["entry_id"].as_str().unwrap_or_default();
            let call_id = data["call_id"].as_str().unwrap_or_default();
            match event.kind.as_str() {
                "proof.entry" if !entry_id.is_empty() => {
                    index.nodes.insert(
                        entry_id,
                        Node {
                            event,
                            retired: false,
                            reviews: VecDeque::new(),
                            validation_decisions: VecDeque::new(),
                        },
                    );
                }
                "proof.supersede" => {
                    if let Some(node) = index.nodes.get_mut(entry_id) {
                        node.retired = true;
                    }
                }
                "proof.verification" => {
                    if let Some(node) = data["target_entry_id"]
                        .as_str()
                        .and_then(|id| index.nodes.get_mut(id))
                    {
                        if node.reviews.len() == MAX_REVIEWS {
                            node.reviews.pop_front();
                        }
                        node.reviews.push_back(event);
                    }
                }
                "validation.plan.evaluated" => {
                    let candidate = &data["evaluation"];
                    if let Some(node) = candidate["entry_id"]
                        .as_str()
                        .and_then(|id| index.nodes.get_mut(id))
                    {
                        if candidate["entry_hash"] == node.event.event_hash {
                            if node.validation_decisions.len() == MAX_REVIEWS {
                                node.validation_decisions.pop_front();
                            }
                            node.validation_decisions.push_back(event);
                        }
                    }
                }
                "tool.request" if !call_id.is_empty() => {
                    index.tools.insert(
                        call_id,
                        ToolCall {
                            request: event,
                            outcome: None,
                        },
                    );
                }
                "tool.result" | "tool.denied" => {
                    if let Some(call) = index.tools.get_mut(call_id) {
                        call.outcome = Some(event);
                    }
                }
                "source.ingested" => {
                    if let Some(id) = data["source_id"].as_str() {
                        index.sources.insert(id, event);
                        index.source_receipts.insert(event.seq, event);
                    }
                }
                _ => {}
            }
        }
        index
    }

    pub(super) fn describe_entry(&self, session_id: &str, id: &str) -> Value {
        let node = &self.nodes[id];
        let mut support = Vec::new();
        let mut seen = HashSet::new();
        let mut todo = VecDeque::from([id]);
        let mut truncated = false;
        while let Some(current) = todo.pop_front() {
            if !seen.insert(current) {
                continue;
            }
            let Some(via) = self.nodes.get(current) else {
                continue;
            };
            let historically_invalid = via.retired
                || via
                    .reviews
                    .back()
                    .is_some_and(|r| r.payload["verdict"] == "rejected");
            if current != id && historically_invalid {
                continue;
            }
            if let Some(item) = self.describe_tool(via.event) {
                support.push(item);
            }
            support.extend(via.validation_decisions.iter().rev().filter_map(|event| {
                let decision = &event.payload;
                let status = match decision["status"].as_str()? {
                    "accepted" => "frozen_checks_passed",
                    "rejected" => "frozen_checks_failed",
                    _ => return None,
                };
                Some(json!({
                    "kind": "validation_decision",
                    "status": status,
                    "via_entry_id": current,
                    "result_seq": event.seq,
                    "plan_id": self.scrub.field(&decision["plan_id"], 72),
                    "commit_hash": sha256(&decision["commit_hash"]),
                    "candidate_value": self.scrub.field(&decision["evaluation"]["value"], 384),
                    "known_pass_passed": decision["evaluation"]["known_pass_passed"].as_bool(),
                    "planted_fail_rejected": decision["evaluation"]["planted_fail_rejected"].as_bool(),
                }))
            }));
            if let Some(project) = self.project {
                support.extend(
                    self.researcher_citations(project, session_id, current)
                        .take(MAX_SUPPORT + 1),
                );
            }
            if support.len() > MAX_SUPPORT {
                support.truncate(MAX_SUPPORT);
                truncated = true;
                break;
            }
            if let Some(dependencies) = via.event.payload["depends_on"].as_array() {
                todo.extend(dependencies.iter().filter_map(Value::as_str));
            }
        }
        let mut bytes = 0;
        let visible = support
            .iter()
            .take_while(|record| {
                bytes += serde_json::to_vec(record).map_or(0, |encoded| encoded.len());
                bytes <= MAX_ENTRY_SUPPORT_BYTES
            })
            .count();
        if visible < support.len() {
            support.truncate(visible);
            truncated = true;
        }
        let reviews: Vec<_> = node
            .reviews
            .iter()
            .rev()
            .map(|event| {
                let data = &event.payload;
                let issues: Vec<_> = data["issues"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(4)
                    .filter_map(|issue| {
                        self.scrub.field(issue.get("message").unwrap_or(issue), 280)
                    })
                    .collect();
                json!({
                    "seq": event.seq,
                    "scope": match data["kind"].as_str() {
                        Some("step") => "step",
                        Some("full") => "full",
                        _ => "unknown",
                    },
                    "verdict": match research_tools::effective_verification_verdict(data) {
                        Some("accepted") => "accepted",
                        Some("rejected") => "rejected",
                        _ => "unknown",
                    },
                    "summary": self.scrub.field(&data["summary"], 700),
                    "answer_sha256": sha256(&data["answer_sha256"]),
                    "issues": issues,
                })
            })
            .collect();
        json!({
            "entry_id": self.scrub.clean(id, 200),
            "seq": node.event.seq,
            "retired": node.retired,
            "model_reviews": reviews,
            "support": support,
            "truncated": truncated,
        })
    }

    pub(super) fn resolve_call(&self, reference: &str, entry_seq: u64) -> Option<&ToolCall<'a>> {
        self.tools.get(reference).or_else(|| {
            self.tools.iter().find_map(|(id, call)| {
                call.outcome
                    .filter(|outcome| tool_reference_matches(reference, id, outcome.seq))
                    .map(|_| call)
            })
        }).filter(|call| call.request.seq < entry_seq)
    }
}
