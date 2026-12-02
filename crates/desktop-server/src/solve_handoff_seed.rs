//! Solve hand-off cited-premise seeding and strictly read-only view/result-sheet enrichment (Lesson 5).
//!
//! Governance:
//! - H4: `build_inherited_premises_view` and `enrich_solve_view_with_handoff_premises` are
//!   strictly read-only (zero ledger writes).
//! - Rule 2: `parse_explicit_cited_premises` enforces `CitedPremiseSpec`'s `deny_unknown_fields`
//!   so `tier`/`badge`/`verdict` are rejected with HTTP 400.
//! - Rule F4: NEVER writes `evidence.quote` or `StepEntryType::ReferenceLookup` unless
//!   `research_tools::quote_core::verify_quote_ref` succeeds against the child's copied sources.
//! - R22: Cited premises use `wording::BADGE_CITED` (`"Found"`) or `wording::BADGE_GIVEN` (`"Given"`).

use crate::routes_session::{bad, internal};
use crate::solve_projection::SolveViewProjection;
use crate::state::DesktopState;
use export::handoff::{
    build_cited_premises_from_packet, DroppedQuote, HandoffPacket, HANDOFF_PACKET_EVENT,
    HANDOFF_SENT_EVENT,
};
use ledger::{Event, Ledger};
use research_tools::paper_key::{Mode, PaperKey};
use research_tools::pdf_pages::PageRecord;
use research_tools::quote_core::{
    clip_quote, quote_sha256, verify_quote, verify_quote_ref, EvidenceModeMeta,
    EvidenceQuotePayload, QuoteRef, EVIDENCE_QUOTE_EVENT, MAX_DISPLAY_QUOTE_CHARS,
};
use research_tools::solve_model::{event_kinds, StepEntryType, StepOrigin};
use research_tools::solve_setup_cited::{
    build_cited_premise_entry_payload, collect_cited_inputs_from_solve_state,
    format_premise_details, format_premise_summary, premise_section_heading,
    validate_cited_premises, CitedPremiseSpec,
};
use research_tools::solve_state::SolveState;
use research_tools::solve_status::{wording, Tier};
use research_tools::{SandboxRoot, WorkspaceSandbox};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

type QuoteKey = (String, String, usize, usize, String);

/// Outcome of seeding inherited / explicit cited premises during `POST /solve/setup`.
#[derive(Debug, Clone, Default)]
pub struct SeededHandoffPremises {
    pub cited_entry_ids: Vec<String>,
    pub given_entry_ids: Vec<String>,
    pub dropped_quotes: Vec<DroppedQuote>,
}

/// Strictly parse optional `cited_premises` from a `POST /solve/setup` request body.
/// Rejects unknown fields (`tier`, `badge`, `verdict`) via `CitedPremiseSpec`'s `deny_unknown_fields`.
pub fn parse_explicit_cited_premises(body: &[u8]) -> Result<Vec<CitedPremiseSpec>, (u16, String)> {
    let val: Value =
        serde_json::from_slice(body).map_err(|e| bad(format!("invalid solve setup JSON: {e}")))?;
    let Some(raw) = val.get("cited_premises").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let parsed: Vec<CitedPremiseSpec> = serde_json::from_value(raw.clone())
        .map_err(|e| bad(format!("invalid `cited_premises`: {e}")))?;
    validate_cited_premises(&parsed).map_err(bad)
}

