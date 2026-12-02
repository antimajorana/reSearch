//! Investigate staged pilot budgets (Lesson 4), F4 exact-quote pre-citation checks,
//! and request/skeleton validation helpers split from `investigation_tasks.rs`.

use crate::investigation::latest;
use crate::investigation_skeleton::{EVENT_INVESTIGATION_PAPER, EVENT_INVESTIGATION_SKELETON};
use crate::routes_session::{bad, conflict, internal};
use crate::state::DesktopState;
use ledger::{Event, Ledger};
use research_tools::investigation_markers::InvestigationTaskKind;
use research_tools::quote_core::{verify_quote, QuoteFault, VerifiedQuote};
use research_tools::skeleton::PaperSkeleton;
use research_tools::WorkspaceSandbox;
use serde_json::{json, Value};
use std::collections::HashSet;

/// Default model-call budget for the initial Investigate pilot pass (Lesson 4).
pub const PILOT_MAX_TURNS: u32 = 4;
/// Ledger event emitted when an unsettled pilot pass escalates to the full budget.
pub const EVENT_INVESTIGATION_STAGE_ESCALATED: &str = "investigation.stage_escalated";
/// Internal request field storing the resolved stage (`"pilot"` or `"full"`).
pub const TASK_STAGE_FIELD: &str = "_investigation_task_stage";
/// Internal request field storing the pilot-stage turn cap.
pub const TASK_PILOT_CAP_FIELD: &str = "_investigation_task_pilot_cap";
/// Internal request field storing the full-stage turn cap.
pub const TASK_FULL_CAP_FIELD: &str = "_investigation_task_full_cap";

pub(crate) const EVENT_SOURCE_INGESTED: &str = "source.ingested";
pub(crate) const MAX_DEPTH_CHARS: usize = 64;
pub(crate) const MAX_FOCUS_CHARS: usize = 2_000;
const MAX_NEARBY_TAGS: usize = 8;

/// Execution stage for an Investigate v2 task pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvestigationStage {
    Pilot,
    Full,
}

impl InvestigationStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pilot => "pilot",
            Self::Full => "full",
        }
    }

    pub fn from_str_opt(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("full") => Self::Full,
            _ => Self::Pilot,
        }
    }
}

/// Resolved pilot and full hard caps for a task pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvestigationStageCaps {
    pub stage: InvestigationStage,
    pub pilot_max_turns: u32,
    pub full_max_turns: u32,
    pub active_cap: u32,
}

/// Resolve pilot vs full stage caps. Continuations or explicit `stage = "full"` run at `full_cap`;
/// fresh passes start in `pilot` capped at `min(PILOT_MAX_TURNS, full_cap)`.
pub fn resolve_stage_caps(
    full_cap: u32,
    requested_stage: Option<&str>,
    continue_from: Option<u64>,
) -> InvestigationStageCaps {
    let full_max_turns = full_cap.max(1);
    let pilot_max_turns = PILOT_MAX_TURNS.min(full_max_turns);
    let wants_full = requested_stage.is_some_and(|s| s.trim().eq_ignore_ascii_case("full"));
    if wants_full || continue_from.is_some() {
        InvestigationStageCaps {
            stage: InvestigationStage::Full,
            pilot_max_turns,
            full_max_turns,
            active_cap: full_max_turns,
        }
    } else {
        InvestigationStageCaps {
            stage: InvestigationStage::Pilot,
            pilot_max_turns,
            full_max_turns,
            active_cap: pilot_max_turns,
        }
    }
}

/// Returns `true` ONLY when a pilot pass ended unsettled at its pilot cap and has remaining full budget.
pub fn should_escalate_pilot(
    stage: InvestigationStage,
    settled: bool,
    model_calls: u64,
    pilot_cap: u32,
    full_cap: u32,
    hit_turn_cap: bool,
) -> bool {
    stage == InvestigationStage::Pilot
        && !settled
        && pilot_cap < full_cap
        && (hit_turn_cap || model_calls >= u64::from(pilot_cap))
}

