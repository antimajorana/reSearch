//! Explore citations-to-Solve F7 hand-off builder and HTTP handler (Lesson 5).
//!
//! Zero model calls and zero network calls. Enforces Rule 2 (`#[serde(deny_unknown_fields)]`
//! so `tier`/`badge`/`verdict` are rejected with HTTP 400) and delegates child creation + F4
//! quote re-verification directly to [`crate::handoff::handle_create_handoff`].

use super::{
    clip_chars, index_paper_source_ids, index_session_paper_refs, non_empty_clip,
    parse_quote_event, push_model_note, resolve_paper_ref,
};
use crate::handoff::handle_create_handoff;
use crate::idea::latest_statement_seq;
use crate::idea_view;
use crate::routes_session::{bad, internal, ApiResult};
use crate::state::DesktopState;
use export::handoff::{
    ContextRole, HandoffAsk, HandoffContextItem, HandoffPacket, HandoffRequest, HandoffStatement,
    ModelTextEntry, SolveHandoffAsk, MAX_CONTEXT_ITEMS, MAX_CONTEXT_TEXT_CHARS,
    MAX_CONVENTIONS_CHARS, MAX_PAPERS, MAX_STATEMENT_CHARS, MAX_TITLE_CHARS,
};
use ledger::{Event, Ledger};
use research_tools::paper_key::{Mode, NodeRef, PaperRef};
use research_tools::quote_core::{quote_sha256, QuoteRef, EVIDENCE_QUOTE_EVENT};
use research_tools::solve_model::{SolveTarget, TargetForm, TaskKind};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Strict request body for `POST /api/sessions/{id}/idea/citations-to-solve` and
/// `POST /api/sessions/{id}/idea/handoff` (`action: "citations_to_solve"`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CitationsToSolveRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub statement: Option<String>,
    #[serde(default)]
    pub conventions: Option<String>,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    #[serde(default)]
    pub subclaim_ids: Vec<String>,
    #[serde(default)]
    pub citations: Vec<ExploreCitationInput>,
}

/// One structured Explore citation input forwarded into Solve via F7.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExploreCitationInput {
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub start_line: Option<usize>,
    #[serde(default)]
    pub end_line: Option<usize>,
    #[serde(default)]
    pub quote: Option<String>,
    #[serde(default)]
    pub quote_sha256: Option<String>,
    #[serde(default)]
    pub file_sha256: Option<String>,
    #[serde(default)]
    pub paper_key: Option<String>,
    #[serde(default)]
    pub evidence_id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

struct IngestedSourceInfo {
    primary_path: String,
    files: Vec<String>,
    files_sha256: BTreeMap<String, String>,
    file_sha256: String,
}

#[derive(Clone)]
struct OriginQuoteInfo {
    seq: u64,
    id: String,
    qref: QuoteRef,
    quote_text: String,
    paper_key: Option<String>,
    gist: Option<String>,
    subclaim_ids: Vec<String>,
}

#[derive(Default)]
struct HandoffBuilderAcc {
    context: Vec<HandoffContextItem>,
    quote_texts: BTreeMap<String, String>,
    extra_source_ids: BTreeSet<String>,
    papers: Vec<PaperRef>,
    seen_pkeys: BTreeSet<String>,
    model_text: Vec<ModelTextEntry>,
}

impl HandoffBuilderAcc {
    fn register_paper(
        &mut self,
        raw_pk: Option<&str>,
        paper_refs: &BTreeMap<String, PaperRef>,
        paper_sources: &BTreeMap<String, Vec<String>>,
    ) -> Option<PaperRef> {
        let pref = raw_pk.and_then(|pk| resolve_paper_ref(pk, paper_refs))?;
        let canon = pref.key.to_string();
        if self.seen_pkeys.insert(canon.clone()) {
            if let Some(sids) = paper_sources.get(&canon) {
                for sid in sids {
                    self.extra_source_ids.insert(sid.clone());
                }
            }
            if self.papers.len() < MAX_PAPERS {
                self.papers.push(pref.clone());
            }
        }
        Some(pref)
    }

