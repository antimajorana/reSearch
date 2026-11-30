//! Claim-linked evidence from the verified session ledger and researcher citations.

#[path = "evidence_session.rs"]
mod session;
use session::SessionEvidence;

use crate::projects::project_for_session;
use crate::routes_session::{bad, internal, not_found, ApiResult};
use crate::state::DesktopState;
use agent::transport::GENERIC_KEY_ENV_VARS;
use agent::{ProviderKeyStore, SecretKey};
use ledger::{Event, Ledger};
use research_tools::sandbox::sanitize_rel_components;
use research_tools::validate_session_id;
use serde_json::{json, Value};

const MAX_ENVELOPE_BYTES: usize = 256 * 1024;
const MAX_ENTRY_SUPPORT_BYTES: usize = 128 * 1024;
const MAX_ENTRIES: usize = 16;
const MAX_SUPPORT: usize = 12;
const MAX_REVIEWS: usize = 3;
const TEXT_LIMIT: usize = 1_200;
const VALIDATION_ROWS: usize = 8;

pub(crate) fn linked_session_sources(state: &DesktopState, ledger: &Ledger, events: &[Event]) -> Vec<Value> {
    if !events.iter().any(|event| event.kind == "proof.entry" && event.payload["tool_call_ref"].is_string()) {
        return Vec::new();
    }
    let scrub = EvidenceText::from_state(state);
    let evidence = SessionEvidence::new(ledger, events, None, &scrub);
    let mut linked = Vec::new();
    for event in events.iter().filter(|event| event.kind == "proof.entry") {
        let Some(id) = event.payload["entry_id"].as_str() else { continue };
        let Some(node) = evidence.nodes.get(id) else { continue };
        if node.retired || node.reviews.back().is_some_and(|review| {
            research_tools::effective_verification_verdict(&review.payload) == Some("rejected")
        }) {
            continue;
        }
        let Some(reference) = event.payload["tool_call_ref"].as_str() else { continue };
        let Some(call) = evidence.resolve_call(reference.trim(), event.seq) else { continue };
        if !matches!(
            call.request.payload["tool"].as_str(),
            Some(
                "doc_ingest"
                    | "fs_read"
                    | "read_paper_lines"
                    | "search_paper_passages"
                    | "arxiv_search"
                    | "literature_search"
            )
        ) {
            continue;
        }
        let Some(item) = evidence.describe_tool(event) else { continue };
        match item["kind"].as_str() {
            Some("source_read") if item["root"] == "sources" && item["reader"].is_object() => {
                linked.push(json!({ "entry_id": id, "reader": item["reader"] }));
            }
            Some("source_ingested") if item["source"]["source_id"].is_string() => {
                linked.push(json!({
                    "entry_id": id, "source_id": item["source"]["source_id"], "reader": item["source"]["reader"],
                }));
            }
            Some("paper_passages") => {
                let passages: Vec<_> = item["passages"].as_array().into_iter().flatten()
                    .filter(|passage| passage["reader"]["source_id"].is_string()).collect();
                let claim = ["summary", "details", "latex"].into_iter()
                    .filter_map(|field| event.payload[field].as_str()).collect::<Vec<_>>().join("\n");
                for passage in passages {
                    let reader = &passage["reader"];
                    if item["source_count"] == 1
                        || reader["path"].as_str().is_some_and(|path| claim.contains(path))
                        || reader["source_id"].as_str().is_some_and(|id| claim.contains(id))
                    {
                        linked.push(json!({ "entry_id": id, "reader": reader }));
                    }
                }
            }
            Some("literature") => {
                if let Some(records) = item["records"].as_array().filter(|records| records.len() == 1) {
                    linked.push(json!({ "entry_id": id, "paper": records[0] }));
                }
            }
            _ => {}
        }
    }
    linked
}

