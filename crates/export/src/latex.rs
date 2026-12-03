//! Deterministic publication LaTeX (`.tex`) and BibTeX (`.bib`) export (F15).

use ledger::{Event, Ledger};
use research_tools::paper_key::Mode;
use research_tools::solve_state::SolveState;
use research_tools::solve_status::badge_for_step;
use research_tools::{sandbox::sanitize_rel_components, SandboxRoot, WorkspaceSandbox};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub(crate) struct ProofItem {
    pub entry_id: String,
    pub seq: u64,
    pub entry_type: String,
    pub status: String,
    pub superseded_by: Option<String>,
    pub summary: String,
    pub details: String,
    pub latex: Option<String>,
    pub depends_on: Vec<String>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ReplayWorker {
    LegacyLeg(u64),
    Recorded { instance: String, epoch: u64 },
}

pub(crate) struct SympyCall {
    pub seq: u64,
    pub result_seq: u64,
    pub call_id: String,
    pub code: String,
    pub output: String,
    pub result: Value,
    pub worker: ReplayWorker,
    pub worker_environment: Value,
    pub execution_order: u64,
}

pub(crate) struct SessionExportData {
    pub session: String,
    pub head_hash: String,
    pub prompt: String,
    pub answers: Vec<(String, String, bool)>,
    pub model: String,
    pub policy_version: String,
    pub entries: Vec<ProofItem>,
    pub sympy_calls: Vec<SympyCall>,
    pub workspace_files: Vec<Value>,
    pub bibtex: String,
    /// Mode write-up Markdown for Explore and Investigate sessions (empty otherwise).
    pub summary: String,
    pub events: Vec<Event>,
}

/// Scope and verdict travel together so a passage review cannot read as an endorsement of a whole answer.
pub(crate) fn recorded_reviews(events: &[Event]) -> impl Iterator<Item = (String, Vec<String>)> + '_ {
    events.iter().filter_map(|e| {
        let p = &e.payload;
        let mut lines = Vec::new();
        let target = match e.kind.as_str() {
            "claim.review" => {
                lines.push(p["claim"].as_str()?.to_string());
                let occurrence = p["occurrence"].as_u64().unwrap_or(0);
                let label = format!("Selected claim from answer event {}", p["answer_seq"].as_u64()?);
                if occurrence == 0 { label } else { format!("{label} (occurrence {})", occurrence.saturating_add(1)) }
            }
            "proof.verification" if p["kind"] == "step" && p["on_demand"] == true =>
                format!("Proof step {}", p["target_entry_id"].as_str()?),
            "proof.verification" if p["kind"] == "full" => {
                let target = p["target_entry_id"].as_str()?;
                if let Some(hash) = p["answer_sha256"].as_str() {
                    lines.push(format!("Reviewed answer SHA-256: {hash}"));
                    format!("Full-solution review targeting {target}")
                } else {
                    format!("Full proof review targeting {target}")
                }
            }
            _ => return None,
        };
        let verdict = research_tools::effective_verification_verdict(p)?;
        let model = p["model"].as_str().unwrap_or("verifier");
        lines.push(p["summary"].as_str().unwrap_or_default().to_string());
        if let Some(example) = p["counterexample"].as_str().filter(|s| !s.trim().is_empty()) {
            lines.push(format!("Counterexample: {example}"));
        }
        for issue in p["issues"].as_array().into_iter().flatten() {
            if let Some(message) = issue["message"].as_str() {
                lines.push(format!("{}: {message}", issue["severity"].as_str().unwrap_or("Issue")));
            }
        }
        Some((format!("{target} — {verdict} ({model}, review event {})", e.seq), lines))
    })
}

#[derive(Serialize)]
pub(crate) struct SourceRevision<'a> {
    event_seq: u64,
    source_id: &'a str,
    original_sha256: Option<&'a str>,
    pub recorded_sha256: Option<&'a str>,
}