    fn push_origin_quote(
        &mut self,
        session_id: &str,
        origin_ev: &OriginQuoteInfo,
        paper_ref: Option<PaperRef>,
    ) {
        let mut clean_qref = origin_ev.qref.clone();
        clean_qref.evidence_seq = None;
        if !origin_ev.quote_text.is_empty() {
            self.quote_texts
                .entry(clean_qref.quote_sha256.clone())
                .or_insert_with(|| origin_ev.quote_text.clone());
        }
        self.extra_source_ids.insert(clean_qref.source_id.clone());
        if let Some(gist) = origin_ev.gist.as_deref() {
            push_model_note(&mut self.model_text, &format!("Quote gist {}", origin_ev.id), gist);
        }
        self.context.push(HandoffContextItem {
            role: ContextRole::Citation,
            from: NodeRef {
                session: session_id.to_string(),
                mode: Mode::Explore,
                id: origin_ev.id.clone(),
                paper: paper_ref,
                node_fp: None,
            },
            text: clip_chars(&origin_ev.quote_text, MAX_CONTEXT_TEXT_CHARS),
            quotes: vec![clean_qref],
        });
    }
}

/// `POST /api/sessions/{id}/idea/citations-to-solve`: hand off structured Explore citations
/// into a new Solve child session via F7 (`handle_create_handoff`).
pub fn handle_citations_to_solve_op(
    state: &DesktopState,
    ledger: &Ledger,
    session_id: &str,
    body: &[u8],
) -> ApiResult {
    let payload: CitationsToSolveRequest = if body.is_empty() {
        CitationsToSolveRequest::default()
    } else {
        serde_json::from_slice(body)
            .map_err(|e| bad(format!("invalid citations handoff payload: {e}")))?
    };
    let events = ledger.read_session(session_id).map_err(|e| internal(e.to_string()))?;
    let req = build_citations_to_solve_request(session_id, &events, &payload)?;
    let req_bytes = serde_json::to_vec(&req).map_err(|e| internal(e.to_string()))?;
    let (status, mut resp) = handle_create_handoff(state, session_id, &req_bytes)?;
    let updated = ledger.read_session(session_id).map_err(|e| internal(e.to_string()))?;
    if let Some(obj) = resp.as_object_mut() {
        obj.insert("idea".into(), idea_view::view(&updated, false));
    }
    Ok((status, resp))
}