pub(crate) fn handle_session_evidence(
    state: &DesktopState,
    session_id: &str,
    entry_id: Option<&str>,
) -> ApiResult {
    validate_session_id(session_id).map_err(|e| bad(e.to_string()))?;
    if entry_id.is_some_and(|id| id.is_empty() || id.len() > 200) {
        return Err(bad("invalid proof entry ID"));
    }
    if !state.session_exists(session_id).map_err(internal)? {
        return Err(not_found(format!("session `{session_id}` not found")));
    }
    let Some(ledger) = state.open_ledger_readonly().map_err(internal)? else {
        return if entry_id.is_none() {
            Ok((
                200,
                json!({
                    "session": session_id, "ledger_verified": false, "head_hash": null,
                    "entries": [], "truncated": false,
                }),
            ))
        } else {
            Err(not_found("proof entry not found"))
        };
    };
    let (report, events) = match ledger.read_verified_session(session_id) {
        Ok(snapshot) => snapshot,
        Err(ledger::Error::UnknownSession(_)) if entry_id.is_none() => {
            return Ok((
                200,
                json!({
                    "session": session_id, "ledger_verified": false, "head_hash": null,
                    "entries": [], "truncated": false,
                }),
            ));
        }
        Err(ledger::Error::UnknownSession(_)) => return Err(not_found("proof entry not found")),
        Err(_) => {
            return Err(bad(
                "The session ledger or a recorded artifact could not be verified.",
            ))
        }
    };
    let project = project_for_session(state, session_id)?;
    let scrub = EvidenceText::from_state(state);
    let evidence = SessionEvidence::new(&ledger, &events, project.as_ref(), &scrub);
    let targets = if let Some(id) = entry_id {
        vec![
            evidence
                .nodes
                .get(id)
                .ok_or_else(|| not_found("proof entry not found"))?
                .event,
        ]
    } else {
        events
            .iter()
            .rev()
            .filter(|e| e.kind == "proof.entry")
            .take(MAX_ENTRIES + 1)
            .collect()
    };

    let mut entries = Vec::new();
    let mut bytes = 0;
    let mut truncated = false;
    for event in targets {
        let Some(id) = event.payload["entry_id"]
            .as_str()
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let entry = evidence.describe_entry(session_id, id);
        bytes += serde_json::to_vec(&entry)
            .map_err(|e| internal(e.to_string()))?
            .len();
        if entries.len() >= MAX_ENTRIES || bytes > MAX_ENVELOPE_BYTES {
            truncated = true;
            break;
        }
        entries.push(entry);
    }
    Ok((
        200,
        json!({
            "session": session_id,
            "ledger_verified": true,
            "head_hash": report.head_hash,
            "entries": entries,
            "truncated": truncated,
        }),
    ))
}

#[derive(Default)]
struct EvidenceText {
    credentials: Vec<SecretKey>,
}

impl EvidenceText {
    fn from_state(state: &DesktopState) -> Self {
        let mut credentials = Vec::new();
        if let Ok(store) = ProviderKeyStore::load_from_data_dir(&state.cfg.data_dir) {
            credentials.extend(store.providers.values().filter_map(|provider| {
                SecretKey::new(provider.api_key.as_deref()?.to_string()).ok()
            }));
        }
        let provider_keys = crate::connections::API_PROVIDERS
            .iter()
            .flat_map(|provider| provider.own_key_env_vars().iter().copied());
        let other_keys = [
            "ANTHROPIC_AUTH_TOKEN",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "RE_SEARCH_CORE_TOKEN",
        ];
        credentials.extend(
            provider_keys
                .chain(GENERIC_KEY_ENV_VARS)
                .chain(other_keys)
                .filter_map(|key| SecretKey::new(state.env_var(key)?.into_string().ok()?).ok()),
        );
        Self { credentials }
    }

    fn clean(&self, text: &str, limit: usize) -> String {
        // Redact before clipping so a cut through a token cannot expose a prefix of it.
        let mut clean = text.to_string();
        for key in &self.credentials {
            clean = key.redact_from(&clean);
        }
        for prefix in ["sk-", "AIza", "ghp_", "github_pat_", "xoxb-"] {
            let mut start = 0;
            while let Some(offset) = clean[start..].find(prefix) {
                let left = start + offset;
                let length = clean.as_bytes()[left..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric() || **b == b'-' || **b == b'_')
                    .count();
                if length >= prefix.len() + 16 {
                    clean.replace_range(left..left + length, "[REDACTED]");
                    start = left + "[REDACTED]".len();
                } else {
                    start = left + length;
                }
            }
        }
        clean.retain(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'));
        if clean.len() > limit {
            clean.truncate(clean.floor_char_boundary(limit));
            clean.push('…');
        }
        clean
    }

    fn field(&self, value: &Value, limit: usize) -> Option<String> {
        value
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|text| self.clean(text, limit))
    }

    fn path(&self, value: &Value) -> Option<String> {
        let (_, path) = sanitize_rel_components(value.as_str()?, false).ok()?;
        Some(self.clean(&path, 256))
    }

    fn validation_scalar(&self, value: &Value, limit: usize) -> Option<Value> {
        match value {
            Value::String(s) if !s.is_empty() => Some(Value::String(self.clean(s, limit))),
            Value::Number(_) | Value::Bool(_) => Some(value.clone()),
            _ => None,
        }
    }

    fn validation_point(&self, point: &Value) -> Option<Value> {
        if let Some(coords) = point.as_object() {
            let coords = coords
                .iter()
                .take(12)
                .filter_map(|(name, value)| {
                    Some((self.clean(name, 72), self.validation_scalar(value, 100)?))
                })
                .collect();
            Some(Value::Object(coords))
        } else {
            self.validation_scalar(point, 180)
        }
    }

    fn numeric_value(&self, value: &Value) -> Option<Value> {
        if value.is_object() {
            Some(json!({
                "real": self.validation_scalar(&value["real"], 160)?,
                "imag": self.validation_scalar(&value["imag"], 160)?,
            }))
        } else {
            self.validation_scalar(value, 160)
        }
    }