/// Seed cited (`ReferenceLookup`) and downgraded (`Assumption`) premise steps during `POST /solve/setup`.
/// Idempotent across setup revisions: existing active entries are reused without duplication or superseding.
pub fn seed_handoff_premises_on_setup(
    state: &DesktopState,
    ledger: &Ledger,
    session_id: &str,
    existing_events: &[Event],
    folded: &SolveState,
    explicit_premises: &[CitedPremiseSpec],
) -> Result<SeededHandoffPremises, (u16, String)> {
    let packet = find_handoff_packet(existing_events);
    let packet_premises = packet
        .as_ref()
        .map(|pkt| build_cited_premises_from_packet(pkt, None))
        .unwrap_or_default();
    let combined = combine_premises(packet_premises, explicit_premises);
    if combined.is_empty() {
        return Ok(SeededHandoffPremises::default());
    }

    let origin_quote_texts = packet
        .as_ref()
        .and_then(|pkt| ledger.read_session(&pkt.from.session).ok())
        .map(|evs| build_origin_quote_lookup(&evs))
        .unwrap_or_default();

    let (mut existing_cited, mut existing_given) = index_existing_entries(folded);
    let mut next_num = folded
        .entries
        .iter()
        .filter_map(|e| e.entry_id.strip_prefix("e-").and_then(|n| n.parse::<u64>().ok()))
        .max()
        .unwrap_or(0);

    let ingested_by_source = index_ingested_events(existing_events);
    let sandbox = WorkspaceSandbox::new(&state.cfg.data_dir, None);
    let mut out = SeededHandoffPremises::default();

    for (premise, from_packet) in combined {
        let Some(ref qref) = premise.quote_ref else {
            emit_or_reuse_given(ledger, session_id, &premise, &mut next_num, &mut existing_given, &mut out.given_entry_ids)?;
            continue;
        };
        let qk = quote_key(qref);
        if let Some(eid) = existing_cited.get(&qk) {
            push_unique(&mut out.cited_entry_ids, eid.clone());
            continue;
        }

        let candidate = resolve_candidate_quote_text(&sandbox, session_id, &premise, qref, &origin_quote_texts);
        let verified_res = match candidate {
            Some(ref text) => verify_quote_ref(&sandbox, session_id, existing_events, qref, text)
                .map(|v| (v, text.clone()))
                .map_err(|fault| fault.to_string()),
            None => Err("verbatim quote text unavailable or lines do not match quote_sha256 in child".into()),
        };

        match verified_res {
            Ok((mut verified, mut verified_text)) => {
                if verified_text.chars().count() > MAX_DISPLAY_QUOTE_CHARS {
                    let clipped = clip_quote(&verified_text).to_string();
                    if let Ok(re) = verify_quote(
                        &sandbox, session_id, existing_events, &verified.quote_ref.source_id,
                        &verified.quote_ref.path, verified.quote_ref.start_line, verified.quote_ref.end_line, &clipped,
                    ) {
                        verified = re;
                        verified_text = clipped;
                    }
                }
                let meta = EvidenceModeMeta {
                    paper_key: premise.paper_key.as_deref().and_then(|pk| PaperKey::parse(pk).ok()),
                    ..EvidenceModeMeta::default()
                };
                let mut eq_payload = match EvidenceQuotePayload::from_verified(&verified, &verified_text, "host:handoff", meta) {
                    Ok(p) => p,
                    Err(reason) => {
                        out.dropped_quotes.push(make_dropped_quote(&premise, qref, reason));
                        if from_packet {
                            emit_or_reuse_given(ledger, session_id, &premise, &mut next_num, &mut existing_given, &mut out.given_entry_ids)?;
                        }
                        continue;
                    }
                };
                eq_payload.excerpt = clip_quote(&eq_payload.excerpt).to_string();
                let excerpt_out = clip_quote(&verified_text).to_string();
                let mut eq_val = serde_json::to_value(&eq_payload).map_err(|e| internal(e.to_string()))?;
                if let Some(obj) = eq_val.as_object_mut() {
                    obj.insert("by".into(), json!("handoff"));
                    if let Some(ing_ev) = ingested_by_source.get(verified.quote_ref.source_id.as_str()) {
                        let (ocr, page) = detect_ocr_and_page(ing_ev, verified.quote_ref.start_line, verified.quote_ref.end_line);
                        if ocr { obj.insert("ocr".into(), json!(true)); }
                        if let Some(pg) = page { obj.insert("page".into(), json!(pg)); }
                    }
                }

                let ev_seq = ledger
                    .append_with_hash(session_id, event_kinds::EVIDENCE_QUOTE, 1, &eq_val)
                    .map_err(|e| internal(format!("failed to write evidence.quote: {e}")))?
                    .seq;
                let verified_qref = QuoteRef { evidence_seq: Some(ev_seq), ..verified.quote_ref };
                next_num += 1;
                let eid = format!("e-{next_num}");
                let entry_payload = build_cited_premise_entry_payload(&eid, &premise, Some(&verified_qref), Some(&excerpt_out));
                ledger
                    .append_with_hash(session_id, event_kinds::PROOF_ENTRY, 1, &entry_payload)
                    .map_err(|e| internal(format!("failed to write cited proof.entry: {e}")))?;

                existing_cited.insert(quote_key(&verified_qref), eid.clone());
                existing_cited.insert(qk, eid.clone());
                push_unique(&mut out.cited_entry_ids, eid);
            }
            Err(reason) => {
                // Rule F4: NEVER write `evidence.quote` or `ReferenceLookup` on verification failure.
                out.dropped_quotes.push(make_dropped_quote(&premise, qref, reason));
                if from_packet {
                    emit_or_reuse_given(ledger, session_id, &premise, &mut next_num, &mut existing_given, &mut out.given_entry_ids)?;
                }
            }
        }
    }

    Ok(out)
}

