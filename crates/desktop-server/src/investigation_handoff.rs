//! Outgoing Investigate hand-off packet builders and read-only child status projection
//! (package V16, `00-overview.md` §3.1 row 9 & §4, `investigate.md` §9 V16).
//!
//! Zero model calls and zero network calls. Preserves F7's five rules:
//! badges/tiers never leave Investigate; model gists travel only in `model_text` tagged `"(model)"`;
//! parent ledgers are never written when reading child session statuses.

#[path = "investigation_handoff_extract.rs"]
mod extract;
#[path = "investigation_handoff_status.rs"]
mod status;
#[path = "investigation_handoff_tex.rs"]
mod tex;

pub use extract::parse_skeleton_from_event;
pub use status::{
    attach_child_statuses_to_mapview, attach_child_statuses_to_mapview_cached,
    child_handoff_statuses, child_handoff_statuses_cached, sanitize_f12_status_label,
    ChildHandoffStatusView,
};

use self::extract::{
    build_verified_quotes_for_spans, clamp_chars, collect_conventions_summary, collect_model_text,
    collect_relevant_symbols, collect_seed_papers, collect_statement_closure, collect_user_notes,
    context_role_for_kind, extract_spans_text, load_readonly_skeleton, load_source_file_map,
    non_empty_description, non_empty_preview, solve_kind_and_form,
};
use crate::investigation::is_investigation;
use crate::investigation_cited_support::paper_ref_from_key;
use crate::routes_session::{bad, internal, not_found, parse_json_body, ApiResult};
use crate::state::DesktopState;
use export::handoff::{
    ExploreHandoffAsk, ExploreQuestionKind, HandoffAsk, HandoffContextItem, HandoffPacket,
    HandoffRequest, HandoffStatement, SolveHandoffAsk, MAX_ASK_ITEMS, MAX_CONTEXT_ITEMS,
    MAX_CONTEXT_TEXT_CHARS, MAX_PAPERS, MAX_STATEMENT_CHARS, MAX_TITLE_CHARS,
};
use research_tools::map_fold::fold_map;
use research_tools::paper_key::{Mode, NodeRef};
use research_tools::skeleton::{format_candidate_label, SkNodeKind};
use research_tools::solve_model::SolveTarget;
use research_tools::validate_session_id;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Supported Investigate outgoing hand-off button / action kinds (`investigate.md` §9 V16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffActionKind {
    DeriveInSolve,
    HasBeenExtended,
    SearchWiderInExplore,
}

impl HandoffActionKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "derive_solve" | "derive_in_solve" => Some(Self::DeriveInSolve),
            "extend_explore" | "has_been_extended" => Some(Self::HasBeenExtended),
            "prior_work_explore" | "search_wider_in_explore" | "search_wider" => {
                Some(Self::SearchWiderInExplore)
            }
            _ => None,
        }
    }

    pub fn action_key(self) -> &'static str {
        match self {
            Self::DeriveInSolve => "derive_solve",
            Self::HasBeenExtended => "extend_explore",
            Self::SearchWiderInExplore => "prior_work_explore",
        }
    }
}

/// `POST /api/sessions/{id}/investigation/handoff-packet`: build a verified [`HandoffRequest`]
/// from an Investigate node with zero model calls and zero network calls.
pub fn handle_build_handoff_packet(state: &DesktopState, session_id: &str, body: &[u8]) -> ApiResult {
    validate_session_id(session_id).map_err(|e| bad(e.to_string()))?;
    if !state.session_exists(session_id).map_err(internal)? {
        return Err(not_found(format!("session `{session_id}` not found")));
    }
    let val = parse_json_body(body)?;
    let Some(obj) = val.as_object() else {
        return Err(bad("Handoff packet request body must be a JSON object."));
    };
    let action_raw = obj
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("Provide `action` (`derive_solve`, `extend_explore`, or `prior_work_explore`)."))?;
    let action = HandoffActionKind::parse(action_raw)
        .ok_or_else(|| bad(format!("Unknown handoff action `{action_raw}`.")))?;
    if action != HandoffActionKind::DeriveInSolve && !crate::session_mode::is_mode_built(Mode::Explore) {
        return Err(bad("Explore mode is not built yet."));
    }
    let tag = obj
        .get("tag")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("Provide a non-empty `tag` for the target node."))?;

    let req = build_investigation_handoff_request(state, session_id, action, tag)?;
    let payload = serde_json::to_value(&req).map_err(|e| internal(e.to_string()))?;
    Ok((200, payload))
}