/// Append `investigation.stage_escalated` v1 when an unsettled pilot pass escalates to full stage.
#[allow(clippy::too_many_arguments)]
pub fn emit_stage_escalated(
    ledger: &Ledger,
    session_id: &str,
    request_seq: u64,
    task: InvestigationTaskKind,
    pilot_cap: u32,
    full_cap: u32,
    model_calls: u64,
    reason: &str,
) -> Result<u64, String> {
    let payload = json!({
        "request_seq": request_seq,
        "task": task.as_str(),
        "from_stage": InvestigationStage::Pilot.as_str(),
        "to_stage": InvestigationStage::Full.as_str(),
        "pilot_cap": pilot_cap,
        "full_cap": full_cap,
        "model_calls": model_calls,
        "reason": reason,
    });
    ledger
        .append(session_id, EVENT_INVESTIGATION_STAGE_ESCALATED, 1, &payload)
        .map_err(|e| e.to_string())
}

/// Candidate literature quote checked for exact source match before citing (F4 rule).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitedQuoteCandidate {
    pub source_id: String,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub quote: String,
}

/// Reject empty quotes or any quote that is not an exact substring of `source_text`.
pub fn verify_exact_quote_in_text(source_text: &str, quote: &str) -> Result<(), String> {
    if quote.trim().is_empty() {
        return Err("Quote must be non-empty before citing.".into());
    }
    if !source_text.contains(quote) {
        return Err("Quote does not appear verbatim in the source text.".into());
    }
    Ok(())
}

/// F4 pre-citation check: verifies the quote via `quote_core::verify_quote`
/// AND enforces exact substring presence in the returned excerpt.
#[allow(clippy::result_large_err)]
pub fn verify_literature_quote_before_citing(
    sandbox: &WorkspaceSandbox,
    session: &str,
    events: &[Event],
    candidate: &CitedQuoteCandidate,
) -> Result<VerifiedQuote, QuoteFault> {
    if candidate.quote.trim().is_empty() {
        return Err(QuoteFault {
            code: "empty_quote".into(),
            message: "Quote must be non-empty before citing.".into(),
            start_line: (candidate.start_line > 0).then_some(candidate.start_line),
            end_line: (candidate.end_line > 0).then_some(candidate.end_line),
            true_text: None,
        });
    }
    let matched = verify_quote(
        sandbox, session, events, &candidate.source_id, &candidate.path,
        candidate.start_line, candidate.end_line, &candidate.quote,
    )?;
    if let Err(msg) = verify_exact_quote_in_text(&matched.excerpt, &candidate.quote) {
        return Err(QuoteFault {
            code: "quote_not_exact".into(),
            message: msg,
            start_line: Some(matched.quote_ref.start_line),
            end_line: Some(matched.quote_ref.end_line),
            true_text: Some(matched.excerpt),
        });
    }
    Ok(matched)
}

/// Split candidate citation quotes into `(exact_matches, rejected)` against `source_text`.
pub fn filter_verified_citations(source_text: &str, quotes: &[&str]) -> (Vec<String>, Vec<String>) {
    let (mut matched, mut rejected) = (Vec::new(), Vec::new());
    for &q in quotes {
        if verify_exact_quote_in_text(source_text, q).is_ok() {
            matched.push(q.to_string());
        } else {
            rejected.push(q.to_string());
        }
    }
    (matched, rejected)
}

pub(crate) fn parse_task_kind(raw: Option<&str>) -> Result<InvestigationTaskKind, (u16, String)> {
    let name = raw.map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| bad("Provide `task` (`orient`, `open`, or `context`)."))?;
    if name == "prior_work" {
        return Err(bad("Prior-work tasks inside Investigate are deferred (V14); use Explore instead."));
    }
    match InvestigationTaskKind::from_str_exact(name) {
        Some(k @ (InvestigationTaskKind::Orient | InvestigationTaskKind::Open | InvestigationTaskKind::Context)) => Ok(k),
        _ => Err(bad(format!("Unknown Investigate task `{name}`; expected `orient`, `open`, or `context`."))),
    }
}