/// Strictly read-only view of inherited hand-off premises for Solve setup / view (`H4`).
pub fn build_inherited_premises_view(
    data_dir: &Path,
    proj: &SolveViewProjection,
    ledger: Option<&Ledger>,
    session_id: &str,
) -> Option<Value> {
    let ledger = ledger?;
    let events = ledger.read_session(session_id).ok()?;
    let packet = find_handoff_packet(&events)?;

    let origin_events = ledger.read_session(&packet.from.session).ok().unwrap_or_default();
    let quotes_dropped = origin_events
        .iter()
        .rev()
        .find_map(|ev| {
            (ev.kind == HANDOFF_SENT_EVENT && ev.payload["child_session"].as_str() == Some(session_id))
                .then(|| ev.payload["quotes_dropped"].as_u64().unwrap_or(0) as usize)
        })
        .unwrap_or(0);

    let specs = build_cited_premises_from_packet(&packet, None);
    if specs.is_empty() && quotes_dropped == 0 {
        return None;
    }

    let child_excerpts = extract_child_quote_excerpts(&events);
    let origin_quote_texts = build_origin_quote_lookup(&origin_events);
    let sandbox = WorkspaceSandbox::new(data_dir, None);

    let mut cited_by_qkey: BTreeMap<QuoteKey, (String, Option<u64>)> = BTreeMap::new();
    let mut given_by_text: BTreeMap<(String, String), String> = BTreeMap::new();
    for entry in proj.solve.active_entries() {
        if entry.entry_type == StepEntryType::ReferenceLookup {
            if let Some(ref q) = entry.source_ref {
                cited_by_qkey.insert(quote_key(q), (entry.entry_id.clone(), q.evidence_seq));
            }
        } else if entry.source_ref.is_none() && entry.origin == Some(StepOrigin::Given) {
            given_by_text.insert((entry.summary.clone(), entry.details.clone()), entry.entry_id.clone());
        }
    }

    let setup_done = proj.solve.setup.is_some();
    let mut extra_dropped = 0usize;
    let premises_json: Vec<Value> = specs
        .iter()
        .map(|spec| {
            if let Some(ref qref) = spec.quote_ref {
                let seeded = cited_by_qkey.get(&quote_key(qref));
                let active_cited = seeded.and_then(|(eid, ev_seq)| {
                    proj.solve.tier(eid).is_some_and(|t| t.own == Tier::Cited).then_some((eid, *ev_seq))
                });
                if setup_done && active_cited.is_none() {
                    extra_dropped += 1;
                    let key = (format_premise_summary(spec), format_premise_details(spec, None, None));
                    let entry_id = given_by_text.get(&key).cloned();
                    return json!({
                        "id": spec.id, "role": spec.role, "label": spec.label, "text": spec.text,
                        "status": "given", "badge_label": wording::BADGE_GIVEN, "entry_id": entry_id,
                        "downgraded": true,
                        "source_id": Value::Null, "path": Value::Null,
                        "start_line": Value::Null, "end_line": Value::Null,
                        "paper_key": spec.paper_key, "excerpt": Value::Null,
                    });
                }
                let entry_id = active_cited.map(|(eid, _)| eid.clone());
                let excerpt = active_cited
                    .and_then(|(_, ev_seq)| ev_seq.and_then(|s| child_excerpts.get(&s)).cloned())
                    .or_else(|| origin_quote_texts.get(&qref.quote_sha256).cloned())
                    .or_else(|| (quote_sha256(&spec.text) == qref.quote_sha256).then(|| spec.text.clone()))
                    .or_else(|| read_matching_lines_readonly(&sandbox, session_id, qref))
                    .map(|s| clip_quote(&s).to_string());
                json!({
                    "id": spec.id, "role": spec.role, "label": spec.label, "text": spec.text,
                    "status": "cited", "badge_label": wording::BADGE_CITED, "entry_id": entry_id,
                    "source_id": qref.source_id, "path": qref.path,
                    "start_line": qref.start_line, "end_line": qref.end_line,
                    "paper_key": spec.paper_key, "excerpt": excerpt,
                })
            } else {
                let key = (format_premise_summary(spec), format_premise_details(spec, None, None));
                let entry_id = given_by_text.get(&key).cloned();
                json!({
                    "id": spec.id, "role": spec.role, "label": spec.label, "text": spec.text,
                    "status": "given", "badge_label": wording::BADGE_GIVEN, "entry_id": entry_id,
                    "source_id": Value::Null, "path": Value::Null,
                    "start_line": Value::Null, "end_line": Value::Null,
                    "paper_key": spec.paper_key, "excerpt": Value::Null,
                })
            }
        })
        .collect();

    Some(json!({
        "heading": premise_section_heading(packet.from.mode),
        "from_mode": packet.from.mode,
        "source_mode": packet.from.mode,
        "from_session": packet.from.session,
        "from_node_id": packet.from.id,
        "quotes_dropped": quotes_dropped + extra_dropped,
        "premises": premises_json,
    }))
}