pub fn build_derive_in_solve_request(
    state: &DesktopState,
    session_id: &str,
    tag: &str,
) -> Result<HandoffRequest, (u16, String)> {
    build_investigation_handoff_request(state, session_id, HandoffActionKind::DeriveInSolve, tag)
}

pub fn build_extend_explore_request(
    state: &DesktopState,
    session_id: &str,
    tag: &str,
) -> Result<HandoffRequest, (u16, String)> {
    build_investigation_handoff_request(state, session_id, HandoffActionKind::HasBeenExtended, tag)
}

pub fn build_search_wider_explore_request(
    state: &DesktopState,
    session_id: &str,
    tag: &str,
) -> Result<HandoffRequest, (u16, String)> {
    build_investigation_handoff_request(state, session_id, HandoffActionKind::SearchWiderInExplore, tag)
}

/// Deterministically construct a verified `HandoffRequest` for a skeleton node `tag`.
pub fn build_investigation_handoff_request(
    state: &DesktopState,
    session_id: &str,
    action: HandoffActionKind,
    tag: &str,
) -> Result<HandoffRequest, (u16, String)> {
    validate_session_id(session_id).map_err(|e| bad(e.to_string()))?;
    let tag = tag.trim();
    if tag.is_empty() {
        return Err(bad("Target node `tag` must not be empty."));
    }
    let ledger = state.open_ledger().map_err(|e| internal(e.to_string()))?;
    let events = ledger.read_session(session_id).map_err(|e| internal(e.to_string()))?;
    if !is_investigation(&events) {
        return Err(bad("Open an Investigation session before creating a hand-off packet."));
    }
    let rec = load_readonly_skeleton(state, &ledger, session_id, &events)?
        .ok_or_else(|| bad("Pin a paper and build its skeleton before creating a hand-off packet."))?;
    let node = rec
        .skeleton
        .nodes
        .iter()
        .find(|n| n.tag.as_deref() == Some(tag))
        .ok_or_else(|| not_found(format!("skeleton node `{tag}` not found")))?;

    let receipt = events
        .iter()
        .rfind(|e| {
            e.kind == "source.ingested"
                && e.payload["source_id"].as_str() == Some(&rec.skeleton.source_id)
                && e.seq == rec.skeleton.source_seq
        })
        .or_else(|| {
            events.iter().rfind(|e| {
                e.kind == "source.ingested" && e.payload["source_id"].as_str() == Some(&rec.skeleton.source_id)
            })
        })
        .ok_or_else(|| not_found(format!("source `{}` not ingested in `{session_id}`", rec.skeleton.source_id)))?;

    let env = state.research_env_for_session(session_id).map_err(internal)?;
    let sandbox = env.sandbox();
    let files = load_source_file_map(&sandbox, session_id, receipt, &rec.skeleton).map_err(internal)?;
    let mut quote_texts = BTreeMap::new();

    let raw_stmt = extract_spans_text(&files, &node.spans).map_err(internal)?;
    // Equations: drop `\label`, alignment `&` and the eqnarray wrapper; the span often starts inside the
    // environment, so the generic wrapper strip below cannot clean it (audit F21). Macros stay verbatim here.
    let eq_math = (node.kind == SkNodeKind::Equation)
        .then(|| tex::clean_display_math(&raw_stmt))
        .filter(|m| !m.is_empty());
    let clean_stmt = match &eq_math {
        Some(math) => format!("$$\n{math}\n$$"),
        None => strip_outer_tex_env_wrappers(&raw_stmt),
    };
    let stmt_text = clamp_chars(clean_stmt.trim(), MAX_STATEMENT_CHARS);
    let stmt_quotes = build_verified_quotes_for_spans(
        &sandbox, session_id, &events, &rec.skeleton.source_id, &node.spans, &files, &mut quote_texts,
    );

    let origin_paper = paper_ref_from_key(rec.skeleton.paper_key.clone(), rec.skeleton.version.clone());
    let closure_tags = collect_statement_closure(&rec.skeleton, node);
    let mut context = Vec::new();
    for ctx_tag in &closure_tags {
        if context.len() >= MAX_CONTEXT_ITEMS {
            break;
        }
        let Some(ctx_node) = rec.skeleton.nodes.iter().find(|n| n.tag.as_deref() == Some(ctx_tag.as_str())) else {
            continue;
        };
        let Ok(raw_ctx) = extract_spans_text(&files, &ctx_node.spans) else { continue; };
        let clean_ctx = strip_outer_tex_env_wrappers(&raw_ctx);
        let ctx_text = clamp_chars(clean_ctx.trim(), MAX_CONTEXT_TEXT_CHARS);
        let ctx_quotes = build_verified_quotes_for_spans(
            &sandbox, session_id, &events, &rec.skeleton.source_id, &ctx_node.spans, &files, &mut quote_texts,
        );
        context.push(HandoffContextItem {
            role: context_role_for_kind(ctx_node.kind),
            from: NodeRef {
                session: session_id.to_string(),
                mode: Mode::Investigate,
                id: ctx_tag.clone(),
                paper: Some(origin_paper.clone()),
                node_fp: Some(ctx_node.fp.clone()),
            },
            text: ctx_text,
            quotes: ctx_quotes,
        });
    }

    let seed_papers = collect_seed_papers(state, &rec.skeleton, node, &origin_paper)?;
    let mut papers = Vec::with_capacity(1 + seed_papers.len());
    papers.push(origin_paper.clone());
    for seed in &seed_papers {
        if papers.len() >= MAX_PAPERS {
            break;
        }
        papers.push(seed.clone());
    }

    let folded = fold_map(&rec.skeleton, &events, false);
    let model_text = collect_model_text(&folded, tag, &closure_tags);
    let user_notes = collect_user_notes(&folded, tag, &closure_tags);
    let conventions = collect_conventions_summary(state, session_id, &events);
    let node_label = format_candidate_label(node);

    let (target_mode, title, ask) = match action {
        HandoffActionKind::DeriveInSolve => {
            let (task_kind, form) = solve_kind_and_form(node.kind);
            let table_symbols = collect_relevant_symbols(&rec.skeleton, node, &closure_tags, &stmt_text, &context);
            // Solve gets the paper's macros expanded and a task sentence; statement.text stays the
            // source-quoted equation (audit F21). Symbols are the equation's own free symbols first.
            let expanded = eq_math.as_deref().map(|m| tex::expand_paper_macros(m, &rec.skeleton.macros));
            let free = expanded.as_deref().map(tex::equation_free_symbols).unwrap_or_default();
            // Macros the equation path expanded away (e.g. `\def\f{\frac}`) are no longer in the
            // statement, so they are not symbols. An unexpanded theorem keeps `\Lap{G}` as `Lap`.
            let table_symbols: Vec<_> = if expanded.is_some() {
                let is_macro = |n: &str| rec.skeleton.macros.iter().any(|m| m.name == n.trim());
                table_symbols.into_iter().filter(|s| !is_macro(&s.name)).collect()
            } else {
                table_symbols
            };
            let symbols = tex::merge_symbols(free, table_symbols, MAX_ASK_ITEMS);
            // The task sentence also seeds the Solve statement (`solve_statement`): Solve's preview and
            // solver have no paper macros, and the quoted `statement.text` carries no task verb.
            let task_text = expanded
                .map(|m| format!("Derive the following equation from the paper ({node_label}):\n$$\n{m}\n$$"))
                .filter(|d| d.chars().count() <= MAX_STATEMENT_CHARS);
            let desc = task_text.clone().unwrap_or_else(|| non_empty_description(&node_label, &stmt_text));
            let title = clamp_chars(&format!("Derive in Solve — {node_label}"), MAX_TITLE_CHARS);
            let ask = HandoffAsk::Solve(SolveHandoffAsk {
                task_kind,
                target: SolveTarget { description: desc, form, order: None, digits: None },
                symbols,
                suggested_done: Vec::new(),
                check_first: Vec::new(),
                risks: Vec::new(),
                stop_if: Vec::new(),
                solve_statement: task_text,
            });
            (Mode::Solve, title, ask)
        }
        HandoffActionKind::HasBeenExtended => {
            let title = clamp_chars(&format!("Has this been extended? — {node_label}"), MAX_TITLE_CHARS);
            let idea_text = clamp_chars(
                &format!("Has this result been extended or generalized? {}: {}", node_label, non_empty_preview(&stmt_text, &node_label)),
                MAX_STATEMENT_CHARS,
            );
            let ask = HandoffAsk::Explore(ExploreHandoffAsk {
                idea_text,
                question_kind: ExploreQuestionKind::Extended,
                origin_paper: Some(origin_paper.clone()),
                seed_papers,
                focus_claims: vec![node_label],
            });
            (Mode::Explore, title, ask)
        }
        HandoffActionKind::SearchWiderInExplore => {
            let title = clamp_chars(&format!("Search wider in Explore — {node_label}"), MAX_TITLE_CHARS);
            let idea_text = clamp_chars(
                &format!("Is this result earlier? Search wider in literature for {}: {}", node_label, non_empty_preview(&stmt_text, &node_label)),
                MAX_STATEMENT_CHARS,
            );
            let ask = HandoffAsk::Explore(ExploreHandoffAsk {
                idea_text,
                question_kind: ExploreQuestionKind::PriorWork,
                origin_paper: Some(origin_paper.clone()),
                seed_papers,
                focus_claims: vec![node_label],
            });
            (Mode::Explore, title, ask)
        }
    };

    let packet = HandoffPacket {
        from: NodeRef {
            session: session_id.to_string(),
            mode: Mode::Investigate,
            id: tag.to_string(),
            paper: Some(origin_paper),
            node_fp: Some(node.fp.clone()),
        },
        target_mode,
        title,
        statement: HandoffStatement { text: stmt_text, quotes: stmt_quotes },
        context,
        papers,
        conventions,
        model_text,
        user_notes,
        ask,
    };
    packet.validate().map_err(internal)?;
    Ok(HandoffRequest { packet, quote_texts, extra_source_ids: vec![rec.skeleton.source_id] })
}