pub(crate) fn recorded_sources(events: &[Event]) -> Result<BTreeMap<String, Vec<SourceRevision<'_>>>, String> {
    let mut by_path: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for event in events.iter().filter(|e| e.kind == "source.ingested") {
        let payload = &event.payload;
        let paths = payload["files"]
            .as_array()
            .into_iter()
            .flatten()
            .chain([&payload["primary_path"], &payload["assembled_path"]]);
        let mut seen = BTreeSet::new();
        for path in paths.filter_map(Value::as_str) {
            let (parts, normalized) = sanitize_rel_components(path, false)
                .map_err(|e| format!("invalid source path at ledger event {}: {e}", event.seq))?;
            let source_id = payload["source_id"].as_str().unwrap_or_default();
            if parts.len() < 2 || parts[0] != source_id {
                return Err(format!("source path `{path}` does not belong to its recorded source"));
            }
            if seen.insert(normalized.clone()) {
                by_path.entry(normalized).or_default().push(SourceRevision {
                    event_seq: event.seq,
                    source_id,
                    original_sha256: payload["raw_blob"].as_str(),
                    recorded_sha256: payload["files_sha256"][path].as_str(),
                });
            }
        }
    }
    Ok(by_path)
}

pub(crate) fn load_session_export_data(data_dir: &Path, session: &str) -> Result<SessionExportData, String> {
    let ledger = crate::open_ledger_readonly(data_dir)?;
    let (report, events) = ledger
        .read_verified_session(session)
        .map_err(|e| format!("cannot export unverified session `{session}`: {e}"))?;
    let start = events
        .iter()
        .find(|e| e.kind == "session.start")
        .map(|e| &e.payload);
    // F10: a Solve session's problem is its setup statement (its turns start with a fixed
    // kick prompt), and CLI routes record the model under other keys than `model`.
    let setup = events.iter().rev().find(|e| e.kind == "solve.setup").map(|e| &e.payload);
    let str_at = |v: &Value, ptr: &str| {
        v.pointer(ptr).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string)
    };
    let first = |kind: &str, ptr: &str| events.iter().filter(|e| e.kind == kind).find_map(|e| str_at(&e.payload, ptr));
    // N4/N5: Explore and Investigate exports take their statement and body from the mode's
    // events and deterministic write-up, like `re-search writeup`.
    let summary = crate::export_summary::mode_summary(data_dir, &ledger, session, &events);
    let prompt = summary.as_ref().and_then(|s| s.statement.clone())
        .or_else(|| setup.and_then(|p| str_at(p, "/statement")))
        .or_else(|| start.and_then(|p| str_at(p, "/prompt")))
        .unwrap_or_else(|| "(no prompt recorded)".to_string());
    let model = first("session.start", "/model")
        .or_else(|| first("session.start", "/model_requested"))
        .or_else(|| first("cli.init", "/model"))
        .or_else(|| setup.and_then(|p| str_at(p, "/roles/solver/model")))
        .or_else(|| first("idea.exchange", "/model"))
        .unwrap_or_else(|| "unknown".to_string());
    let policy_version = first("session.start", "/policy_version")
        .or_else(|| first("policy.decision", "/policy_version"))
        .unwrap_or_else(|| "unknown".to_string());

    let entries = collect_proof_items(&events);
    let mut answers = completed_answers(&events);
    if setup.is_some() || summary.as_ref().is_some_and(|s| s.mode == Mode::Investigate) {
        // Solve legs and Investigate tasks start with fixed internal prompts, not user
        // questions. Explore chat turns record the user's real question, so they keep it.
        answers.iter_mut().for_each(|a| a.0.clear());
    }
    let sympy_calls = collect_sympy_calls(&ledger, &events);
    let workspace_files = collect_workspace_files(&ledger, &events);
    let mut bibtex = collect_bibtex(data_dir, &ledger, session, &events)?;
    let summary = summary.map(|s| {
        if bibtex.trim().is_empty() {
            bibtex = s.bibtex;
        }
        s.markdown
    });

    Ok(SessionExportData {
        session: session.to_string(),
        head_hash: report.head_hash,
        prompt,
        answers,
        model,
        policy_version,
        entries,
        sympy_calls,
        workspace_files,
        bibtex,
        summary: summary.unwrap_or_default(),
        events,
    })
}