/// Deterministically construct an F7 [`HandoffRequest`] carrying Explore citations into Solve.
pub fn build_citations_to_solve_request(
    session_id: &str,
    events: &[Event],
    req: &CitationsToSolveRequest,
) -> Result<HandoffRequest, (u16, String)> {
    let sources = index_ingested_sources(events);
    let (ordered_quotes, quotes_by_id) = index_origin_quotes(events);
    let paper_refs = index_session_paper_refs(events);
    let paper_sources = index_paper_source_ids(events);

    let mut acc = HandoffBuilderAcc::default();
    let mut seen_evidence_ids: BTreeSet<String> = BTreeSet::new();

    // (a) Explicit structured citation inputs (honoring caller overrides so F4 catches tampering).
    for (idx, cite) in req.citations.iter().enumerate() {
        if acc.context.len() >= MAX_CONTEXT_ITEMS {
            break;
        }
        let evidence_id = trimmed_opt(cite.evidence_id.as_deref());
        let origin_ev = evidence_id.and_then(|id| quotes_by_id.get(id));
        if let Some(eid) = evidence_id {
            seen_evidence_ids.insert(eid.to_string());
        }
        let paper_key_str = trimmed_opt(cite.paper_key.as_deref())
            .or_else(|| origin_ev.and_then(|o| o.paper_key.as_deref()));
        let paper_ref = acc.register_paper(paper_key_str, &paper_refs, &paper_sources);

        let source_id = resolve_citation_source_id(
            cite,
            origin_ev,
            &sources,
            paper_ref.as_ref().map(|p| p.key.as_str()),
            &paper_sources,
        )
        .ok_or_else(|| bad(format!("citations[{idx}] requires `source_id`, `path`, or a known `evidence_id`")))?;

        let path = resolve_citation_path(&source_id, cite.path.as_deref(), origin_ev, &sources);
        let start_line = cite.start_line.or_else(|| origin_ev.map(|o| o.qref.start_line)).unwrap_or(0);
        let end_line = cite.end_line.or_else(|| origin_ev.map(|o| o.qref.end_line)).unwrap_or(start_line);

        let file_sha256 = trimmed_opt(cite.file_sha256.as_deref())
            .map(str::to_string)
            .or_else(|| {
                origin_ev
                    .filter(|o| o.qref.source_id == source_id && o.qref.path == path)
                    .map(|o| o.qref.file_sha256.clone())
            })
            .or_else(|| {
                sources.get(&source_id).map(|s| {
                    s.files_sha256.get(&path).cloned().unwrap_or_else(|| s.file_sha256.clone())
                })
            })
            .unwrap_or_default();

        let caller_quote = trimmed_opt(cite.quote.as_deref());
        let effective_quote = caller_quote.or_else(|| origin_ev.map(|o| o.quote_text.as_str())).unwrap_or("");
        let q_sha = trimmed_opt(cite.quote_sha256.as_deref())
            .map(str::to_string)
            .or_else(|| caller_quote.map(quote_sha256))
            .or_else(|| origin_ev.map(|o| o.qref.quote_sha256.clone()))
            .unwrap_or_default();

        if !effective_quote.is_empty() && !q_sha.is_empty() {
            if caller_quote.is_some() {
                acc.quote_texts.insert(q_sha.clone(), effective_quote.to_string());
            } else {
                acc.quote_texts.entry(q_sha.clone()).or_insert_with(|| effective_quote.to_string());
            }
        }
        acc.extra_source_ids.insert(source_id.clone());

        let label = trimmed_opt(cite.label.as_deref());
        let from_id = evidence_id
            .map(str::to_string)
            .or_else(|| label.map(|l| clip_chars(l, 120)))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("cite-{}", idx + 1));
        let item_text = if !effective_quote.is_empty() {
            clip_chars(effective_quote, MAX_CONTEXT_TEXT_CHARS)
        } else if let Some(lbl) = label {
            clip_chars(lbl, MAX_CONTEXT_TEXT_CHARS)
        } else {
            format!("{path}:L{start_line}-{end_line}")
        };
        if let Some(gist) = origin_ev.and_then(|o| o.gist.as_deref()) {
            push_model_note(&mut acc.model_text, &format!("Quote gist {from_id}"), gist);
        }

        let qref = QuoteRef {
            source_id, path, start_line, end_line, file_sha256, quote_sha256: q_sha, evidence_seq: None,
        };
        acc.context.push(HandoffContextItem {
            role: ContextRole::Citation,
            from: NodeRef {
                session: session_id.to_string(),
                mode: Mode::Explore,
                id: from_id,
                paper: paper_ref,
                node_fp: None,
            },
            text: item_text,
            quotes: vec![qref],
        });
    }

    // (b) Explicit `evidence_ids` (deduped against `req.citations`).
    for raw_id in &req.evidence_ids {
        if acc.context.len() >= MAX_CONTEXT_ITEMS {
            break;
        }
        let eid = raw_id.trim();
        if eid.is_empty() || !seen_evidence_ids.insert(eid.to_string()) {
            continue;
        }
        let Some(origin_ev) = quotes_by_id.get(eid) else { continue; };
        let paper_ref = acc.register_paper(origin_ev.paper_key.as_deref(), &paper_refs, &paper_sources);
        acc.push_origin_quote(session_id, origin_ev, paper_ref);
    }

    // (c) Fallback when both `citations` and `evidence_ids` are empty: active Explore quotes.
    if req.citations.is_empty() && req.evidence_ids.is_empty() {
        let stmt_seq = latest_statement_seq(events);
        let sc_filter: BTreeSet<&str> = req.subclaim_ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        let after_stmt: Vec<&OriginQuoteInfo> = ordered_quotes.iter().filter(|o| o.seq > stmt_seq).collect();
        let pool: Vec<&OriginQuoteInfo> = if after_stmt.is_empty() { ordered_quotes.iter().collect() } else { after_stmt };
        for origin_ev in pool {
            if acc.context.len() >= MAX_CONTEXT_ITEMS {
                break;
            }
            if !sc_filter.is_empty() && !origin_ev.subclaim_ids.iter().any(|sc| sc_filter.contains(sc.as_str())) {
                continue;
            }
            let paper_ref = acc.register_paper(origin_ev.paper_key.as_deref(), &paper_refs, &paper_sources);
            acc.push_origin_quote(session_id, origin_ev, paper_ref);
        }
    }

    if acc.context.is_empty() {
        return Err(bad("No citations available to send to Solve."));
    }

    let latest_idea = events
        .iter()
        .rev()
        .find(|e| e.kind == "idea.stated")
        .and_then(|e| e.payload.get("text").and_then(Value::as_str))
        .and_then(|s| trimmed_opt(Some(s)));
    let statement_raw = trimmed_opt(req.statement.as_deref())
        .or(latest_idea)
        .unwrap_or("Solve using citations from Explore");
    let statement_text = clip_chars(statement_raw, MAX_STATEMENT_CHARS);
    let title_raw = trimmed_opt(req.title.as_deref()).unwrap_or("Solve from Explore citations");
    let title = non_empty_clip(title_raw, MAX_TITLE_CHARS, "Solve from Explore citations");
    let conventions = clip_chars(req.conventions.as_deref().unwrap_or(""), MAX_CONVENTIONS_CHARS);
    let statement_preview = non_empty_clip(&statement_text, 400, &title);

    let packet = HandoffPacket {
        from: NodeRef {
            session: session_id.to_string(),
            mode: Mode::Explore,
            id: "citations".to_string(),
            paper: acc.papers.first().cloned(),
            node_fp: None,
        },
        target_mode: Mode::Solve,
        title,
        statement: HandoffStatement { text: statement_text, quotes: Vec::new() },
        context: acc.context,
        papers: acc.papers,
        conventions,
        model_text: acc.model_text,
        user_notes: Vec::new(),
        ask: HandoffAsk::Solve(SolveHandoffAsk {
            task_kind: TaskKind::Calculate,
            target: SolveTarget {
                description: statement_preview,
                form: TargetForm::ClosedForm,
                order: None,
                digits: None,
            },
            symbols: Vec::new(),
            suggested_done: Vec::new(),
            check_first: Vec::new(),
            risks: Vec::new(),
            stop_if: Vec::new(),
        }),
    };
    packet.validate().map_err(bad)?;

    Ok(HandoffRequest {
        packet,
        quote_texts: acc.quote_texts,
        extra_source_ids: acc.extra_source_ids.into_iter().collect(),
    })
}

