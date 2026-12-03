//! Statement and body for session exports of Explore and Investigate sessions (N4, N5).
//!
//! These modes record no `session.start` prompt (Explore) or only an internal task prompt
//! (Investigate), and their results live in mode events rather than proof entries. The export
//! therefore takes its statement from the mode events and its body from the same deterministic
//! write-up `re-search writeup` renders (zero model calls).

use crate::writeup::{Writeup, WriteupOptions};
use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::tool_profile::session_mode_from_events;
use serde_json::Value;
use std::path::Path;

pub(crate) struct ModeSummary {
    /// The session's mode (Explore or Investigate).
    pub mode: Mode,
    /// Problem statement shown in place of the recorded prompt.
    pub statement: Option<String>,
    /// Write-up Markdown without its leading `# title` line.
    pub markdown: String,
    /// BibTeX for the write-up's bibliography (empty when it cites nothing).
    pub bibtex: String,
}

fn text_at(payload: &Value, key: &str) -> Option<String> {
    payload[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn latest(events: &[Event], kind: &str, key: &str) -> Option<String> {
    events.iter().rev().filter(|e| e.kind == kind).find_map(|e| text_at(&e.payload, key))
}

fn build_writeup(data_dir: &Path, ledger: &Ledger, session: &str, events: &[Event], mode: Mode) -> Result<Writeup, String> {
    match mode {
        Mode::Explore => crate::writeup_idea::build_explore_writeup_from_verified(data_dir, session, events),
        _ => crate::writeup_paper::build_writeup_from_verified(data_dir, session, ledger, events, Default::default())
            .map(|b| b.writeup),
    }
}

/// Statement, body, and bibliography for an Explore or Investigate session; `None` otherwise.
pub(crate) fn mode_summary(data_dir: &Path, ledger: &Ledger, session: &str, events: &[Event]) -> Option<ModeSummary> {
    let mode = session_mode_from_events(events);
    if !matches!(mode, Mode::Explore | Mode::Investigate) {
        return None;
    }
    let doc = build_writeup(data_dir, ledger, session, events, mode);
    let statement = if mode == Mode::Explore {
        latest(events, "idea.stated", "text")
    } else {
        let title = doc.as_ref().ok().map(|d| d.title.trim().to_string()).filter(|t| !t.is_empty())
            .or_else(|| latest(events, "investigation.paper", "title"))
            .or_else(|| latest(events, "investigation.paper", "source_id").map(|s| format!("Paper source {s}")));
        let question = latest(events, "investigation.paper", "question");
        match (title, question) {
            (Some(t), Some(q)) => Some(format!("{t}\n\nQuestion: {q}")),
            (t, q) => t.or(q),
        }
    };
    let (markdown, bibtex) = match doc {
        Ok(doc) => {
            let opts = WriteupOptions { include_inline_badges: true, bib_stem: String::new() };
            let md = crate::writeup_md::render_writeup_markdown(&doc, &opts)
                .unwrap_or_else(|e| format!("The session write-up could not be rendered: {e}"));
            let body = match md.split_once('\n') {
                Some((first, rest)) if first.starts_with("# ") => rest.trim_start().to_string(),
                _ => md,
            };
            (body, crate::writeup_bib::render_bibtex(&doc.bibliography))
        }
        Err(e) => (format!("The session write-up could not be built: {e}"), String::new()),
    };
    Some(ModeSummary { mode, statement, markdown, bibtex })
}