const PRESERVED_OUTER_ENVS: &[&str] = &[
    "equation", "equation*", "align", "align*", "gather", "gather*", "alignat", "alignat*",
    "split", "aligned", "gathered", "cases", "dcases", "rcases", "matrix", "pmatrix", "bmatrix",
    "Bmatrix", "vmatrix", "Vmatrix", "smallmatrix", "array", "CD", "flalign", "flalign*",
    "multline", "multline*", "eqnarray", "eqnarray*", "subequations",
    "enumerate", "itemize", "description", "tabular", "tikzpicture",
];

fn is_unescaped_tex_offset(text: &str, idx: usize) -> bool {
    text[..idx].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 0
}

fn find_unescaped(text: &str, pat: &str, mut from: usize) -> Option<usize> {
    while from <= text.len() {
        let rel = text[from..].find(pat)?;
        let idx = from + rel;
        if is_unescaped_tex_offset(text, idx) {
            return Some(idx);
        }
        from = idx + 1;
    }
    None
}

fn find_matching_tex_env_end(text: &str, env: &str, mut pos: usize) -> Option<usize> {
    let open_tag = format!("\\begin{{{env}}}");
    let close_tag = format!("\\end{{{env}}}");
    let mut depth = 1usize;
    while pos < text.len() {
        let next_close = find_unescaped(text, &close_tag, pos)?;
        let next_open = find_unescaped(text, &open_tag, pos);
        if let Some(open_idx) = next_open.filter(|&o| o < next_close) {
            depth += 1;
            pos = open_idx + open_tag.len();
        } else {
            depth -= 1;
            pos = next_close + close_tag.len();
            if depth == 0 {
                return Some(pos);
            }
        }
    }
    None
}