fn index_ingested_sources(events: &[Event]) -> BTreeMap<String, IngestedSourceInfo> {
    let mut out = BTreeMap::new();
    for ev in events.iter().filter(|e| e.kind == "source.ingested") {
        let Some(sid) = trimmed_opt(ev.payload.get("source_id").and_then(Value::as_str)) else { continue; };
        let files: Vec<String> = ev
            .payload.get("files").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
            .collect();
        let primary_path = trimmed_opt(ev.payload.get("primary_path").and_then(Value::as_str))
            .map(str::to_string).or_else(|| files.first().cloned()).unwrap_or_default();
        let files_sha256: BTreeMap<String, String> = ev
            .payload.get("files_sha256").and_then(Value::as_object)
            .map(|obj| obj.iter().filter_map(|(k, v)| v.as_str().map(|h| (k.clone(), h.trim().to_string()))).collect())
            .unwrap_or_default();
        let file_sha256 = trimmed_opt(ev.payload.get("file_sha256").and_then(Value::as_str)).unwrap_or("").to_string();
        out.insert(sid.to_string(), IngestedSourceInfo { primary_path, files, files_sha256, file_sha256 });
    }
    out
}

fn index_origin_quotes(events: &[Event]) -> (Vec<OriginQuoteInfo>, BTreeMap<String, OriginQuoteInfo>) {
    let mut ordered = Vec::new();
    let mut by_id = BTreeMap::new();
    for ev in events.iter().filter(|e| e.kind == EVIDENCE_QUOTE_EVENT) {
        let Some((qref, quote_text)) = parse_quote_event(ev) else { continue; };
        let id = format!("xe-{}", ev.seq);
        let subclaim_ids: Vec<String> = ev
            .payload.get("subclaim_ids").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
            .collect();
        let info = OriginQuoteInfo {
            seq: ev.seq,
            id: id.clone(),
            qref,
            quote_text,
            paper_key: trimmed_opt(ev.payload.get("paper_key").and_then(Value::as_str)).map(str::to_string),
            gist: trimmed_opt(ev.payload.get("gist").and_then(Value::as_str)).map(str::to_string),
            subclaim_ids,
        };
        by_id.insert(id, info.clone());
        ordered.push(info);
    }
    (ordered, by_id)
}

