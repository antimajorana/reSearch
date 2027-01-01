//! HTTP API handlers for opt-in sending papers back (`/api/sources/export/bibtex` and
//! `/api/sources/send/kandinsky`, package F13c, `00-overview.md` 2.11 & 8.3 decision 5).
//!
//! Security invariants:
//! - Both endpoints are strictly `POST` and sit behind `AuthGuard::authorize_api` (header token
//!   + loopback `Host` + same-origin `Origin` checks) in `http_srv.rs` / `api_dispatch.rs`.
//! - BibTeX export reuses F15's [`export::writeup_bib`] formatter (preferring the user's stored
//!   `source_item.citekey`) and writes atomically ONLY to a validated user-chosen path outside
//!   every registered read-only `PaperSource` root.
//! - Send to Kandinsky NEVER writes files into a Kandinsky vault or Zotero database, NEVER
//!   accepts a binary path from the request body, and NEVER invokes a shell.

use crate::routes_session::{bad, internal, not_found, parse_json_body, ApiResult};
use crate::state::DesktopState;
use export::writeup::BibEntry;
use export::writeup_bib::{render_bibtex, resolve_bib_entry, sanitize_cite_key};
use research_tools::library::Library;
use research_tools::paper_key::{canonical_doi, split_arxiv_id, PaperIds, PaperKey, PaperRef};
use research_tools::paper_sources::portable_path_string;
use research_tools::source_export::{
    build_kandinsky_capture_argv, build_kandinsky_deep_link, invoke_kandinsky_cli,
    resolve_kandinsky_target_for_paper, validate_kandinsky_capture_target,
    write_bibtex_export_atomic, KandinskyCaptureTarget, KANDINSKY_DEFAULT_BINARY,
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

const MAX_EXPORT_PAPERS: usize = 500;
const MAX_FALLBACK_BIBTEX_BYTES: usize = 16_384;
const MAX_FALLBACK_FIELD_BYTES: usize = 2048;

struct FallbackSource {
    title: String,
    doi: Option<String>,
    arxiv_id: Option<String>,
    bibtex: Option<String>,
}

/// Single dispatcher for F13c `/api/sources/export/..` and `/api/sources/send/..` endpoints.
pub fn handle_sources_ext(
    state: &DesktopState,
    method: &str,
    rest: &[&str],
    _query: &HashMap<String, String>,
    body: &[u8],
) -> ApiResult {
    match (method, rest) {
        ("POST", ["export", "bibtex"]) => handle_export_bibtex(state, body),
        ("POST", ["send", "kandinsky"]) => {
            handle_send_kandinsky_with_bin(state, body, Path::new(KANDINSKY_DEFAULT_BINARY))
        }
        (_, ["export", "bibtex"] | ["send", "kandinsky"]) => Err((
            405,
            format!(
                "POST is required for opt-in action /api/sources/{}",
                rest.join("/")
            ),
        )),
        _ => Err(not_found(format!(
            "unknown sources-ext endpoint: {method} /api/sources/{}",
            rest.join("/")
        ))),
    }
}

fn opt_clean_field(obj: &Value, name: &str, max_bytes: usize, allow_newlines: bool) -> Result<Option<String>, (u16, String)> {
    let Some(val) = obj.get(name) else { return Ok(None); };
    if val.is_null() {
        return Ok(None);
    }
    let raw = val
        .as_str()
        .ok_or_else(|| bad(format!("`fallback_sources[].{name}` must be a string")))?;
    if raw.len() > max_bytes {
        return Err(bad(format!(
            "`fallback_sources[].{name}` exceeds {max_bytes} bytes"
        )));
    }
    let bad_ctrl = raw.chars().any(|c| {
        c.is_control() && !(allow_newlines && matches!(c, '\t' | '\n' | '\r'))
    });
    if bad_ctrl {
        return Err(bad(format!(
            "`fallback_sources[].{name}` contains disallowed control characters"
        )));
    }
    let trimmed = raw.trim();
    Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
}

fn parse_fallback_sources(val: &Value) -> Result<HashMap<String, FallbackSource>, (u16, String)> {
    let mut map = HashMap::new();
    let Some(raw) = val.get("fallback_sources") else { return Ok(map); };
    if raw.is_null() {
        return Ok(map);
    }
    let arr = raw
        .as_array()
        .ok_or_else(|| bad("`fallback_sources` must be an array"))?;
    if arr.len() > MAX_EXPORT_PAPERS {
        return Err(bad(format!(
            "`fallback_sources` exceeds limit of {MAX_EXPORT_PAPERS} entries"
        )));
    }
    for item in arr {
        if !item.is_object() {
            return Err(bad("each entry in `fallback_sources` must be an object"));
        }
        let raw_key = item
            .get("paper_key")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| bad("`fallback_sources[].paper_key` must be a non-empty string"))?;
        let key = PaperKey::parse(raw_key).map_err(bad)?;
        let title = opt_clean_field(item, "title", MAX_FALLBACK_FIELD_BYTES, false)?
            .unwrap_or_default();
        let doi = opt_clean_field(item, "doi", MAX_FALLBACK_FIELD_BYTES, false)?;
        let arxiv_id = opt_clean_field(item, "arxiv_id", MAX_FALLBACK_FIELD_BYTES, false)?;
        let _url = opt_clean_field(item, "url", MAX_FALLBACK_FIELD_BYTES, false)?;
        let bibtex = opt_clean_field(item, "bibtex", MAX_FALLBACK_BIBTEX_BYTES, true)?;
        map.insert(
            key.as_str().to_string(),
            FallbackSource { title, doi, arxiv_id, bibtex },
        );
    }
    Ok(map)
}

