//! Deterministic, replayable cross-session project memory consolidation.
//!
//! `preview_project_memory_readonly()` obeys `H4` (zero writes/locks/dirs in `data_dir`).
//! `consolidate_project_memory()` reads the project and attached sessions' ledgers read-only,
//! filters superseded/stale records, deduplicates deterministically, and atomically writes
//! `projects/<id>/memory.md` and `projects/<id>/memory.json`.

use crate::projects::{get_project, validate_id, with_project, Project, ProjectItemKind};
use crate::routes_session::{internal, ApiResult};
use crate::state::{write_private_file, DesktopState};
use ledger::{sha256_hex, Event};
use research_tools::proof_dag::effective_verification_verdict;
use research_tools::solve_model::CheckOutcome;
use research_tools::solve_state::SolveState;
use research_tools::solve_status::Tier;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const PROJECTS_DIR: &str = "projects";
const MEMORY_MD_FILE: &str = "memory.md";
const MEMORY_JSON_FILE: &str = "memory.json";
const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_EXCERPT_CHARS: usize = 600;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryClaim {
    pub session_id: String,
    pub entry_id: String,
    pub seq: u64,
    pub status: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryCheckPass {
    pub session_id: String,
    pub check_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    pub claim_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemorySwarmItem {
    pub session_id: String,
    pub seq: u64,
    pub kind: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub witness: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryNoteItem {
    pub session_id: String,
    pub kind: String,
    pub text: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryLessonItem {
    pub session_id: String,
    pub lesson_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectMemorySnapshot {
    pub schema_version: u32,
    pub project_id: String,
    pub project_revision: u64,
    pub project_title: String,
    pub sessions_scanned: Vec<String>,
    pub sessions_missing_ledger: Vec<String>,
    pub accepted_claims: Vec<MemoryClaim>,
    pub passed_checks: Vec<MemoryCheckPass>,
    pub swarm_board: Vec<MemorySwarmItem>,
    pub notebook_results: Vec<MemoryNoteItem>,
    pub notebook_failed: Vec<MemoryNoteItem>,
    pub notebook_open: Vec<MemoryNoteItem>,
    pub supplied_lessons: Vec<MemoryLessonItem>,
    pub snapshot_sha256: String,
}

fn clip(s: &str, max: usize) -> String {
    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match clean.char_indices().nth(max) {
        Some((idx, _)) => format!("{}...", &clean[..idx]),
        None => clean,
    }
}

fn norm_key(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase()
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn memory_dir(root: &Path, project_id: &str) -> PathBuf {
    root.join(PROJECTS_DIR).join(project_id)
}

fn read_regular_bounded(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    let mut buf = String::new();
    fs::File::open(path).ok()?.take(MAX_READ_BYTES).read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn tier_memory_label(tier: Tier) -> Option<&'static str> {
    // R22 wording hygiene: never label ModelAgreed as "verified".
    match tier {
        Tier::Verified => Some("verified"),
        Tier::CheckedNumerically => Some("numerically_checked"),
        Tier::CheckedByYou => Some("checked_by_you"),
        Tier::ModelAgreed => Some("model_agreed"),
        Tier::ModelAgreedSameModel => Some("model_agreed_same_model"),
        _ => None,
    }
}

fn legacy_accepted_verdicts(events: &[Event]) -> BTreeMap<String, &'static str> {
    let mut out = BTreeMap::new();
    for ev in events.iter().filter(|e| e.kind == "proof.verification") {
        let Some(eid) = ev.payload.get("entry_id").and_then(Value::as_str) else { continue };
        let label = match effective_verification_verdict(&ev.payload) {
            Some("verified" | "pass" | "passed") => Some("verified"),
            Some("accepted" | "confirmed") => Some("accepted"),
            _ => None,
        };
        if let Some(l) = label {
            out.insert(eid.to_string(), l);
        }
    }
    out
}

#[derive(Default)]
struct NotebookBranch {
    id: u64,
    items: Vec<Value>,
}

/// Replay `solve.notebook` events matching `solve_notebook.rs` branch semantics.
fn active_notebook_items(events: &[Event]) -> Vec<Value> {
    let mut active = NotebookBranch::default();
    let mut shelves: BTreeMap<u64, NotebookBranch> = BTreeMap::new();
    for ev in events.iter().filter(|e| e.kind == "solve.notebook") {
        let p = &ev.payload;
        if p["branch"].as_u64() != Some(active.id) { continue; }
        let id = p["id"].as_u64().unwrap_or(0);
        match p["op"].as_str().unwrap_or("") {
            "save" | "algebra" => {
                let mut entry = p["entry"].clone();
                if !entry.is_object() { continue; }
                entry["id"] = json!(if id == 0 { ev.seq } else { id });
                if id == 0 {
                    active.items.push(entry);
                } else if let Some(row) = active.items.iter_mut().find(|v| v["id"] == id) {
                    *row = entry;
                }
            }
            "remove" => active.items.retain(|v| v["id"] != id),
            "fork" => {
                let prior = std::mem::take(&mut active);
                let items = p["history"].as_array().cloned().unwrap_or_else(|| prior.items.clone());
                active = NotebookBranch { id: ev.seq, items };
                shelves.insert(prior.id, prior);
            }
            "switch" => {
                if let Some(target) = shelves.remove(&id) {
                    let prior = std::mem::replace(&mut active, target);
                    shelves.insert(prior.id, prior);
                }
            }
            _ => {}
        }
    }
    active.items.into_iter().filter(|v| v["stale"] != true).collect()
}

fn push_unique_note(
    target: &mut Vec<MemoryNoteItem>,
    seen: &mut BTreeSet<String>,
    session_id: &str,
    kind: &str,
    raw_text: &str,
    source: &str,
) {
    let text = clip(raw_text, MAX_EXCERPT_CHARS);
    if !text.is_empty() && seen.insert(format!("{kind}:{}", norm_key(&text))) {
        target.push(MemoryNoteItem {
            session_id: session_id.to_string(),
            kind: kind.to_string(),
            text,
            source: source.to_string(),
        });
    }
}

fn build_snapshot(state: &DesktopState, project: &Project) -> Result<ProjectMemorySnapshot, (u16, String)> {
    let ledger = state.open_ledger_readonly().map_err(internal)?;
    let mut session_ids = project.session_ids.clone();
    session_ids.sort();
    session_ids.dedup();

    let (mut scanned, mut missing) = (Vec::new(), Vec::new());
    let (mut accepted_claims, mut passed_checks, mut swarm_board) = (Vec::new(), Vec::new(), Vec::new());
    let (mut nb_results, mut nb_failed, mut nb_open, mut supplied_lessons) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut seen_claims, mut seen_checks, mut seen_swarm) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let (mut seen_notes, mut seen_lessons) = (BTreeSet::new(), BTreeSet::new());

    for sid in &session_ids {
        let Some(ref ro) = ledger else { missing.push(sid.clone()); continue; };
        let Ok(events) = ro.read_session(sid) else { missing.push(sid.clone()); continue; };
        scanned.push(sid.clone());

        let folded = SolveState::from_events(&events);
        let legacy_verdicts = legacy_accepted_verdicts(&events);
        let active_ids: BTreeMap<&str, Option<&str>> = folded
            .active_entries()
            .into_iter()
            .map(|e| (e.entry_id.as_str(), e.claim_sha256.as_deref()))
            .collect();

        for entry in folded.active_entries() {
            let status = folded
                .tier(&entry.entry_id)
                .and_then(|t| tier_memory_label(t.effective))
                .or_else(|| legacy_verdicts.get(&entry.entry_id).copied());
            let Some(status) = status else { continue; };
            let summary = clip(&entry.summary, MAX_EXCERPT_CHARS);
            if summary.is_empty() { continue; }
            let key = format!("{}|{}", entry.claim_sha256.as_deref().unwrap_or(""), norm_key(&summary));
            if seen_claims.insert(key) {
                accepted_claims.push(MemoryClaim {
                    session_id: sid.clone(),
                    entry_id: entry.entry_id.clone(),
                    seq: entry.seq,
                    status: status.to_string(),
                    summary,
                    latex: entry.latex.as_deref().map(|l| clip(l, MAX_EXCERPT_CHARS)),
                });
            }
        }

        for chk in &folded.checks {
            if chk.outcome != CheckOutcome::Pass { continue; }
            if let Some(eid) = chk.entry_id.as_deref() {
                let Some(active_sha) = active_ids.get(eid) else { continue; };
                if active_sha.is_some_and(|cur| cur != chk.claim_sha256) { continue; }
            }
            if seen_checks.insert(format!("{}|{}", chk.name, chk.claim_sha256)) {
                passed_checks.push(MemoryCheckPass {
                    session_id: sid.clone(),
                    check_id: chk.check_id.clone(),
                    name: chk.name.clone(),
                    entry_id: chk.entry_id.clone(),
                    claim_sha256: chk.claim_sha256.clone(),
                });
            }
        }

        for ev in &events {
            if ev.kind == "solve.swarm" {
                for row in ev.payload.get("board").and_then(Value::as_array).into_iter().flatten() {
                    let kind = row["kind"].as_str().unwrap_or("note");
                    let summary = clip(row["summary"].as_str().unwrap_or(""), MAX_EXCERPT_CHARS);
                    if summary.is_empty() { continue; }
                    let witness = row["equation_or_witness"].as_str().map(|w| clip(w, 240)).filter(|w| !w.is_empty());
                    let key = format!("{kind}|{}|{}", norm_key(&summary), witness.as_deref().map(norm_key).unwrap_or_default());
                    if seen_swarm.insert(key) {
                        swarm_board.push(MemorySwarmItem { session_id: sid.clone(), seq: ev.seq, kind: kind.into(), summary, witness });
                    }
                }
            } else if ev.kind == "lessons.supplied" {
                for lid in ev.payload.get("lesson_ids").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(s) = lid.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        if seen_lessons.insert(s.to_string()) {
                            supplied_lessons.push(MemoryLessonItem { session_id: sid.clone(), lesson_id: s.into() });
                        }
                    }
                }
            }
        }

        for item in active_notebook_items(&events) {
            let (kind, text) = (item["kind"].as_str().unwrap_or(""), item["text"].as_str().unwrap_or(""));
            match kind {
                "result" => push_unique_note(&mut nb_results, &mut seen_notes, sid, kind, text, "solve.notebook"),
                "failed" => push_unique_note(&mut nb_failed, &mut seen_notes, sid, kind, text, "solve.notebook"),
                "open" => push_unique_note(&mut nb_open, &mut seen_notes, sid, kind, text, "solve.notebook"),
                _ => {}
            }
        }
    }

    for item in &project.items {
        let sid = item.session_id.as_deref().unwrap_or("project");
        match item.kind {
            ProjectItemKind::Finding => push_unique_note(&mut nb_results, &mut seen_notes, sid, "result", &item.text, "project_item"),
            ProjectItemKind::FailedApproach => push_unique_note(&mut nb_failed, &mut seen_notes, sid, "failed", &item.text, "project_item"),
            ProjectItemKind::OpenQuestion => push_unique_note(&mut nb_open, &mut seen_notes, sid, "open", &item.text, "project_item"),
        }
    }

    let mut snap = ProjectMemorySnapshot {
        schema_version: 1,
        project_id: project.id.clone(),
        project_revision: project.revision,
        project_title: project.title.clone(),
        sessions_scanned: scanned,
        sessions_missing_ledger: missing,
        accepted_claims,
        passed_checks,
        swarm_board,
        notebook_results: nb_results,
        notebook_failed: nb_failed,
        notebook_open: nb_open,
        supplied_lessons,
        snapshot_sha256: String::new(),
    };
    snap.snapshot_sha256 = sha256_hex(&serde_json::to_vec(&snap).map_err(|e| internal(e.to_string()))?);
    Ok(snap)
}

fn render_memory_md(snap: &ProjectMemorySnapshot) -> String {
    let mut md = format!(
        "# Project Memory: {}\n\n- Project ID: `{}` (revision {})\n- Sessions scanned: {}\n- Snapshot SHA-256: `{}`\n",
        snap.project_title, snap.project_id, snap.project_revision, snap.sessions_scanned.len(), snap.snapshot_sha256
    );
    if !snap.sessions_missing_ledger.is_empty() {
        md.push_str(&format!("- Sessions without ledger: {}\n", snap.sessions_missing_ledger.join(", ")));
    }
    md.push_str("\n## Accepted & Checked Proof Entries\n");
    if snap.accepted_claims.is_empty() { md.push_str("- (none)\n"); }
    for c in &snap.accepted_claims {
        md.push_str(&format!("- `[{}]` ({}/{}) {}\n", c.status, c.session_id, c.entry_id, c.summary));
    }
    md.push_str("\n## Passed Computation Checks\n");
    if snap.passed_checks.is_empty() { md.push_str("- (none)\n"); }
    for c in &snap.passed_checks {
        md.push_str(&format!("- `{}` ({}/{}) sha256=`{}`\n", c.name, c.session_id, c.entry_id.as_deref().unwrap_or("-"), &c.claim_sha256[..c.claim_sha256.len().min(12)]));
    }
    md.push_str("\n## Swarm Board Findings\n");
    if snap.swarm_board.is_empty() { md.push_str("- (none)\n"); }
    for s in &snap.swarm_board {
        match &s.witness {
            Some(w) => md.push_str(&format!("- `[{}]` ({}) {} — `{}`\n", s.kind, s.session_id, s.summary, w)),
            None => md.push_str(&format!("- `[{}]` ({}) {}\n", s.kind, s.session_id, s.summary)),
        }
    }
    for (title, rows) in [("Results", &snap.notebook_results), ("Failed Approaches", &snap.notebook_failed), ("Open Questions", &snap.notebook_open)] {
        md.push_str(&format!("\n## {title}\n"));
        if rows.is_empty() { md.push_str("- (none)\n"); }
        for r in rows { md.push_str(&format!("- ({}, {}) {}\n", r.session_id, r.source, r.text)); }
    }
    if !snap.supplied_lessons.is_empty() {
        md.push_str("\n## Supplied Lessons (Ledger-Frozen IDs)\n");
        for l in &snap.supplied_lessons { md.push_str(&format!("- `{}` ({})\n", l.lesson_id, l.session_id)); }
    }
    md
}

/// Consolidate cross-session memory deterministically and write `memory.md` + `memory.json` atomically.
pub fn consolidate_project_memory(state: &DesktopState, project_id: &str) -> Result<(String, ProjectMemorySnapshot), (u16, String)> {
    with_project(state, project_id, |root, project| {
        let snap = build_snapshot(state, project)?;
        let md = render_memory_md(&snap);
        let dir = memory_dir(root, &project.id);
        if is_symlink(&root.join(PROJECTS_DIR)) || is_symlink(&dir) {
            return Err(internal("refusing to write project memory through symlink"));
        }
        fs::create_dir_all(&dir).map_err(|e| internal(format!("failed to create project memory dir: {e}")))?;
        let (md_path, json_path) = (dir.join(MEMORY_MD_FILE), dir.join(MEMORY_JSON_FILE));
        if is_symlink(&md_path) || is_symlink(&json_path) {
            return Err(internal("refusing to overwrite project memory symlink"));
        }
        let pid = std::process::id();
        let json_bytes = serde_json::to_vec_pretty(&snap).map_err(|e| internal(e.to_string()))?;
        write_private_file(&dir.join(format!(".{MEMORY_MD_FILE}.{pid}.tmp")), &md_path, md.as_bytes()).map_err(internal)?;
        write_private_file(&dir.join(format!(".{MEMORY_JSON_FILE}.{pid}.tmp")), &json_path, &json_bytes).map_err(internal)?;
        Ok((md, snap))
    })
}

/// Read previously consolidated project memory without creating any file, lock, or directory (`H4`).
pub fn preview_project_memory_readonly(state: &DesktopState, project_id: &str) -> Result<Option<Value>, (u16, String)> {
    validate_id(project_id)?;
    let _project = get_project(state, project_id)?;
    if !state.cfg.data_dir.is_dir() { return Ok(None); }
    let root = state.cfg.data_dir.canonicalize().map_err(|e| internal(e.to_string()))?;
    let dir = memory_dir(&root, project_id);
    if is_symlink(&root.join(PROJECTS_DIR)) || is_symlink(&dir) { return Ok(None); }
    let Some(memory_md) = read_regular_bounded(&dir.join(MEMORY_MD_FILE)) else { return Ok(None); };
    let snapshot: Option<Value> = read_regular_bounded(&dir.join(MEMORY_JSON_FILE)).and_then(|s| serde_json::from_str(&s).ok());
    Ok(Some(json!({ "project_id": project_id, "memory_md": memory_md, "memory_snapshot": snapshot })))
}

/// Auto-consolidate project memory if `session_id` is linked to a project (best-effort).
pub fn maybe_auto_consolidate_for_session(state: &DesktopState, session_id: &str) {
    if let Ok(Some(project)) = crate::projects::project_for_session(state, session_id) {
        let _ = consolidate_project_memory(state, &project.id);
    }
}

/// `POST /api/projects/{id}/consolidate-memory`
pub(crate) fn handle_consolidate(state: &DesktopState, id: &str) -> ApiResult {
    let (memory_md, snapshot) = consolidate_project_memory(state, id)?;
    Ok((200, json!({ "ok": true, "project_id": snapshot.project_id, "memory_md": memory_md, "memory_snapshot": snapshot })))
}

/// `GET /api/projects/{id}/memory` (`H4` read-only: zero disk writes).
pub(crate) fn handle_get_memory(state: &DesktopState, id: &str) -> ApiResult {
    let preview = preview_project_memory_readonly(state, id)?;
    Ok((200, json!({
        "project_id": id,
        "consolidated": preview.is_some(),
        "memory_md": preview.as_ref().and_then(|v| v.get("memory_md").cloned()).unwrap_or(Value::Null),
        "memory_snapshot": preview.as_ref().and_then(|v| v.get("memory_snapshot").cloned()).unwrap_or(Value::Null),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthGuard;
    use crate::projects::{attach_session, handle_create};
    use crate::sse::SseHub;
    use crate::state::SessionMeta;
    use crate::DesktopConfig;

    fn test_state(dir: &Path) -> DesktopState {
        let cfg = DesktopConfig {
            port: 0, data_dir: dir.to_path_buf(), workspace_root: None, python: None, worker_script: None,
            api_base_override: None, literature_endpoints: research_tools::LiteratureEndpoints::default(),
            open_window: false, print_url_json: false, eval_timeout_s: 30,
            core_exe: None, claude_exe: None, agy_exe: None, codex_exe: None,
            connection_env: Some(std::collections::BTreeMap::new()), chatgpt_test: None,
        };
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt)
    }

    #[test]
    fn consolidate_filters_stale_dedups_replays_deterministically_and_get_is_readonly() {
        let tmp = tempfile::tempdir().unwrap();
        let st = test_state(tmp.path());
        let (_, proj) = handle_create(&st, br#"{"title":"Majorana Notes"}"#).unwrap();
        let pid = proj["id"].as_str().unwrap().to_string();
        assert!(preview_project_memory_readonly(&st, &pid).unwrap().is_none());
        assert!(!tmp.path().join("projects").exists());

        let ledger = st.open_ledger().unwrap();
        for sid in ["s-one", "s-two"] {
            st.save_meta(&SessionMeta { id: sid.into(), title: sid.into(), ..Default::default() }).unwrap();
            attach_session(&st, &pid, sid).unwrap();
        }
        ledger.append_with_hash("s-one", "proof.entry", 1, &json!({ "entry_id": "e1", "entry_type": "lemma", "summary": "Parity commutes with H", "details": "d" })).unwrap();
        ledger.append_with_hash("s-one", "proof.verification", 1, &json!({ "entry_id": "e1", "verdict": "verified" })).unwrap();
        ledger.append_with_hash("s-one", "proof.entry", 1, &json!({ "entry_id": "e-old", "entry_type": "lemma", "summary": "Old superseded claim", "details": "d" })).unwrap();
        ledger.append_with_hash("s-one", "proof.verification", 1, &json!({ "entry_id": "e-old", "verdict": "verified" })).unwrap();
        ledger.append_with_hash("s-one", "proof.supersede", 1, &json!({ "entry_id": "e-old", "replaced_by": "e1" })).unwrap();
        ledger.append_with_hash("s-one", "solve.check", 1, &json!({
            "check_id": "c1", "claim_sha256": "abc123", "claim_index": 0, "entry_id": "e1", "math_sha256": "m1",
            "name": "sympy_diff_zero", "registry_sha256": "r1", "outcome": "pass", "asked_by": "host",
            "receipt": { "call_id": "k1", "result_seq": 1 }, "evidence_sha256": "ev1"
        })).unwrap();
        ledger.append_with_hash("s-one", "solve.check", 1, &json!({
            "check_id": "c-stale", "claim_sha256": "oldsha", "claim_index": 0, "entry_id": "e-old", "math_sha256": "m1",
            "name": "stale_check", "registry_sha256": "r1", "outcome": "pass", "asked_by": "host",
            "receipt": { "call_id": "k2", "result_seq": 2 }, "evidence_sha256": "ev2"
        })).unwrap();
        for sid in ["s-one", "s-two"] {
            ledger.append_with_hash(sid, "solve.swarm", 1, &json!({
                "problem": "Gap", "branches": [],
                "board": [{ "kind": "lemma", "summary": "Majorana zero mode protected", "equation_or_witness": "P^2=1" }]
            })).unwrap();
            ledger.append_with_hash(sid, "solve.notebook", 1, &json!({
                "op": "save", "branch": 0, "id": 0, "entry": { "kind": "result", "text": "Confirmed gap at t=0" }
            })).unwrap();
        }
        ledger.append_with_hash("s-one", "solve.notebook", 1, &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "failed", "text": "Naive ansatz broke parity" } })).unwrap();
        ledger.append_with_hash("s-one", "solve.notebook", 1, &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "open", "text": "Finite-size scaling?", "stale": true } })).unwrap();
        ledger.append_with_hash("s-one", "solve.notebook", 1, &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "open", "text": "Check disorder robustness" } })).unwrap();
        ledger.append_with_hash("s-two", "lessons.supplied", 1, &json!({ "run_id": "r1", "lesson_ids": ["L-42"] })).unwrap();

        let (md1, snap1) = consolidate_project_memory(&st, &pid).unwrap();
        let (md2, snap2) = consolidate_project_memory(&st, &pid).unwrap();
        assert_eq!(md1, md2);
        assert_eq!(snap1.snapshot_sha256, snap2.snapshot_sha256);
        assert_eq!(snap1.accepted_claims.len(), 1);
        assert_eq!(snap1.accepted_claims[0].entry_id, "e1");
        assert_eq!(snap1.passed_checks.len(), 1);
        assert_eq!(snap1.passed_checks[0].name, "sympy_diff_zero");
        assert_eq!(snap1.swarm_board.len(), 1);
        assert_eq!(snap1.notebook_results.len(), 1);
        assert_eq!(snap1.notebook_failed.len(), 1);
        assert_eq!(snap1.notebook_open.len(), 1);
        assert_eq!(snap1.notebook_open[0].text, "Check disorder robustness");
        assert_eq!(snap1.supplied_lessons.len(), 1);
        assert!(md1.contains("Parity commutes with H") && !md1.contains("Old superseded claim"));
        assert_eq!(preview_project_memory_readonly(&st, &pid).unwrap().unwrap()["memory_md"].as_str(), Some(md1.as_str()));
    }
}