fn resolve_citation_source_id(
    cite: &ExploreCitationInput,
    origin_ev: Option<&OriginQuoteInfo>,
    sources: &BTreeMap<String, IngestedSourceInfo>,
    canonical_paper_key: Option<&str>,
    paper_sources: &BTreeMap<String, Vec<String>>,
) -> Option<String> {
    if let Some(sid) = trimmed_opt(cite.source_id.as_deref()) {
        return Some(sid.to_string());
    }
    if let Some(o) = origin_ev {
        return Some(o.qref.source_id.clone());
    }
    if let Some(path) = trimmed_opt(cite.path.as_deref()) {
        if let Some((prefix, _)) = path.split_once('/') {
            if !prefix.is_empty() && sources.contains_key(prefix) {
                return Some(prefix.to_string());
            }
        }
    }
    if let Some(pk) = canonical_paper_key {
        if let Some(sid) = paper_sources.get(pk).and_then(|v| v.first()) {
            return Some(sid.clone());
        }
    }
    trimmed_opt(cite.path.as_deref())
        .and_then(|p| p.split_once('/'))
        .map(|(prefix, _)| prefix)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn resolve_citation_path(
    source_id: &str,
    requested_path: Option<&str>,
    origin_ev: Option<&OriginQuoteInfo>,
    sources: &BTreeMap<String, IngestedSourceInfo>,
) -> String {
    if let Some(raw) = trimmed_opt(requested_path) {
        let prefix = format!("{source_id}/");
        if raw.starts_with(&prefix) {
            return raw.to_string();
        }
        let prefixed = format!("{source_id}/{raw}");
        if let Some(info) = sources.get(source_id) {
            if info.primary_path == prefixed || info.files.iter().any(|f| f == &prefixed) || info.files_sha256.contains_key(&prefixed) {
                return prefixed;
            }
        }
        return if !raw.contains('/') { prefixed } else { raw.to_string() };
    }
    if let Some(o) = origin_ev {
        return o.qref.path.clone();
    }
    sources
        .get(source_id)
        .filter(|i| !i.primary_path.is_empty())
        .map(|i| i.primary_path.clone())
        .unwrap_or_else(|| format!("{source_id}/source"))
}

fn trimmed_opt(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}