/// Strictly read-only enrichment of a Solve view JSON payload with `result_sheet.cited_inputs`
/// and top-level `inherited_premises` (`H4`).
pub fn enrich_solve_view_with_handoff_premises(
    data_dir: &Path,
    view: &mut Value,
    proj: &SolveViewProjection,
    ledger: Option<&Ledger>,
    session_id: &str,
) {
    let events = ledger.and_then(|l| l.read_session(session_id).ok()).unwrap_or_default();
    let excerpts = extract_child_quote_excerpts(&events);
    let origin_mode: Option<Mode> = find_handoff_packet(&events)
        .map(|pkt| pkt.from.mode)
        .or_else(|| proj.solve.setup.as_ref().and_then(|s| s.origin.as_ref()).map(|o| o.mode));
    let cited_inputs = collect_cited_inputs_from_solve_state(&proj.solve, origin_mode, &excerpts);
    if let Some(sheet) = view.get_mut("result_sheet").and_then(Value::as_object_mut) {
        sheet.insert("cited_inputs".into(), json!(cited_inputs));
    }
    let inherited = build_inherited_premises_view(data_dir, proj, ledger, session_id);
    if let Some(obj) = view.as_object_mut() {
        obj.insert("inherited_premises".into(), inherited.unwrap_or(Value::Null));
    }
}