fn valid_bibtex_citekey(raw: &str) -> Option<String> {
    let s = raw.trim();
    let after_at = s.strip_prefix('@')?;
    let brace = after_at.find('{')?;
    let entry_type = &after_at[..brace];
    if brace == 0
        || !entry_type.bytes().all(|b| b.is_ascii_alphabetic())
        || matches!(
            entry_type.to_ascii_lowercase().as_str(),
            "comment" | "preamble" | "string"
        )
    {
        return None;
    }
    let body = &after_at[brace + 1..];
    let comma = body.find(',')?;
    let raw_key = &body[..comma];
    if raw_key.contains(['{', '}', '\r', '\n']) || raw_key.trim().is_empty() {
        return None;
    }
    let mut depth: i32 = 0;
    for (idx, ch) in s[1 + brace..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
                if depth == 0 && 1 + brace + idx + 1 != s.len() {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let cleaned = sanitize_cite_key(raw_key);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn deduplicate_cite_key(base: &str, used: &mut BTreeSet<String>) -> String {
    let clean = if base.is_empty() { "ref" } else { base };
    if used.insert(clean.to_string()) {
        return clean.to_string();
    }
    for n in 2usize.. {
        let cand = format!("{clean}_{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    unreachable!()
}

fn resolve_fallback_bib_entry(
    key: &PaperKey,
    fb: &FallbackSource,
    used_keys: &mut BTreeSet<String>,
) -> Result<BibEntry, String> {
    let raw_arxiv = fb
        .arxiv_id
        .as_deref()
        .or_else(|| key.as_str().strip_prefix("arxiv:"));
    let (arxiv, version) = raw_arxiv
        .and_then(|s| split_arxiv_id(s).ok())
        .map(|(b, v)| (Some(b), v))
        .unwrap_or((None, None));
    let doi = fb
        .doi
        .as_deref()
        .or_else(|| key.as_str().strip_prefix("doi:"))
        .and_then(|s| canonical_doi(s).ok());
    let pref = PaperRef {
        key: key.clone(),
        version,
        ids: PaperIds { arxiv, doi, inspire: None, s2: None },
    };
    if let Some(raw_bib) = fb.bibtex.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(base_key) = valid_bibtex_citekey(raw_bib) {
            let cite_key = deduplicate_cite_key(&base_key, used_keys);
            return Ok(BibEntry {
                cite_key,
                paper: pref,
                title: fb.title.clone(),
                authors: Vec::new(),
                year: None,
                venue: None,
                raw_bibtex: Some(raw_bib.to_string()),
            });
        }
    }
    resolve_bib_entry(None, &pref, &fb.title, &[], None, used_keys)
}

/// `POST /api/sources/export/bibtex`
///
/// Body: `{ "paper_keys": ["arxiv:...", ...], "output_path"?: "/abs/path/to/export.bib",
///          "fallback_sources"?: [{ "paper_key": "...", "title"?: "...", "doi"?: "...",
///                                  "arxiv_id"?: "...", "url"?: "...", "bibtex"?: "..." }] }`.
/// Reuses F15's `writeup_bib` for BibTeX formatting and citekey preference.
pub fn handle_export_bibtex(state: &DesktopState, body: &[u8]) -> ApiResult {
    let val = parse_json_body(body)?;
    let raw_keys = val
        .get("paper_keys")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("`paper_keys` array is required"))?;
    if raw_keys.is_empty() {
        return Err(bad("`paper_keys` must contain at least one paper key"));
    }
    if raw_keys.len() > MAX_EXPORT_PAPERS {
        return Err(bad(format!(
            "`paper_keys` exceeds limit of {MAX_EXPORT_PAPERS} entries"
        )));
    }

    let mut keys = Vec::with_capacity(raw_keys.len());
    for item in raw_keys {
        let s = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| bad("each entry in `paper_keys` must be a non-empty string"))?;
        keys.push(PaperKey::parse(s).map_err(bad)?);
    }
    let fallback_map = parse_fallback_sources(&val)?;
    let lib = Library::open_readonly(&state.cfg.data_dir).map_err(internal)?;
    let mut used_keys = BTreeSet::new();
    let mut entries = Vec::with_capacity(keys.len());

    for key in &keys {
        let lib_detail = match lib.as_ref() {
            Some(l) => {
                let canonical = l
                    .resolve_key(key)
                    .map_err(internal)?
                    .unwrap_or_else(|| key.clone());
                l.get_paper(&canonical)
                    .map_err(internal)?
                    .map(|d| (canonical, d))
            }
            None => None,
        };
        if let (Some(l), Some((canonical, detail))) = (lib.as_ref(), lib_detail) {
            let version = detail
                .source_items
                .iter()
                .find(|it| it.ids.arxiv == detail.paper.ids.arxiv && it.version.is_some())
                .or_else(|| detail.source_items.iter().find(|it| it.version.is_some()))
                .and_then(|it| it.version.clone())
                .filter(|v| !v.trim().is_empty());
            let pref = PaperRef {
                key: canonical,
                version,
                ids: PaperIds {
                    arxiv: detail.paper.ids.arxiv.clone(),
                    doi: detail.paper.ids.doi.clone(),
                    inspire: detail.paper.ids.inspire.clone(),
                    s2: detail.paper.ids.s2.clone(),
                },
            };
            let entry = resolve_bib_entry(
                Some(l),
                &pref,
                &detail.paper.title,
                &detail.paper.authors,
                detail.paper.year,
                &mut used_keys,
            )
            .map_err(internal)?;
            entries.push(entry);
        } else if let Some(fb) = fallback_map.get(key.as_str()) {
            let entry = resolve_fallback_bib_entry(key, fb, &mut used_keys).map_err(internal)?;
            entries.push(entry);
        } else {
            return Err(not_found(format!("paper `{key}` not found in library")));
        }
    }

    let citekeys: Vec<String> = entries.iter().map(|e| e.cite_key.clone()).collect();
    let bibtex = render_bibtex(&entries);

    let output_path = val
        .get("output_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(dest) = output_path {
        let (canon_dest, bytes_written) = match lib.as_ref() {
            Some(l) => write_bibtex_export_atomic(l, Path::new(dest), &bibtex).map_err(bad)?,
            None => {
                let write_lib = Library::open_readwrite(&state.cfg.data_dir).map_err(internal)?;
                write_bibtex_export_atomic(&write_lib, Path::new(dest), &bibtex).map_err(bad)?
            }
        };
        return Ok((
            200,
            json!({
                "ok": true,
                "written": true,
                "output_path": portable_path_string(&canon_dest),
                "bytes_written": bytes_written,
                "count": citekeys.len(),
                "citekeys": citekeys,
                "bibtex": bibtex,
            }),
        ));
    }

    Ok((
        200,
        json!({
            "ok": true,
            "written": false,
            "count": citekeys.len(),
            "citekeys": citekeys,
            "bibtex": bibtex,
        }),
    ))
}

fn fallback_kandinsky_target(
    key: &PaperKey,
    raw_target: Option<&str>,
) -> Result<KandinskyCaptureTarget, (u16, String)> {
    if let Some(t) = raw_target {
        return validate_kandinsky_capture_target(t).map_err(bad);
    }
    if key.as_str().starts_with("arxiv:") || key.as_str().starts_with("doi:") {
        return validate_kandinsky_capture_target(key.as_str()).map_err(bad);
    }
    Err(not_found(format!("paper `{key}` not found in library")))
}

/// `POST /api/sources/send/kandinsky` with an explicit executable path (production always passes
/// `KANDINSKY_DEFAULT_BINARY`; tests may pass a self-compiled stub executable).
///
/// Body: `{ "paper_key"?: "arxiv:...", "target"?: "arXiv:...", "title"?: "...",
///          "mode"?: "deep_link" | "cli", "user_initiated"?: true }`.
pub fn handle_send_kandinsky_with_bin(
    state: &DesktopState,
    body: &[u8],
    kandinsky_bin: &Path,
) -> ApiResult {
    let val = parse_json_body(body)?;
    if val.get("user_initiated").and_then(Value::as_bool) != Some(true) {
        return Err(bad(
            "Send to Kandinsky is opt-in only and requires explicit `user_initiated: true` confirmation",
        ));
    }
    let mode = val
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("deep_link");
    if !matches!(mode, "deep_link" | "cli") {
        return Err(bad(format!(
            "invalid Kandinsky send mode `{mode}` (expected `deep_link` or `cli`)"
        )));
    }

    let explicit_title = val
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let raw_target = val
        .get("target")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let raw_key = val
        .get("paper_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (target, resolved_title) = if let Some(key_str) = raw_key {
        let key = PaperKey::parse(key_str).map_err(bad)?;
        match Library::open_readonly(&state.cfg.data_dir).map_err(internal)? {
            Some(lib) => match resolve_kandinsky_target_for_paper(&lib, &key) {
                Ok((validated, lib_title)) => {
                    let title = explicit_title
                        .or_else(|| (!lib_title.trim().is_empty()).then_some(lib_title));
                    (validated, title)
                }
                Err(e) if e.contains("not found") => {
                    (fallback_kandinsky_target(&key, raw_target)?, explicit_title)
                }
                Err(e) => match raw_target {
                    Some(t) => (validate_kandinsky_capture_target(t).map_err(bad)?, explicit_title),
                    None => return Err(bad(e)),
                },
            },
            None => (fallback_kandinsky_target(&key, raw_target)?, explicit_title),
        }
    } else if let Some(t) = raw_target {
        (validate_kandinsky_capture_target(t).map_err(bad)?, explicit_title)
    } else {
        return Err(bad("either `target` or `paper_key` is required"));
    };

    let deep_link = build_kandinsky_deep_link(&target, resolved_title.as_deref());
    let argv = build_kandinsky_capture_argv(&target);

    if mode == "cli" {
        let outcome = invoke_kandinsky_cli(kandinsky_bin, &target).map_err(|e| (502, e))?;
        let status = if outcome.success { 200 } else { 502 };
        return Ok((
            status,
            json!({
                "ok": outcome.success,
                "mode": "cli",
                "target": target.as_str(),
                "deep_link": deep_link,
                "argv": outcome.argv,
                "exit_code": outcome.exit_code,
                "stdout": outcome.stdout,
                "stderr": outcome.stderr,
            }),
        ));
    }

    Ok((
        200,
        json!({
            "ok": true,
            "mode": "deep_link",
            "target": target.as_str(),
            "deep_link": deep_link,
            "argv": argv,
        }),
    ))
}

#[cfg(test)]
mod qa20_tests {
    use super::*;
    use crate::auth::AuthGuard;
    use crate::chatgpt::ChatGptHub;
    use crate::sse::SseHub;
    use crate::DesktopConfig;
    use std::fs;
    use std::sync::Arc;
    use tempfile::TempDir;

    fn test_state(tmp: &TempDir) -> DesktopState {
        let cfg = DesktopConfig {
            port: 0,
            data_dir: tmp.path().join("data"),
            workspace_root: None,
            python: None,
            worker_script: None,
            api_base_override: None,
            literature_endpoints: research_tools::LiteratureEndpoints::default(),
            open_window: false,
            print_url_json: false,
            eval_timeout_s: 30,
            core_exe: None,
            claude_exe: None,
            agy_exe: None,
            codex_exe: None,
            connection_env: None,
            chatgpt_test: None,
        };
        let auth = AuthGuard::new(19_429).unwrap();
        let sse = Arc::new(SseHub::new());
        let chatgpt = ChatGptHub::new(&cfg).unwrap();
        DesktopState::new(cfg, auth, sse, chatgpt)
    }

    #[test]
    fn send_kandinsky_falls_back_when_library_missing_or_paper_absent() {
        let tmp = TempDir::new().unwrap();
        let state = test_state(&tmp);

        let body = serde_json::to_vec(&json!({
            "paper_key": "arxiv:2501.00042",
            "target": "arXiv:2501.00042v2",
            "title": "Oscillator Bounds",
            "mode": "deep_link",
            "user_initiated": true,
        }))
        .unwrap();
        let (code, res) = handle_sources_ext(&state, "POST", &["send", "kandinsky"], &HashMap::new(), &body).unwrap();
        assert_eq!(code, 200);
        assert_eq!(res["target"], json!("arXiv:2501.00042v2"));
        assert!(res["deep_link"].as_str().unwrap().starts_with("kandinsky://capture-paper?target=arXiv%3A2501.00042v2"));

        // Key-only arXiv fallback (no target) also works without library.db.
        let key_only = serde_json::to_vec(&json!({
            "paper_key": "doi:10.1103/physrev.47.777",
            "user_initiated": true,
        }))
        .unwrap();
        let (code2, res2) = handle_sources_ext(&state, "POST", &["send", "kandinsky"], &HashMap::new(), &key_only).unwrap();
        assert_eq!(code2, 200);
        assert_eq!(res2["target"], json!("doi:10.1103/physrev.47.777"));

        // Hostile target still rejected with 400.
        let bad_body = serde_json::to_vec(&json!({
            "paper_key": "arxiv:2501.00042",
            "target": "arXiv:2501.00042;id",
            "user_initiated": true,
        }))
        .unwrap();
        assert_eq!(
            handle_sources_ext(&state, "POST", &["send", "kandinsky"], &HashMap::new(), &bad_body).unwrap_err().0,
            400
        );
    }

    #[test]
    fn export_bibtex_falls_back_to_verified_fallback_sources_and_writes_atomically() {
        let tmp = TempDir::new().unwrap();
        let state = test_state(&tmp);
        let out_dir = tmp.path().join("exports");
        fs::create_dir_all(&out_dir).unwrap();
        let dest = out_dir.join("project.bib");

        let body = serde_json::to_vec(&json!({
            "paper_keys": ["arxiv:2501.00042", "doi:10.1103/physrev.47.777"],
            "output_path": dest.to_string_lossy(),
            "fallback_sources": [
                {
                    "paper_key": "arxiv:2501.00042",
                    "title": "Oscillator Bounds",
                    "arxiv_id": "2501.00042v2",
                    "bibtex": "@article{synth2025,\n  title = {Oscillator Bounds}\n}"
                },
                {
                    "paper_key": "doi:10.1103/physrev.47.777",
                    "title": "Synthetic EPR Note",
                    "doi": "10.1103/PhysRev.47.777"
                }
            ]
        }))
        .unwrap();
        let (code, res) = handle_sources_ext(&state, "POST", &["export", "bibtex"], &HashMap::new(), &body).unwrap();
        assert_eq!(code, 200);
        assert_eq!(res["written"], Value::Bool(true));
        assert_eq!(res["count"], json!(2));
        assert_eq!(res["citekeys"][0], json!("synth2025"));
        let disk = fs::read_to_string(&dest).unwrap();
        assert!(disk.contains("@article{synth2025,"), "{disk}");
        assert!(disk.contains("doi = {10.1103/physrev.47.777}"), "{disk}");

        // Without fallback_sources, missing key still returns 404.
        let missing = serde_json::to_vec(&json!({ "paper_keys": ["arxiv:2501.99999"] })).unwrap();
        assert_eq!(
            handle_sources_ext(&state, "POST", &["export", "bibtex"], &HashMap::new(), &missing).unwrap_err().0,
            404
        );
    }
}