fn completed_answers(events: &[Event]) -> Vec<(String, String, bool)> {
    let mut answers = Vec::new();
    let mut prompt = "";
    let mut blocks = Vec::new();
    let mut result = "";
    let mut grouped = false;
    for event in events {
        let payload = &event.payload;
        match event.kind.as_str() {
            "session.start" | "session.resume" => {
                prompt = payload["prompt"].as_str().unwrap_or_default();
                blocks.clear();
                result = "";
                grouped = false;
            }
            "model.response" | "autonomous.feedback" => {
                blocks.clear();
                grouped = event.kind == "model.response";
            }
            "model.text" => {
                if !grouped { blocks.clear(); }
                if let Some(text) = payload["text"].as_str() { blocks.push(text); }
            }
            "cli.result" => result = payload["result"].as_str().unwrap_or_default(),
            "session.end" => {
                let mut text = blocks.join("\n");
                if text.is_empty() { text = result.to_owned(); }
                if !text.trim().is_empty() && payload["outcome"] != "refusal" {
                    answers.push((prompt.to_owned(), text, payload["outcome"] == "completed_unverified"));
                }
                blocks.clear();
                result = "";
            }
            "session.abort" => { blocks.clear(); result = ""; }
            _ => {}
        }
    }
    answers
}

pub(crate) fn collect_proof_items(events: &[Event]) -> Vec<ProofItem> {
    let mut map: BTreeMap<String, ProofItem> = BTreeMap::new();
    let mut order = Vec::new();
    for ev in events {
        match ev.kind.as_str() {
            "proof.entry" => {
                let Some(id) = ev.payload.get("entry_id").and_then(Value::as_str) else {
                    continue;
                };
                if !map.contains_key(id) {
                    order.push(id.to_string());
                }
                let deps = ev
                    .payload
                    .get("depends_on")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                map.insert(
                    id.to_string(),
                    ProofItem {
                        entry_id: id.to_string(),
                        seq: ev.seq,
                        entry_type: ev
                            .payload
                            .get("entry_type")
                            .and_then(Value::as_str)
                            .unwrap_or("derivation")
                            .to_string(),
                        status: "pending".to_string(),
                        superseded_by: None,
                        summary: ev
                            .payload
                            .get("summary")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        details: ev
                            .payload
                            .get("details")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        latex: ev.payload.get("latex").and_then(Value::as_str).map(str::to_string),
                        depends_on: deps,
                    },
                );
            }
            "proof.supersede" => {
                if let Some(id) = ev.payload.get("entry_id").and_then(Value::as_str) {
                    if let Some(item) = map.get_mut(id) {
                        item.status = "superseded".into();
                        item.superseded_by = ev.payload["replaced_by"].as_str().map(str::to_string);
                    }
                }
            }
            "proof.verification" => {
                if let Some(id) = ev.payload.get("target_entry_id").and_then(Value::as_str) {
                    if let Some(item) = map.get_mut(id) {
                        if item.status != "superseded" {
                            item.status = research_tools::effective_verification_verdict(&ev.payload)
                                .unwrap_or("pending")
                                .to_string();
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // N1: a Solve step's status is its badge from the folded Solve state (the source the
    // write-up uses), since host checks (`solve.check`) never emit `proof.verification`.
    if research_tools::tool_profile::session_mode_from_events(events) == Mode::Solve {
        let state = SolveState::from_events(events);
        for item in map.values_mut().filter(|item| item.status != "superseded") {
            if let Some(badge) = badge_for_step(&state, &item.entry_id) {
                item.status = badge.label;
            }
        }
    }
    order.into_iter().filter_map(|id| map.remove(&id)).collect()
}

fn resolve_slot(ledger: &Ledger, slot: Option<&Value>) -> String {
    let Some(obj) = slot.and_then(Value::as_object) else {
        return String::new();
    };
    if let Some(s) = obj.get("inline").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(h) = obj.get("blob").and_then(Value::as_str) {
        if let Ok(bytes) = ledger.get_blob(h) {
            return String::from_utf8_lossy(&bytes).into_owned();
        }
    }
    String::new()
}

fn collect_sympy_calls(ledger: &Ledger, events: &[Event]) -> Vec<SympyCall> {
    let mut pending = BTreeMap::new();
    let mut leg_seq = 0;
    let mut calls = Vec::new();
    for ev in events {
        if matches!(ev.kind.as_str(), "session.start" | "session.resume") {
            leg_seq = ev.seq;
        }
        let Some(call_id) = ev.payload.get("call_id").and_then(Value::as_str) else {
            continue;
        };
        match ev.kind.as_str() {
            "tool.request" if ev.payload.get("tool").and_then(Value::as_str) == Some("sympy_eval") => {
                pending.insert(call_id, (ev, leg_seq));
            }
            "tool.denied" => {
                pending.remove(call_id);
            }
            "tool.result" => {
                let Some((request, request_leg)) = pending.remove(call_id) else {
                    continue;
                };
                if ev.payload.get("ok").and_then(Value::as_bool) != Some(true) {
                    continue;
                }
                let output = resolve_slot(ledger, ev.payload.get("result"));
                let Ok(result) = serde_json::from_str::<Value>(&output) else {
                    continue;
                };
                // The worker reports Python exceptions inside a successful RPC result.
                if !result.is_object() || !result["error"].is_null() {
                    continue;
                }
                let args_raw = resolve_slot(ledger, request.payload.get("args"));
                let Ok(args) = serde_json::from_str::<Value>(&args_raw) else {
                    continue;
                };
                let Some(code) = args["code"].as_str().filter(|code| !code.trim().is_empty()) else {
                    continue;
                };
                let execution = &ev.payload["worker_execution"];
                let (worker, execution_order) = match (
                    execution["instance"].as_str(),
                    execution["epoch"].as_u64(),
                    execution["request_id"].as_u64(),
                ) {
                    (Some(instance), Some(epoch), Some(request_id)) => {
                        (ReplayWorker::Recorded { instance: instance.into(), epoch }, request_id)
                    }
                    _ => (ReplayWorker::LegacyLeg(request_leg), ev.seq),
                };
                calls.push(SympyCall {
                    seq: request.seq,
                    result_seq: ev.seq,
                    call_id: call_id.into(),
                    code: code.into(),
                    output,
                    result,
                    worker,
                    worker_environment: execution["environment"].clone(),
                    execution_order,
                });
            }
            _ => {}
        }
    }
    calls.sort_by_key(|call| call.seq);
    calls
}

fn collect_workspace_files(ledger: &Ledger, events: &[Event]) -> Vec<Value> {
    let mut pending = BTreeMap::new();
    let mut reads = Vec::new();
    for event in events {
        let Some(id) = event.payload["call_id"].as_str() else { continue };
        match event.kind.as_str() {
            "tool.request" if event.payload["tool"] == "fs_read" => {
                pending.insert(id, event.seq);
            }
            "tool.denied" => {
                pending.remove(id);
            }
            "tool.result" => {
                let Some(request_seq) = pending.remove(id) else { continue };
                if event.payload["ok"] != true {
                    continue;
                }
                let output = resolve_slot(ledger, event.payload.get("result"));
                let Ok(result) = serde_json::from_str::<Value>(&output) else { continue };
                if result["root"] != "workspace" {
                    continue;
                }
                let Some(path) = result["path"].as_str() else { continue };
                let Ok((_, path)) = sanitize_rel_components(path, false) else { continue };
                let Some(hash) = result["file_sha256"].as_str().filter(|hash| {
                    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                }) else { continue };
                let coverage = if result["content"].is_string() {
                    if result["offset"].as_u64() == Some(0)
                        && result["truncated"].as_bool() == Some(false)
                        && result["end_offset"].as_u64().is_some()
                        && result["end_offset"] == result["total_chars"]
                    {
                        "full_text"
                    } else {
                        "excerpt"
                    }
                } else {
                    "search_results"
                };
                reads.push(json!({
                    "path": path,
                    "sha256": hash,
                    "request_seq": request_seq,
                    "result_seq": event.seq,
                    "result_coverage": coverage,
                }));
            }
            _ => {}
        }
    }
    reads
}

fn collect_bibtex(data_dir: &Path, ledger: &Ledger, session: &str, events: &[Event]) -> Result<String, String> {
    let mut chunks = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_bib = |raw: &str| {
        let Some(t) = bib_entries_only(raw) else { return };
        if seen.insert(t.clone()) {
            chunks.push(t);
        }
    };

    for ev in events {
        if let Some(h) = ev.payload.get("raw_blob").and_then(Value::as_str) {
            if let Ok(bytes) = ledger.get_blob(h) {
                if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                    extract_bibtex_from_json(&val, &mut push_bib);
                }
            }
        }
        if ev.kind == "tool.result" {
            let txt = resolve_slot(ledger, ev.payload.get("result"));
            if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                extract_bibtex_from_json(&val, &mut push_bib);
            }
        }
    }

    let sandbox = WorkspaceSandbox::new(data_dir, None);
    let recorded = recorded_sources(events)?;
    if recorded.is_empty() {
        if let Ok(Some(sources_dir)) = sandbox.canonical_root(SandboxRoot::Sources, session, false) {
            collect_bib_files(&sources_dir, &mut push_bib);
        }
    } else {
        for (path, revisions) in recorded {
            if !is_bib_file(Path::new(&path)) {
                continue;
            }
            let Some(bytes) = read_source_file(&sandbox, session, &path) else { continue };
            if revisions.last().and_then(|rev| rev.recorded_sha256)
                .is_some_and(|hash| hash != ledger::sha256_hex(&bytes))
            {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(&bytes) {
                push_bib(text);
            }
        }
    }
    if chunks.is_empty() {
        Ok(String::new())
    } else {
        let mut out = chunks.join("\n\n");
        out.push('\n');
        Ok(out)
    }
}

/// N7: keep a BibTeX chunk only when it holds an `@entry`, and turn stray top-level lines (such
/// as a bare source URL recorded beside the entry) into `%` comments.
fn bib_entries_only(raw: &str) -> Option<String> {
    let mut depth = 0i64;
    let mut has_entry = false;
    let mut lines = Vec::new();
    for line in raw.trim().lines() {
        let t = line.trim_start();
        if depth == 0 && !t.is_empty() && !t.starts_with('%') && !t.starts_with('@') {
            lines.push(format!("% {line}"));
            continue;
        }
        has_entry |= depth == 0 && t.starts_with('@');
        depth += line.matches('{').count() as i64 - line.matches('}').count() as i64;
        depth = depth.max(0);
        lines.push(line.to_string());
    }
    has_entry.then(|| lines.join("\n"))
}

pub(crate) fn read_source_file(sandbox: &WorkspaceSandbox, session: &str, path: &str) -> Option<Vec<u8>> {
    let source = sandbox.resolve_existing(SandboxRoot::Sources, session, path, false).ok()?;
    if !source.metadata.is_file() {
        return None;
    }
    fs::read(source.canonical_target).ok()
}

fn extract_bibtex_from_json(val: &Value, push: &mut impl FnMut(&str)) {
    match val {
        Value::Object(map) => {
            if let Some(b) = map.get("bibtex").and_then(Value::as_str) {
                push(b);
            }
            for v in map.values() {
                extract_bibtex_from_json(v, push);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                extract_bibtex_from_json(item, push);
            }
        }
        _ => {}
    }
}

fn is_bib_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("bib"))
}

fn collect_bib_files(dir: &Path, push: &mut impl FnMut(&str)) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if research_tools::is_symlink_or_junction(&path, &meta) {
            continue;
        }
        if meta.is_dir() {
            collect_bib_files(&path, push);
        } else if meta.is_file() && is_bib_file(&path) {
            if let Ok(txt) = fs::read_to_string(&path) {
                push(&txt);
            }
        }
    }
}

pub(crate) use crate::latex_render::render_latex_document;
