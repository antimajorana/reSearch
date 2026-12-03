//! Display labels for proof-graph entries in the TeX and HTML session exports (E2).
//!
//! The exports show the same words as the desktop Proof DAG. Solve steps already carry their
//! badge label (N1). For chat (Direct / Research) sessions the desktop server relabels an
//! unreviewed `pending` entry as "Not reviewed" (`solve_dag_labels::relabel_unreviewed`) and
//! the node inspector prefixes a recorded verdict with its review scope ("Full review ·
//! accepted", `canvas_dag_detail.js`). The raw status stays on [`ProofItem::status`] for the
//! branch diff and the HTML status class.

use crate::latex::ProofItem;
use ledger::Event;
use research_tools::paper_key::Mode;
use research_tools::tool_profile::session_mode_from_events;
use serde_json::Value;

/// Status label shown for an unreviewed chat entry (desktop `relabel_unreviewed`).
pub(crate) const NOT_REVIEWED: &str = "Not reviewed";

fn is_solve_session(events: &[Event]) -> bool {
    session_mode_from_events(events) == Mode::Solve || events.iter().any(|e| e.kind == "solve.setup")
}

/// Review scope of the last `proof.verification` recorded for this entry after it was written.
fn review_kind<'a>(events: &'a [Event], item: &ProofItem) -> Option<Option<&'a str>> {
    events
        .iter()
        .rev()
        .filter(|e| e.seq > item.seq && e.kind == "proof.verification")
        .find(|e| e.payload.get("target_entry_id").and_then(Value::as_str) == Some(item.entry_id.as_str()))
        .map(|e| e.payload.get("kind").and_then(Value::as_str))
}

/// Labels for `entries`, in order, as the desktop Proof DAG shows them.
pub(crate) fn proof_status_labels(events: &[Event], entries: &[ProofItem]) -> Vec<String> {
    let solve = is_solve_session(events);
    entries
        .iter()
        .map(|item| {
            let status = item.status.as_str();
            if solve || status == "superseded" {
                return status.to_string();
            }
            let scope = match review_kind(events, item) {
                None if status == "pending" => return NOT_REVIEWED.to_string(),
                None => None,
                Some(kind) => match kind {
                    Some("step") => Some("Step review"),
                    Some("full") => Some("Full review"),
                    _ => None,
                },
            };
            match scope {
                Some(scope) if matches!(status, "accepted" | "rejected") => format!("{scope} · {status}"),
                _ => status.to_string(),
            }
        })
        .collect()
}