fn strip_leading_opt_and_labels(mut s: &str) -> &str {
    let mut consumed_opt = false;
    loop {
        let trimmed = s.trim_start();
        if let Some(after_cmd) = trimmed.strip_prefix("\\label") {
            if let Some(rest) = after_cmd.trim_start_matches([' ', '\t']).strip_prefix('{') {
                if let Some(end) = rest.find('}').filter(|&i| !rest[..i].contains('{')) {
                    s = &rest[end + 1..];
                    continue;
                }
            }
        }
        if !consumed_opt {
            let inline = s.trim_start_matches([' ', '\t']);
            if let Some(rest) = inline.strip_prefix('[') {
                let bytes = rest.as_bytes();
                let (mut b_depth, mut c_depth, mut i, mut closed) = (1usize, 0usize, 0usize, false);
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\n' && (rest[i + 1..].starts_with('\n') || rest[i + 1..].starts_with("\r\n")) {
                        break;
                    }
                    match bytes[i] {
                        b'{' => c_depth += 1,
                        b'}' => c_depth = c_depth.saturating_sub(1),
                        b'[' if c_depth == 0 => b_depth += 1,
                        b']' if c_depth == 0 => {
                            b_depth -= 1;
                            if b_depth == 0 {
                                s = &rest[i + 1..];
                                consumed_opt = true;
                                closed = true;
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                if closed {
                    continue;
                }
            }
        }
        break;
    }
    loop {
        let trimmed = s.trim_end();
        let Some(pos) = trimmed.rfind("\\label").filter(|&p| is_unescaped_tex_offset(trimmed, p)) else {
            break;
        };
        let after = trimmed[pos + "\\label".len()..].trim_start_matches([' ', '\t']);
        if let Some(rest) = after.strip_prefix('{') {
            if rest.ends_with('}') && rest.find('}') == Some(rest.len() - 1) && !rest[..rest.len() - 1].contains('{') {
                s = &trimmed[..pos];
                continue;
            }
        }
        break;
    }
    s.trim()
}

/// Strip outer non-math LaTeX wrappers (`\begin{theorem}[...]\label{...}...\end{theorem}`)
/// while preserving math environments (`equation`, `align`, etc.) and consecutive blocks.
pub fn strip_outer_tex_env_wrappers(raw: &str) -> String {
    let mut cur = raw.trim();
    let mut stripped = false;
    for _ in 0..6 {
        let Some(rest) = cur.strip_prefix("\\begin{") else { break; };
        let Some(close_brace) = rest.find('}') else { break; };
        let env = &rest[..close_brace];
        if env.is_empty()
            || !env.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'*' | b'-'))
            || PRESERVED_OUTER_ENVS.contains(&env)
        {
            break;
        }
        let open_len = "\\begin{".len() + close_brace + 1;
        let close_tag = format!("\\end{{{env}}}");
        if !cur.ends_with(&close_tag)
            || find_matching_tex_env_end(cur, env, open_len) != Some(cur.len())
        {
            break;
        }
        let inner = &cur[open_len..cur.len() - close_tag.len()];
        cur = strip_leading_opt_and_labels(inner);
        stripped = true;
        if cur.is_empty() {
            break;
        }
    }
    if stripped { cur.to_string() } else { raw.to_string() }
}