pub(crate) fn parse_optional_text(val: Option<&Value>, field: &str, limit: usize) -> Result<Option<String>, (u16, String)> {
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() { return Ok(None); }
            if trimmed.chars().count() > limit {
                return Err(bad(format!("`{field}` must be at most {limit} characters.")));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(bad(format!("`{field}` must be a string."))),
    }
}

pub(crate) fn parse_and_validate_tags(
    val: Option<&Value>, task: InvestigationTaskKind, skeleton: &PaperSkeleton, events: &[Event],
) -> Result<Vec<String>, (u16, String)> {
    let (mut tags, mut seen) = (Vec::new(), HashSet::new());
    match val {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                let raw = item.as_str().map(str::trim).filter(|s| !s.is_empty())
                    .ok_or_else(|| bad("`tags` must be an array of non-empty tag strings."))?;
                if seen.insert(raw.to_string()) { tags.push(raw.to_string()); }
            }
        }
        Some(_) => return Err(bad("`tags` must be an array of tag strings.")),
    }
    if matches!(task, InvestigationTaskKind::Open | InvestigationTaskKind::Context) && tags.is_empty() {
        return Err(bad(format!("Task `{}` requires at least one node tag in `tags`.", task.as_str())));
    }
    let model_nodes = research_tools::map_model_nodes::collect_existing_model_nodes(skeleton, events);
    let mut valid_tags: Vec<&str> = skeleton.nodes.iter().filter_map(|n| n.tag.as_deref()).collect();
    valid_tags.extend(model_nodes.keys().map(String::as_str));
    let valid_set: HashSet<&str> = valid_tags.iter().copied().collect();
    for tag in &tags {
        if !valid_set.contains(tag.as_str()) {
            let nearby = suggest_nearby_tags(tag, &valid_tags);
            let hint = if nearby.is_empty() { String::new() } else { format!(" Valid tags include: {}.", nearby.join(", ")) };
            return Err(bad(format!("Unknown node tag `{tag}` for this pinned paper.{hint}")));
        }
    }
    Ok(tags)
}

fn suggest_nearby_tags<'a>(needle: &str, valid: &[&'a str]) -> Vec<&'a str> {
    let low = needle.to_ascii_lowercase();
    let mut out: Vec<&str> = valid.iter().copied()
        .filter(|t| { let tl = t.to_ascii_lowercase(); tl.contains(&low) || low.contains(&tl) })
        .take(MAX_NEARBY_TAGS).collect();
    for &t in valid {
        if out.len() >= MAX_NEARBY_TAGS { break; }
        if !out.contains(&t) { out.push(t); }
    }
    out
}

