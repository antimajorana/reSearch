//! Experiment data types and tool receipt collectors extracted from `experiments.rs`.

use ledger::Event;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) const MAX_BRANCHES: usize = 32;
pub(crate) const MAX_OBSERVATIONS: usize = 32;
pub(crate) const MAX_TOOL_RECEIPTS: usize = 32;

#[derive(Serialize, Deserialize)]
pub(crate) struct Experiment {
    pub(crate) id: String,
    pub(crate) project_id: String,
    pub(crate) question: String,
    pub(crate) metric: Metric,
    pub(crate) budget: Budget,
    pub(crate) baseline: Baseline,
    pub(crate) created_ms: i64,
    pub(crate) revision: u64,
    pub(crate) branches: Vec<Branch>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Metric {
    pub(crate) name: String,
    pub(crate) unit: String,
    pub(crate) direction: Direction,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    Minimize,
    Maximize,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Budget {
    pub(crate) limit: f64,
    pub(crate) unit: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Baseline {
    pub(crate) session_id: String,
    pub(crate) at_seq: u64,
    pub(crate) event_hash: String,
    pub(crate) entry_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Branch {
    pub(crate) session_id: String,
    pub(crate) label: String,
    pub(crate) fork_seq: u64,
    pub(crate) fork_event_hash: String,
    pub(crate) registered_ms: i64,
    pub(crate) observations: Vec<Observation>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Observation {
    pub(crate) status: Outcome,
    pub(crate) actual_budget: f64,
    pub(crate) score: Option<f64>,
    pub(crate) note: String,
    pub(crate) within_budget: bool,
    pub(crate) observed_ms: i64,
    pub(crate) evidence: Evidence,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Completed,
    Failed,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Evidence {
    pub(crate) seq: u64,
    pub(crate) event_hash: String,
    pub(crate) entry_id: Option<String>,
    pub(crate) tools: Vec<ToolReceipt>,
    pub(crate) tools_omitted: usize,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ToolReceipt {
    pub(crate) tool: String,
    pub(crate) call_id: String,
    pub(crate) request_seq: u64,
    pub(crate) result_seq: Option<u64>,
    pub(crate) result: ToolResult,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolResult {
    Pending,
    RecordedOk,
    Denied,
    Error,
}

#[derive(Deserialize)]
pub(crate) struct NewExperiment {
    pub(crate) question: String,
    pub(crate) metric: Metric,
    pub(crate) budget: Budget,
    pub(crate) baseline: Cutoff,
}

#[derive(Deserialize)]
pub(crate) struct Cutoff {
    pub(crate) session_id: String,
    pub(crate) at_seq: u64,
}

#[derive(Deserialize)]
pub(crate) struct NewBranch {
    pub(crate) session_id: String,
    pub(crate) label: String,
}

#[derive(Deserialize)]
pub(crate) struct NewObservation {
    pub(crate) status: Outcome,
    pub(crate) actual_budget: f64,
    pub(crate) score: Option<f64>,
    #[serde(default)]
    pub(crate) note: String,
    pub(crate) at_seq: Option<u64>,
}

pub(crate) fn collect_tool_receipts(events: &[Event]) -> (Vec<ToolReceipt>, usize) {
    let mut indices = HashMap::new();
    let mut receipts: Vec<ToolReceipt> = Vec::new();
    for event in events {
        let Some(call_id) = event.payload["call_id"].as_str() else {
            continue;
        };
        match event.kind.as_str() {
            "tool.request" => {
                if let Some(tool) = event.payload["tool"].as_str() {
                    indices.insert(call_id, receipts.len());
                    receipts.push(ToolReceipt {
                        tool: tool.chars().take(128).collect(),
                        call_id: call_id.chars().take(128).collect(),
                        request_seq: event.seq,
                        result_seq: None,
                        result: ToolResult::Pending,
                    });
                }
            }
            "tool.result" | "tool.denied" => {
                if let Some(&index) = indices.get(call_id) {
                    let receipt = &mut receipts[index];
                    receipt.result_seq = Some(event.seq);
                    receipt.result = if event.kind == "tool.denied" {
                        ToolResult::Denied
                    } else if event.payload["ok"].as_bool() == Some(true) {
                        ToolResult::RecordedOk
                    } else {
                        ToolResult::Error
                    };
                }
            }
            _ => {}
        }
    }
    let omitted = receipts.len().saturating_sub(MAX_TOOL_RECEIPTS);
    (receipts.split_off(omitted), omitted)
}