fn index_existing_entries(folded: &SolveState) -> (BTreeMap<QuoteKey, String>, BTreeMap<(String, String), String>) {
    let mut cited = BTreeMap::new();
    let mut given = BTreeMap::new();
    for entry in folded.active_entries() {
        if entry.entry_type == StepEntryType::ReferenceLookup {
            if let Some(ref q) = entry.source_ref {
                cited.insert(quote_key(q), entry.entry_id.clone());
            }
        } else if entry.source_ref.is_none() && entry.origin == Some(StepOrigin::Given) {
            given.insert((entry.summary.clone(), entry.details.clone()), entry.entry_id.clone());
        }
    }
    (cited, given)
}

fn find_handoff_packet(events: &[Event]) -> Option<HandoffPacket> {
    events
        .iter()
        .find(|e| e.kind == HANDOFF_PACKET_EVENT)
        .and_then(|e| serde_json::from_value::<HandoffPacket>(e.payload.clone()).ok())
}

fn quote_key(q: &QuoteRef) -> QuoteKey {
    (q.source_id.clone(), q.path.clone(), q.start_line, q.end_line, q.quote_sha256.clone())
}

fn combine_premises(
    packet_premises: Vec<CitedPremiseSpec>,
    explicit_premises: &[CitedPremiseSpec],
) -> Vec<(CitedPremiseSpec, bool)> {
    let mut out = Vec::new();
    let mut seen_quotes: BTreeSet<QuoteKey> = BTreeSet::new();
    let mut seen_unquoted: BTreeSet<(String, String)> = BTreeSet::new();
    let mut push_item = |spec: CitedPremiseSpec, from_packet: bool| {
        if let Some(ref q) = spec.quote_ref {
            if seen_quotes.insert(quote_key(q)) {
                out.push((spec, from_packet));
            }
        } else if seen_unquoted.insert((format_premise_summary(&spec), spec.text.clone())) {
            out.push((spec, from_packet));
        }
    };
    for spec in packet_premises { push_item(spec, true); }
    for spec in explicit_premises { push_item(spec.clone(), false); }
    out
}

fn resolve_candidate_quote_text(
    sandbox: &WorkspaceSandbox,
    session_id: &str,
    premise: &CitedPremiseSpec,
    qref: &QuoteRef,
    origin_quote_texts: &BTreeMap<String, String>,
) -> Option<String> {
    if let Some(ex) = premise.excerpt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if quote_sha256(ex) == qref.quote_sha256 {
            return Some(ex.to_string());
        }
    }
    if quote_sha256(&premise.text) == qref.quote_sha256 {
        return Some(premise.text.clone());
    }
    if let Some(orig) = origin_quote_texts.get(&qref.quote_sha256) {
        return Some(orig.clone());
    }
    if let Some(slice) = read_matching_lines_readonly(sandbox, session_id, qref) {
        return Some(slice);
    }
    premise.excerpt.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn read_matching_lines_readonly(sandbox: &WorkspaceSandbox, session_id: &str, qref: &QuoteRef) -> Option<String> {
    if qref.start_line == 0 || qref.end_line < qref.start_line {
        return None;
    }
    let resolved = sandbox.resolve_existing(SandboxRoot::Sources, session_id, &qref.path, false).ok()?;
    if !resolved.metadata.is_file() {
        return None;
    }
    let text = fs::read_to_string(&resolved.canonical_target).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    if qref.end_line > lines.len() {
        return None;
    }
    let slice = lines[qref.start_line - 1..qref.end_line].join("\n");
    (quote_sha256(&slice) == qref.quote_sha256).then_some(slice)
}

fn emit_or_reuse_given(
    ledger: &Ledger,
    session_id: &str,
    premise: &CitedPremiseSpec,
    next_num: &mut u64,
    existing_given: &mut BTreeMap<(String, String), String>,
    given_entry_ids: &mut Vec<String>,
) -> Result<(), (u16, String)> {
    let key = (format_premise_summary(premise), format_premise_details(premise, None, None));
    if let Some(eid) = existing_given.get(&key) {
        push_unique(given_entry_ids, eid.clone());
        return Ok(());
    }
    *next_num += 1;
    let eid = format!("e-{}", *next_num);
    let payload = build_cited_premise_entry_payload(&eid, premise, None, None);
    ledger
        .append_with_hash(session_id, event_kinds::PROOF_ENTRY, 1, &payload)
        .map_err(|e| internal(format!("failed to write inherited Given proof.entry: {e}")))?;
    existing_given.insert(key, eid.clone());
    push_unique(given_entry_ids, eid);
    Ok(())
}