pub(crate) fn load_pinned_skeleton(
    state: &DesktopState, session_id: &str, ledger: &Ledger, events: &[Event], required_seq: Option<u64>,
) -> Result<(String, u64, PaperSkeleton), (u16, String)> {
    const NEED_SKEL: &str = "Build or pin the deterministic paper skeleton before starting an Investigate task.";
    let source_id = latest(events, EVENT_INVESTIGATION_PAPER)
        .and_then(|e| e.payload["source_id"].as_str()).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| bad(NEED_SKEL))?.to_string();

    let skel_ev = match required_seq {
        Some(seq) => events.iter().find(|e| {
            e.seq == seq && e.kind == EVENT_INVESTIGATION_SKELETON && e.payload["source_id"].as_str() == Some(source_id.as_str())
        }).ok_or_else(|| conflict(format!("Pinned skeleton seq {seq} is no longer available.")))?,
        None => {
            if let Some(ev) = events.iter().rev().find(|e| {
                e.kind == EVENT_INVESTIGATION_SKELETON && e.payload["source_id"].as_str() == Some(source_id.as_str())
            }) {
                ev
            } else {
                // Older Investigation sessions (`investigate.md` §8.4) may have `investigation.paper`
                // and hash-verified `source.ingested` files without an `investigation.skeleton` event yet.
                let built = crate::investigation_skeleton::ensure_skeleton_on_open(state, session_id)?
                    .filter(|rec| rec.skeleton.source_id == source_id)
                    .ok_or_else(|| bad(NEED_SKEL))?;
                return Ok((source_id, built.event_seq, built.skeleton));
            }
        }
    };

    let blob_hash = skel_ev.payload["blob"].as_str()
        .ok_or_else(|| internal("stored investigation.skeleton missing `blob` hash"))?;
    let bytes = ledger.get_blob(blob_hash)
        .map_err(|e| internal(format!("failed to read skeleton blob `{blob_hash}`: {e}")))?;
    if ledger::sha256_hex(&bytes) != blob_hash {
        return Err(internal(format!("skeleton blob hash mismatch for `{blob_hash}`")));
    }
    let skeleton: PaperSkeleton = serde_json::from_slice(&bytes)
        .map_err(|e| internal(format!("failed to decode skeleton blob: {e}")))?;
    if skeleton.source_id != source_id {
        return Err(internal("skeleton blob source_id does not match pinned paper"));
    }
    Ok((source_id, skel_ev.seq, skeleton))
}

pub(crate) fn find_source_receipt<'a>(events: &'a [Event], source_id: &str, seq: Option<u64>) -> Option<&'a Event> {
    events.iter().rev().find(|e| {
        e.kind == EVENT_SOURCE_INGESTED
            && e.payload["source_id"].as_str() == Some(source_id)
            && seq.is_none_or(|s| e.seq == s)
    })
}

pub(crate) fn clamp_cap(requested: Option<u64>, default_cap: u32) -> u32 {
    match requested {
        Some(n) if n >= 1 && n <= u64::from(default_cap) => n as u32,
        _ => default_cap,
    }
}

pub(crate) fn require_task_provider_configured(state: &DesktopState, session_id: &str, req: &Value) -> Result<(), (u16, String)> {
    if let Some(p) = req.get("provider").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        agent::ProviderKind::parse(p).map_err(bad)?;
        return Ok(());
    }
    let meta = state.load_meta(session_id);
    let has_meta_p = meta.as_ref().and_then(|m| m.default_provider.as_deref()).is_some_and(|s| !s.trim().is_empty());
    let ui = state.load_ui_settings();
    let has_am_orch = ui.agent_models.get("orchestrator").is_some_and(|s| agent::ProviderKind::parse(&s.provider).is_ok());
    let has_ui_p = ui.default_provider.as_deref().is_some_and(|s| !s.trim().is_empty());
    if has_meta_p || has_am_orch || has_ui_p { return Ok(()); }
    let store = agent::ProviderKeyStore::load_from_data_dir(&state.cfg.data_dir).unwrap_or_default();
    let anthropic_ready = crate::connections::credential(state, agent::ProviderKind::Anthropic, &store)
        .ok().is_some_and(|c| c.key.is_some());
    if anthropic_ready { return Ok(()); }
    Err(bad("Choose a provider before starting an Investigate task: pass `provider` in the request, select a model in the toolbar, or set `default_provider` in Settings (re:Search never falls back silently to another provider)."))
}

