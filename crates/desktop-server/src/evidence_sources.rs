//! Tool receipt, source citation, and blob resolution helpers for `SessionEvidence`.

use super::super::{sha256, TEXT_LIMIT};
use super::SessionEvidence;
use crate::projects::Project;
use ledger::Event;
use research_tools::sandbox::sanitize_rel_components;
use serde_json::{json, Value};
use std::collections::HashSet;

impl<'a> SessionEvidence<'a> {
    pub(in crate::evidence) fn describe_tool(&self, entry: &Event) -> Option<Value> {
        let reference = entry.payload["tool_call_ref"].as_str()?.trim();
        if reference.is_empty() {
            return None;
        }
        let via = self.scrub.field(&entry.payload["entry_id"], 200);
        let Some(call) = self.resolve_call(reference, entry.seq) else {
            return Some(json!({
                "kind": "unavailable", "status": "unknown_reference", "via_entry_id": via,
                "tool_call_ref": self.scrub.clean(reference, 200),
            }));
        };
        let name = call.request.payload["tool"].as_str().unwrap_or_default();
        let outcome = call.outcome.filter(|event| event.seq < entry.seq);
        let result = outcome
            .filter(|ev| ev.kind == "tool.result" && ev.payload["ok"].as_bool() == Some(true))
            .and_then(|ev| self.recorded_value(&ev.payload["result"]));
        let mut item = json!({
            "kind": match name {
                "sympy_eval" => "computation",
                "lean_check" => "lean",
                "doc_ingest" => "source_ingested",
                "fs_read" | "read_paper_lines" => "source_read",
                "search_paper_passages" => "paper_passages",
                "search_formal_library" => "formal_library",
                "arxiv_search" | "literature_search" => "literature",
                _ => "unavailable",
            },
            "tool": self.scrub.clean(name, 50),
            "tool_call_ref": self.scrub.field(&call.request.payload["call_id"], 200),
            "via_entry_id": via,
            "request_seq": call.request.seq,
            "result_seq": outcome.map(|event| event.seq),
            "status": match outcome {
                None => "result_unavailable",
                Some(event) if event.kind == "tool.denied" => "declined",
                Some(event) if event.payload["ok"].as_bool() != Some(true) => "failed",
                Some(_) if result.is_none() => "result_unavailable",
                Some(_) => "recorded",
            },
        });
        let Some(result) = result else {
            return Some(item);
        };
        match name {
            "sympy_eval" => {
                item["status"] = json!(
                    if result.get("value").is_some() && result["error"].is_null() {
                        "completed"
                    } else {
                        "failed"
                    }
                );
                item["value"] = json!(self.scrub.field(&result["value"], TEXT_LIMIT));
                item["latex"] = json!(self.scrub.field(&result["latex"], TEXT_LIMIT));
                item["stdout"] = json!(self.scrub.field(&result["stdout"], TEXT_LIMIT));
                item["stderr"] = json!(self.scrub.field(&result["stderr"], TEXT_LIMIT));
                item["error"] = json!(self.scrub.field(&result["error"]["message"], 500));
                item["worker_truncated"] = json!(result["truncated"].as_bool().unwrap_or(false));
                item["validation_truncated"] =
                    json!(result["validation_truncated"].as_bool().unwrap_or(false));
                if item["status"] == "completed" {
                    if let Some(validation) = self.scrub.validation(&result["validation"]) {
                        item["validation"] = validation;
                    }
                }
            }
            "lean_check" => {
                let args = self
                    .recorded_value(&call.request.payload["args"])
                    .unwrap_or(Value::Null);
                let axioms: Vec<_> = result["axioms"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(12)
                    .filter_map(|axiom| self.scrub.field(axiom, 100))
                    .collect();
                item["status"] = json!(match result["status"].as_str() {
                    Some(
                        status @ ("verified" | "failed" | "source_changed" | "rejected_sorry"
                        | "rejected_axiom" | "lean_not_found" | "timeout"),
                    ) => status,
                    _ => "result_unavailable",
                });
                item["path"] = json!(self.scrub.path(&args["path"]));
                item["code"] = json!(self.scrub.field(&args["code"], TEXT_LIMIT));
                item["source_sha256"] = json!(sha256(&result["source_sha256"]));
                item["axioms"] = json!(axioms);
                item["error"] = json!(self.scrub.field(&result["error"], 500));
            }
            "fs_read" => {
                item["path"] = json!(self.scrub.path(&result["path"]));
                item["root"] = json!(match result["root"].as_str() {
                    Some(root @ ("workspace" | "sources")) => Some(root),
                    _ => None,
                });
                for key in [
                    "start_line",
                    "end_line",
                    "offset",
                    "end_offset",
                    "match_count",
                ] {
                    item[key] = json!(result[key].as_u64());
                }
                item["excerpt"] = json!(self.scrub.field(&result["content"], TEXT_LIMIT));
                if item["root"] == "sources" {
                    if let Some(link) = result["path"]
                        .as_str()
                        .and_then(|path| self.source_read_link(path, &result, outcome))
                    {
                        item["reader"] = link;
                    }
                }
            }
            "read_paper_lines" => {
                let meta = &result["a_meta"];
                item["path"] = json!(self.scrub.path(&meta["path"]));
                item["root"] = json!("sources");
                item["start_line"] = json!(meta["start_line"].as_u64());
                item["end_line"] = json!(meta["end_line"].as_u64());
                item["file_sha256"] = json!(sha256(&meta["file_sha256"]));
                item["excerpt"] = json!(self.scrub.field(&result["text"], TEXT_LIMIT));
                let link = meta["path"].as_str().and_then(|path| {
                    let digest = sha256(&meta["file_sha256"])?;
                    let before = outcome?.seq;
                    match meta["source_seq"].as_u64() {
                        Some(seq) => {
                            let source = self.source_receipts.get(&seq).filter(|source| {
                                source.seq < before
                                    && path.split_once('/').is_some_and(|(id, _)| source.payload["source_id"] == id)
                                    && source.payload["files_sha256"][path] == digest
                            })?;
                            let lines = meta["start_line"]
                                .as_u64()
                                .zip(meta["end_line"].as_u64())
                                .filter(|(start, end)| *start > 0 && end >= start);
                            self.reader_link(source, path, digest, lines)
                        }
                        None => self.source_read_link(path, meta, outcome),
                    }
                });
                if let Some(link) = link {
                    item["reader"] = link;
                }
            }
            "doc_ingest" => {
                let source = match result["event_seq"].as_u64() {
                    Some(seq) => self.source_receipts.get(&seq),
                    None => result["source_id"]
                        .as_str()
                        .and_then(|id| self.sources.get(id)),
                };
                if let Some(source) = source.filter(|source| {
                    outcome.is_some_and(|event| source.seq < event.seq)
                        && source.payload["source_id"] == result["source_id"]
                        && sha256(&source.payload["raw_blob"]).is_some()
                        && source.payload["raw_blob"] == result["raw_blob"]
                }) {
                    item["source"] = self.describe_source(source);
                    item["excerpt"] = json!(self.scrub.field(&result["excerpt"], TEXT_LIMIT));
                } else {
                    item["status"] = json!("source_record_unavailable");
                }
            }
            "search_paper_passages" => {
                let source_ids: HashSet<_> = result["passages"].as_array().into_iter().flatten()
                    .filter_map(|hit| hit["source_id"].as_str()).collect();
                item["source_count"] = json!(source_ids.len());
                let records: Vec<_> = result["passages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(6)
                    .filter_map(|hit| {
                        let seq = hit["source_seq"].as_u64()?;
                        let source = self.source_receipts.get(&seq)?;
                        let path = hit["path"].as_str()?;
                        let start = hit["start_line"].as_u64()?;
                        let end = hit["end_line"].as_u64()?;
                        let file_hash = sha256(&hit["file_sha256"])?;
                        if start == 0
                            || end < start
                            || outcome.is_none_or(|ev| seq >= ev.seq)
                            || source.payload["source_id"] != hit["source_id"]
                            || source.payload["raw_blob"] != hit["source_sha256"]
                            || source.payload["files_sha256"][path] != hit["file_sha256"]
                        {
                            return None;
                        }
                        Some(json!({
                            "title": self.scrub.field(&source.payload["title"], 180),
                            "path": self.scrub.path(&hit["path"])?,
                            "file_sha256": file_hash,
                            "start_line": start,
                            "end_line": end,
                            "excerpt": self.scrub.field(&hit["excerpt"], TEXT_LIMIT)?,
                            "reader": self.reader_link(source, path, file_hash, Some((start, end))),
                        }))
                    })
                    .collect();
                item["status"] = json!(if !records.is_empty() {
                    "matches"
                } else if result["status"] == "no_match" {
                    "no_match"
                } else {
                    "source_record_unavailable"
                });
                item["passages"] = json!(records);
            }
            "search_formal_library" => {
                let declarations: Vec<_> = result["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(5)
                    .filter_map(|record| {
                        Some(json!({
                            "name": self.scrub.field(&record["qualified_name"], 180)
                                .or_else(|| self.scrub.field(&record["name"], 180))?,
                            "module": self.scrub.field(&record["module"], 180),
                            "path": self.scrub.path(&record["path"])?,
                            "line": record["line"].as_u64(),
                            "signature": self.scrub.field(&record["signature"], TEXT_LIMIT)?,
                            "source_sha256": sha256(&record["source_sha256"])?,
                        }))
                    })
                    .collect();
                item["status"] = json!(if !declarations.is_empty() {
                    "declarations_found"
                } else if result["status"] == "library_not_found" {
                    "library_not_found"
                } else {
                    "no_match"
                });
                item["declarations"] = json!(declarations);
            }
            "arxiv_search" | "literature_search" => {
                let hits = result["hits"]
                    .as_array()
                    .or_else(|| result["papers"].as_array());
                let records: Vec<_> = hits.into_iter().flatten().take(4).map(|hit| json!({
                    "title": self.scrub.field(&hit["title"], 180),
                    "id": self.scrub.field(&hit["id"], 180),
                    "source": self.scrub.field(&hit["source"], 60),
                    "url": self.scrub.field(&hit["url"], 256),
                    "arxiv_id": self.scrub.field(
                        if name == "arxiv_search" { &hit["id"] } else { &hit["arxiv_id"] }, 120
                    ),
                    "doi": self.scrub.field(&hit["doi"], 180),
                    "withdrawn": hit["withdrawn"].as_bool().unwrap_or(false),
                    "retracted": hit["retracted"].as_bool().unwrap_or(false),
                })).collect();
                item["records"] = json!(records);
            }
            _ => item["status"] = json!("unsupported_reference"),
        }
        Some(item)
    }

    pub(super) fn researcher_citations<'b>(
        &'b self,
        project: &'b Project,
        session: &'b str,
        id: &'b str,
    ) -> impl Iterator<Item = Value> + 'b {
        project.items.iter().filter(move |item| {
            item.session_id.as_deref() == Some(session) && item.entry_id.as_deref() == Some(id)
        }).filter_map(move |item| {
            let source_id = item.source_id.as_deref();
            let source = source_id.and_then(|id| project.sources.iter().find(|source| source.id == id));
            let ingested_id = match source {
                Some(source) if source.session_id.as_deref().is_none_or(|owner| owner == session) => {
                    source.source_id.as_deref()
                }
                Some(_) => None,
                None => source_id,
            };
            let ledger_source = ingested_id.and_then(|id| self.sources.get(id));
            let location = item.location.as_deref().or_else(|| source.and_then(|s| s.location.as_deref()));
            let quote = item.quote.as_deref().or_else(|| source.and_then(|s| s.quote.as_deref()));
            if source_id.is_none() && location.is_none() && quote.is_none() {
                return None;
            }
            Some(json!({
                "kind": "citation",
                "status": "researcher_recorded",
                "via_entry_id": self.scrub.clean(id, 200),
                "source_id": source_id.map(|id| self.scrub.clean(id, 200)),
                "source_title": source.map(|s| self.scrub.clean(&s.title, 200)),
                "source_doi": source.and_then(|s| s.doi.as_deref()).map(|doi| self.scrub.clean(doi, 180)),
                "location": location.map(|s| self.scrub.clean(s, 300)),
                "quote": quote.map(|s| self.scrub.clean(s, TEXT_LIMIT)),
                "source": ledger_source.map(|event| self.describe_source(event)),
            }))
        })
    }

    pub(super) fn describe_source(&self, source: &Event) -> Value {
        let data = &source.payload;
        let primary = data["assembled_path"]
            .as_str()
            .map_or(&data["primary_path"], |_| &data["assembled_path"]);
        let file_sha256 = primary
            .as_str()
            .and_then(|path| sha256(&data["files_sha256"][path]));
        let reader = primary
            .as_str()
            .zip(file_sha256)
            .and_then(|(path, digest)| self.reader_link(source, path, digest, None));
        json!({
            "seq": source.seq,
            "source_id": self.scrub.field(&data["source_id"], 200),
            "title": self.scrub.field(&data["title"], 200),
            "format": self.scrub.field(&data["format"], 50),
            "status": self.scrub.field(&data["status"], 80),
            "pages": data["page_count"].as_u64(),
            "raw_sha256": sha256(&data["raw_blob"]),
            "file_sha256": file_sha256,
            "path": self.scrub.path(primary),
            "reader": reader,
        })
    }

    fn source_read_link(
        &self,
        path: &str,
        result: &Value,
        outcome: Option<&Event>,
    ) -> Option<Value> {
        let source_id = path.split_once('/')?.0;
        let digest = sha256(&result["file_sha256"])?;
        let before = outcome?.seq;
        let source = self
            .source_receipts
            .values()
            .filter(|source| {
                source.seq < before
                    && source.payload["source_id"] == source_id
                    && source.payload["files_sha256"][path] == digest
            })
            .max_by_key(|source| source.seq)?;
        let lines = result["start_line"]
            .as_u64()
            .zip(result["end_line"].as_u64())
            .filter(|(start, end)| *start > 0 && end >= start);
        self.reader_link(source, path, digest, lines)
    }

    fn reader_link(
        &self,
        source: &Event,
        path: &str,
        digest: &str,
        lines: Option<(u64, u64)>,
    ) -> Option<Value> {
        let id = source.payload["source_id"].as_str()?;
        let (_, clean_path) = sanitize_rel_components(path, false).ok()?;
        // Only send a usable locator when sanitization preserves its exact identity.
        if clean_path != path
            || path.split_once('/')?.0 != id
            || self.scrub.clean(path, 256) != path
            || self.scrub.clean(id, 200) != id
        {
            return None;
        }
        Some(json!({
            "source_id": id,
            "path": path,
            "file_sha256": digest,
            "start_line": lines.map(|(start, _)| start),
            "end_line": lines.map(|(_, end)| end),
        }))
    }

    fn recorded_value(&self, slot: &Value) -> Option<Value> {
        if let Some(text) = slot["inline"].as_str().or_else(|| slot.as_str()) {
            serde_json::from_str(text).ok()
        } else if let Some(hash) = slot["blob"].as_str() {
            serde_json::from_slice(&self.ledger.get_blob(hash).ok()?).ok()
        } else {
            slot.as_object().map(|_| slot.clone())
        }
    }
}