    fn validation_rows(&self, rows: &Value, keys: &[&str], keep_tail: bool) -> Vec<Value> {
        let Some(rows) = rows.as_array() else {
            return Vec::new();
        };
        let mut selected: Vec<_> = rows.iter().filter(|row| row.is_object()).collect();
        if selected.len() > VALIDATION_ROWS && keep_tail {
            let tail_start = selected.len() - (VALIDATION_ROWS - 1);
            let omitted_error = selected[1..tail_start]
                .iter()
                .find(|row| row["error"].is_object())
                .copied();
            selected.drain(1..tail_start);
            if let Some(error) = omitted_error {
                selected[0] = error;
            }
        } else if selected.len() > VALIDATION_ROWS {
            // Keep the first counterexample visible even if it falls after the preview.
            if let Some(counterexample) = selected[VALIDATION_ROWS..]
                .iter()
                .find(|row| row["status"] == "counterexample")
                .copied()
            {
                selected[VALIDATION_ROWS - 1] = counterexample;
            }
            selected.truncate(VALIDATION_ROWS);
        }
        selected
            .into_iter()
            .map(|row| {
                Value::Object(
                    keys.iter()
                        .filter_map(|key| {
                            let field = match *key {
                                "point" => self.validation_point(&row[key]),
                                "value" => self.numeric_value(&row[key]),
                                "error" if row[key].is_object() => Some(json!({
                                    "type": self.field(&row[key]["type"], 72),
                                    "message": self.field(&row[key]["message"], 300),
                                })),
                                _ => self.validation_scalar(&row[key], 160),
                            }?;
                            Some(((*key).to_string(), field))
                        })
                        .collect(),
                )
            })
            .collect()
    }

    fn validation(&self, value: &Value) -> Option<Value> {
        if value["schema_version"].as_u64() != Some(1) {
            return None;
        }
        let kind = value["kind"].as_str()?;
        let status = value["status"].as_str()?;
        match kind {
            "symbolic_identity" => {
                let status = match status {
                    "symbolic_agreement" | "counterexample" | "undetermined" => status,
                    _ => return None,
                };
                let assumptions = value["assumptions"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .take(12)
                    .filter_map(|(symbol, flags)| {
                        let clean = flags
                            .as_object()?
                            .iter()
                            .filter(|(_, value)| value.is_boolean())
                            .take(12)
                            .map(|(key, value)| (self.clean(key, 72), value.clone()))
                            .collect();
                        Some((self.clean(symbol, 72), Value::Object(clean)))
                    })
                    .collect::<serde_json::Map<_, _>>();
                let samples = self.validation_rows(
                    &value["samples"],
                    &["point", "lhs", "rhs", "status"],
                    false,
                );
                let limits = self.validation_rows(
                    &value["limits"],
                    &["point", "direction", "lhs", "rhs", "status"],
                    false,
                );
                let rows_omitted = ["samples", "limits"].into_iter().any(|key| {
                    value[key]
                        .as_array()
                        .is_some_and(|rows| rows.len() > VALIDATION_ROWS)
                });
                Some(json!({
                    "schema_version": 1,
                    "kind": kind,
                    "status": status,
                    "lhs": self.validation_scalar(&value["lhs"], 500),
                    "rhs": self.validation_scalar(&value["rhs"], 500),
                    "residual": self.validation_scalar(&value["residual"], 500),
                    "assumptions": assumptions,
                    "domain": {
                        "requested": self.field(&value["domain"]["requested"], 350),
                        "effective": self.field(&value["domain"]["effective"], 350),
                        "common": self.field(&value["domain"]["common"], 350),
                        "status": self.field(&value["domain"]["status"], 72),
                    },
                    "samples": samples,
                    "limits": limits,
                    "dimensions": {
                        "status": self.field(&value["dimensions"]["status"], 72),
                        "lhs": self.field(&value["dimensions"]["lhs"], 160),
                        "rhs": self.field(&value["dimensions"]["rhs"], 160),
                        "error": self.field(&value["dimensions"]["error"], 350),
                    },
                    "rows_omitted": rows_omitted,
                }))
            }
            "numerical_convergence" => {
                let axis = match value["axis"].as_str()? {
                    axis @ ("resolution" | "basis" | "precision") => axis,
                    _ => return None,
                };
                let status = match status {
                    "within_tolerance"
                    | "not_stable"
                    | "outside_reference_tolerance"
                    | "insufficient_data"
                    | "evaluation_failed" => status,
                    _ => return None,
                };
                Some(json!({
                    "schema_version": 1,
                    "kind": kind,
                    "axis": axis,
                    "status": status,
                    "stable": value["stable"].as_bool(),
                    "within_tolerance": value["within_tolerance"].as_bool(),
                    "reference_within_tolerance": value["reference_within_tolerance"].as_bool(),
                    "tail": value["tail"].as_u64(),
                    "analysis_dps": value["analysis_dps"].as_u64(),
                    "atol": self.validation_scalar(&value["atol"], 160),
                    "rtol": self.validation_scalar(&value["rtol"], 160),
                    "reference": self.numeric_value(&value["reference"]),
                    "samples": self.validation_rows(&value["samples"], &[
                        "level", "work_dps", "value", "delta", "threshold", "passes",
                        "reference_error", "reference_threshold", "reference_passes", "error"
                    ], true),
                    "rows_omitted": value["samples"].as_array().is_some_and(|rows| rows.len() > VALIDATION_ROWS),
                }))
            }
            _ => None,
        }
    }
}

fn sha256(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