fn make_dropped_quote(premise: &CitedPremiseSpec, qref: &QuoteRef, reason: String) -> DroppedQuote {
    DroppedQuote {
        location: format!("premise:{}", premise.id),
        source_id: qref.source_id.clone(),
        path: qref.path.clone(),
        start_line: qref.start_line,
        end_line: qref.end_line,
        reason,
    }
}

fn extract_child_quote_excerpts(events: &[Event]) -> BTreeMap<u64, String> {
    let mut out = BTreeMap::new();
    for ev in events.iter().filter(|e| e.kind == EVIDENCE_QUOTE_EVENT) {
        let text = ev.payload.get("quote").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| ev.payload.get("excerpt").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()));
        if let Some(t) = text {
            out.insert(ev.seq, clip_quote(t).to_string());
        }
    }
    out
}

fn build_origin_quote_lookup(origin_events: &[Event]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for ev in origin_events {
        if ev.kind == EVIDENCE_QUOTE_EVENT {
            if let (Some(h), Some(q)) = (ev.payload["quote_sha256"].as_str(), ev.payload["quote"].as_str()) {
                map.entry(h.to_string()).or_insert_with(|| q.to_string());
            }
        } else if ev.kind == "investigation.evidence" {
            if let Some(q) = ev.payload["quote"].as_str() {
                map.entry(quote_sha256(q)).or_insert_with(|| q.to_string());
            }
        } else if matches!(
            ev.kind.as_str(),
            "investigation.map" | "investigation.branch" | "investigation.summary" | "idea.chat_citations"
        ) {
            collect_quotes_from_json(&ev.payload, &mut map);
        }
    }
    map
}

fn collect_quotes_from_json(val: &Value, map: &mut BTreeMap<String, String>) {
    match val {
        Value::Object(obj) => {
            if let Some(q) = obj.get("quote").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                map.entry(quote_sha256(q)).or_insert_with(|| q.to_string());
            }
            for v in obj.values() { collect_quotes_from_json(v, map); }
        }
        Value::Array(arr) => {
            for v in arr { collect_quotes_from_json(v, map); }
        }
        _ => {}
    }
}

fn index_ingested_events(events: &[Event]) -> BTreeMap<&str, &Event> {
    events
        .iter()
        .filter(|e| e.kind == "source.ingested")
        .filter_map(|e| e.payload.get("source_id").and_then(Value::as_str).map(|id| (id, e)))
        .collect()
}

fn detect_ocr_and_page(ingested_ev: &Event, start_line: usize, end_line: usize) -> (bool, Option<usize>) {
    let Some(raw_pages) = ingested_ev.payload.get("pdf_pages") else {
        let format_pdf = ingested_ev.payload.get("format").and_then(Value::as_str) == Some("pdf");
        let status_scan = matches!(ingested_ev.payload.get("status").and_then(Value::as_str), Some("scan_only" | "ocr"));
        return (format_pdf && status_scan, None);
    };
    let Ok(pages) = serde_json::from_value::<Vec<PageRecord>>(raw_pages.clone()) else {
        return (false, None);
    };
    let (mut matched_page, mut any_scan) = (None, false);
    for pg in &pages {
        if let (Some(first), Some(last)) = (pg.first_line, pg.last_line) {
            if first <= end_line && last >= start_line {
                matched_page.get_or_insert(pg.page);
                if pg.basis.is_scan() { any_scan = true; }
            }
        }
    }
    (any_scan, matched_page)
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.iter().any(|x| x == &item) {
        list.push(item);
    }
}