pub(crate) fn is_interruption_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("transport") || low.contains("interrupted") || low.contains("connection")
        || low.contains("timed out") || low.contains("timeout")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilot_stage_settles_without_escalation() {
        let caps = resolve_stage_caps(8, None, None);
        assert_eq!((caps.stage, caps.pilot_max_turns, caps.full_max_turns, caps.active_cap), (InvestigationStage::Pilot, 4, 8, 4));
        assert!(!should_escalate_pilot(caps.stage, true, 4, 4, 8, true));
        assert!(!should_escalate_pilot(caps.stage, false, 2, 4, 8, false));

        let small = resolve_stage_caps(2, None, None);
        assert_eq!((small.pilot_max_turns, small.active_cap), (2, 2));
        assert!(!should_escalate_pilot(small.stage, false, 2, 2, 2, true));
        assert_eq!(resolve_stage_caps(10, Some("full"), None).stage, InvestigationStage::Full);
        assert_eq!(resolve_stage_caps(10, None, Some(15)).stage, InvestigationStage::Full);
    }

    #[test]
    fn pilot_stage_escalates_only_when_unsettled_and_emits_event() {
        assert!(should_escalate_pilot(InvestigationStage::Pilot, false, 4, 4, 8, true));
        assert!(should_escalate_pilot(InvestigationStage::Pilot, false, 4, 4, 8, false));
        assert!(!should_escalate_pilot(InvestigationStage::Full, false, 8, 4, 8, true));

        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap();
        let sid = "s-pilot-esc";
        let esc_seq = emit_stage_escalated(&ledger, sid, 7, InvestigationTaskKind::Orient, 4, 8, 4, "pilot_turn_cap_reached").unwrap();
        let ev = &ledger.read_session(sid).unwrap()[0];
        assert_eq!((ev.seq, ev.kind.as_str()), (esc_seq, EVENT_INVESTIGATION_STAGE_ESCALATED));
        assert_eq!(ev.payload["from_stage"], "pilot");
        assert_eq!(ev.payload["to_stage"], "full");
        assert_eq!((ev.payload["pilot_cap"].as_u64(), ev.payload["full_cap"].as_u64(), ev.payload["model_calls"].as_u64()), (Some(4), Some(8), Some(4)));
    }

    #[test]
    fn f4_exact_quote_check_passes_exact_and_rejects_paraphrase() {
        let source = "Theorem 1: Every bounded monotone sequence converges.\nProof omitted.\n";
        assert!(verify_exact_quote_in_text(source, "Every bounded monotone sequence converges.").is_ok());
        assert!(verify_exact_quote_in_text(source, "").is_err());
        assert!(verify_exact_quote_in_text(source, "Every bounded sequence converges.").is_err());
        let (matched, rejected) = filter_verified_citations(source, &[
            "Every bounded monotone sequence converges.", "Every bounded sequence converges.", "Proof omitted.", "   ",
        ]);
        assert_eq!(matched, vec!["Every bounded monotone sequence converges.", "Proof omitted."]);
        assert_eq!(rejected, vec!["Every bounded sequence converges.", "   "]);

        let tmp = tempfile::tempdir().unwrap();
        let env = research_tools::ResearchEnv::new(tmp.path());
        let db = std::sync::Mutex::new(Ledger::open(tmp.path()).unwrap());
        let sid = "s-quote-f4";
        let ing = research_tools::ingest_bytes(&env.sandbox(), &db, &research_tools::IngestRequest {
            session_id: sid, file_name: "paper.txt", origin: "unit fixture",
            raw_bytes: source.as_bytes(), source_id_hint: Some("src-1"),
            section_filter: None, title: Some("Unit Fixture"),
        }).unwrap();
        let events = db.into_inner().unwrap().read_session(sid).unwrap();
        let exact = CitedQuoteCandidate {
            source_id: ing.source_id, path: ing.primary_path.unwrap(), start_line: 1, end_line: 1,
            quote: "Every bounded monotone sequence converges.".into(),
        };
        assert_eq!(verify_literature_quote_before_citing(&env.sandbox(), sid, &events, &exact).unwrap().quote_ref.start_line, 1);
        let paraphrased = CitedQuoteCandidate { quote: "Every bounded sequence converges.".into(), ..exact.clone() };
        assert!(verify_literature_quote_before_citing(&env.sandbox(), sid, &events, &paraphrased).is_err());
        let ws_altered = CitedQuoteCandidate { quote: "Every  bounded monotone sequence converges.".into(), ..exact };
        assert_eq!(verify_literature_quote_before_citing(&env.sandbox(), sid, &events, &ws_altered).unwrap_err().code, "quote_not_exact");
    }
}
