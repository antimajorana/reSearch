//! Portable, project-scoped backups. Payload files are content-addressed and never extracted by ZIP path.
#[path = "project_backup_restore.rs"]
mod restore;

pub(crate) use restore::restore;

use super::{
    bad, conflict, internal, with_project, with_project_readonly, ApiResult, Project, Result,
    SessionMeta,
};
use crate::state::DesktopState;
use crate::{experiments, validation_plans};
use ledger::{sha256_hex, Event};
use research_tools::{
    is_symlink_or_junction, sandbox::sanitize_rel_components, session_activity,
    validate_session_id,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

pub(crate) const MAX_ARCHIVE: usize = 60 * 1024 * 1024;
pub(super) const MAX_CONTENT: usize = 256 * 1024 * 1024;
pub(super) const MAX_ENTRIES: usize = 16384;
pub(super) const FORMAT: &str = "reSearch-project-v1";

pub(crate) struct Download {
    id: String,
    ready: std::time::Instant,
    bytes: Vec<u8>,
}

// Backups include private validation controls and conversations. The stream cookie alone
// cannot authorize one. A header-authenticated click mints a short-lived single-use ticket.
pub(crate) fn prepare_download(state: &DesktopState, id: &str) -> ApiResult {
    let bytes = export_with_locks(state, id, true)?;
    let mut pool = state
        .backup_downloads
        .lock()
        .map_err(|_| storage("backup downloads unavailable"))?;
    pool.retain(|_, d| d.ready.elapsed().as_secs() < 60);
    if pool.len() >= 4
        || pool.values().map(|v| v.bytes.len()).sum::<usize>() + bytes.len() > 2 * MAX_ARCHIVE
    {
        return Err(conflict(
            "Finish your pending backup downloads and try again.",
        ));
    }
    let ticket = tools::canon::random_hex(16);
    pool.insert(
        ticket.clone(),
        Download {
            id: id.to_owned(),
            ready: std::time::Instant::now(),
            bytes,
        },
    );
    Ok((200, json!({"ticket": ticket})))
}

pub(crate) fn take_download(state: &DesktopState, id: &str, ticket: &str) -> Result<Vec<u8>> {
    let mut pool = state
        .backup_downloads
        .lock()
        .map_err(|_| storage("backup downloads unavailable"))?;
    pool.retain(|_, d| d.ready.elapsed().as_secs() < 60);
    if pool.get(ticket).is_none_or(|d| d.id != id) {
        return Err((
            403,
            "Back up the project again to start a new download.".into(),
        ));
    }
    Ok(pool
        .remove(ticket)
        .expect("ticket checked under mutex")
        .bytes)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Manifest {
    pub(super) format: String,
    pub(super) project: Project,
    pub(super) sessions: BTreeMap<String, SessionMeta>,
    pub(super) ledgers: BTreeMap<String, Vec<Event>>,
    pub(super) files: BTreeMap<String, String>,
    pub(super) experiments: Vec<experiments::Experiment>,
    pub(super) validation_plans: Vec<validation_plans::StoredPlan>,
    #[serde(default)]
    pub(super) folders: BTreeMap<String, String>,
}

pub(super) fn invalid(error: impl std::fmt::Display) -> super::ApiError {
    bad(format!("Project backup: {error}"))
}
pub(super) fn storage(error: impl std::fmt::Display) -> super::ApiError {
    internal(format!("Project storage: {error}"))
}
pub(super) fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub(super) fn components(rel: &str) -> Result<Vec<String>> {
    let (parts, canonical) = sanitize_rel_components(rel, false).map_err(invalid)?;
    if canonical != rel
        || parts
            .iter()
            .any(|p| p.contains(['<', '>', '"', '|', '?', '*']))
    {
        return Err(invalid("invalid portable filename"));
    }
    Ok(parts)
}

// Check each component before reading any user-controlled sidecar.
pub(super) fn checked_path(root: &Path, rel: &str) -> Result<Option<PathBuf>> {
    let mut path = root.to_path_buf();
    for part in components(rel)? {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if is_symlink_or_junction(&path, &meta) => {
                return Err(invalid("linked files cannot be backed up or restored"))
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(storage(e)),
        }
    }
    Ok(Some(path))
}

pub(super) fn read_limited(file: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(invalid)?;
    if bytes.len() > limit {
        return Err(invalid("expanded backup exceeds the 256 MiB limit"));
    }
    Ok(bytes)
}

pub(super) fn recorded_sources(events: &[Event]) -> Result<BTreeMap<String, Option<String>>> {
    let mut files = BTreeMap::new();
    for event in events.iter().filter(|e| e.kind == "source.ingested") {
        let p = &event.payload;
        let paths = p["files"]
            .as_array()
            .into_iter()
            .flatten()
            .chain([&p["primary_path"], &p["assembled_path"]]);
        for path in paths.filter_map(|v| v.as_str()) {
            let parts = components(path)?;
            if parts.len() < 2 || Some(parts[0].as_str()) != p["source_id"].as_str() {
                return Err(invalid("source does not belong to its recorded source ID"));
            }
            let hash = p
                .get("files_sha256")
                .map(|hashes| {
                    hashes[path]
                        .as_str()
                        .filter(|s| is_digest(s))
                        .map(str::to_owned)
                        .ok_or_else(|| invalid("missing source digest"))
                })
                .transpose()?;
            files.insert(path.to_string(), hash);
        }
    }
    Ok(files)
}

#[derive(Default)]
pub(super) struct Objects {
    pub(super) bytes: BTreeMap<String, Vec<u8>>,
    pub(super) size: usize,
}

impl Objects {
    pub(super) fn add(&mut self, bytes: Vec<u8>) -> Result<String> {
        let hash = sha256_hex(&bytes);
        if !self.bytes.contains_key(&hash) {
            self.size += bytes.len();
            if self.size > MAX_CONTENT || self.bytes.len() + 3 > MAX_ENTRIES {
                return Err(invalid("project exceeds the backup size or entry limit"));
            }
            self.bytes.insert(hash.clone(), bytes);
        }
        Ok(hash)
    }
    fn file(&mut self, path: &Path) -> Result<String> {
        let file = fs::File::open(path).map_err(storage)?;
        self.add(read_limited(file, MAX_CONTENT)?)
    }
}

pub(crate) fn export(state: &DesktopState, id: &str) -> Result<Vec<u8>> {
    export_with_locks(state, id, false)
}

fn export_with_locks(state: &DesktopState, id: &str, create_locks: bool) -> Result<Vec<u8>> {
    let run = |root: &Path, project: &Project| -> Result<Vec<u8>> {
        let _activity = if create_locks {
            reserve_sessions(root, &project.session_ids, None)?
        } else {
            reserve_sessions_readonly(root, &project.session_ids)?
        };
        let _drafts = if create_locks {
            Some(crate::manuscript_drafts::lock_writes(state)?)
        } else {
            crate::manuscript_drafts::lock_writes_if_exists(state)?
        };
        let ledger = if create_locks {
            Some(state.open_ledger_readwrite().map_err(storage)?)
        } else {
            state.open_ledger_readonly().map_err(storage)?
        };
        let mut data = Manifest {
            format: FORMAT.into(),
            project: project.clone(),
            sessions: BTreeMap::new(),
            ledgers: BTreeMap::new(),
            files: BTreeMap::new(),
            experiments: experiments::backup_experiments(state, id)?,
            validation_plans: validation_plans::backup_plans(root, id)?,
            folders: crate::session_folders::backup_members(state, &project.session_ids)?,
        };
        let mut objects = Objects::default();
        for sid in &project.session_ids {
            validate_session_id(sid).map_err(invalid)?;
            if crate::session_lifecycle::is_turn_running(state, sid) {
                return Err(conflict(
                    "Wait for the project's active research turn to finish, then back up again.",
                ));
            }
            if let Some(ledger) = ledger.as_ref() {
                for key in [sid.clone(), format!("sidetalk:{sid}")] {
                    match ledger.backup_session(&key) {
                        Ok((events, hashes)) => {
                            for hash in hashes {
                                if !objects.bytes.contains_key(&hash) {
                                    objects.add(ledger.get_blob(&hash).map_err(storage)?)?;
                                }
                            }
                            data.ledgers.insert(key, events);
                        }
                        Err(ledger::Error::UnknownSession(_)) => (),
                        Err(e) => return Err(invalid(e)),
                    }
                }
            }
            let mut meta: SessionMeta =
                match checked_path(root, &format!("sessions/{sid}/meta.json"))? {
                    Some(path) => serde_json::from_slice(&read_limited(
                        fs::File::open(path).map_err(storage)?,
                        MAX_CONTENT,
                    )?)
                    .map_err(invalid)?,
                    None => SessionMeta {
                        id: sid.clone(),
                        title: sid.clone(),
                        deleted: !data.ledgers.contains_key(sid),
                        ..Default::default()
                    },
                };
            meta.workspace_root = None;
            meta.workspace_detached = true;
            if !meta.deleted {
                let rows = data.ledgers.get(sid).map(Vec::as_slice).unwrap_or_default();
                for (path, expected) in recorded_sources(rows)? {
                    let rel = format!("sessions/{sid}/sources/{path}");
                    let file = checked_path(root, &rel)?
                        .ok_or_else(|| invalid(format!("missing recorded source {path}")))?;
                    let hash = objects.file(&file)?;
                    if expected.is_some_and(|h| h != hash) {
                        return Err(invalid(format!("source changed: {path}")));
                    }
                    data.files.insert(rel, hash);
                }
                for name in ["sidetalk.jsonl", "manuscript-drafts.json"] {
                    let rel = format!("sessions/{sid}/{name}");
                    if let Some(path) = checked_path(root, &rel)? {
                        let hash = if name == "manuscript-drafts.json" {
                            let bytes =
                                read_limited(fs::File::open(&path).map_err(storage)?, MAX_CONTENT)?;
                            objects.add(crate::manuscript_drafts::portable_backup(&bytes)?)?
                        } else {
                            objects.file(&path)?
                        };
                        data.files.insert(rel, hash);
                    }
                }
            }
            data.sessions.insert(sid.clone(), meta);
        }
        let manifest = serde_json::to_vec(&data).map_err(storage)?;
        if manifest.len() + objects.size > MAX_CONTENT {
            return Err(invalid("expanded backup exceeds 256 MiB"));
        }
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file("project.json", options)
            .map_err(storage)?;
        archive.write_all(&manifest).map_err(storage)?;
        archive
            .start_file("project.sha256", options)
            .map_err(storage)?;
        archive
            .write_all(sha256_hex(&manifest).as_bytes())
            .map_err(storage)?;
        for (hash, bytes) in objects.bytes {
            archive
                .start_file(format!("objects/{hash}"), options)
                .map_err(storage)?;
            archive.write_all(&bytes).map_err(storage)?;
        }
        let bytes = archive.finish().map_err(storage)?.into_inner();
        if bytes.len() > MAX_ARCHIVE {
            return Err(invalid("compressed project backup exceeds 60 MiB"));
        }
        Ok(bytes)
    };
    if create_locks {
        with_project(state, id, run)
    } else {
        with_project_readonly(state, id, run)
    }
}

// Inspect existing activity locks and markers without creating files on read-only export.
fn reserve_sessions_readonly(root: &Path, sessions: &[String]) -> Result<Vec<fs::File>> {
    let mut guards = Vec::with_capacity(sessions.len());
    for sid in sessions {
        validate_session_id(sid).map_err(invalid)?;
        if let Some(path) = checked_path(root, &format!(".session-activity-{sid}.lock"))? {
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .map_err(storage)?;
            file.try_lock().map_err(|e| match e {
                std::fs::TryLockError::WouldBlock => conflict(format!(
                    "Session {sid} is busy. Wait for its turn, backup or restore to finish."
                )),
                std::fs::TryLockError::Error(err) => storage(err),
            })?;
            guards.push(file);
        }
        check_session_markers(root, sid, None)?;
    }
    Ok(guards)
}

fn check_session_markers(root: &Path, sid: &str, resume: Option<&str>) -> Result<()> {
    if let Some(path) = checked_path(root, &session_activity::pending_name(sid))? {
        let pending = fs::read(path).map_err(storage)?;
        if Some(pending.as_slice()) != resume.map(str::as_bytes) {
            return Err(conflict(
                "Finish the interrupted restore with its original backup file.",
            ));
        }
    }
    // Older standalone CLI processes did not take the reservation.
    if let Some(path) = checked_path(root, &format!("sessions/{sid}/.active.lock"))? {
        let pid = fs::read_to_string(&path).map_err(storage)?;
        if pid
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|pid| *pid > 0)
            .is_none_or(|pid| pid == std::process::id())
            || cli_route::recorder::locked_by_other_live_process(
                path.parent().expect("session directory"),
            )
        {
            return Err(conflict(format!(
                "Wait for the active CLI turn in session {sid} to finish."
            )));
        }
    }
    Ok(())
}

// The same file locks are held by desktop solver/review/Explain turns and CLI run/resume.
// On a crash, the per-session pending marker keeps a partially published session quiescent.
pub(super) fn reserve_sessions(
    root: &Path,
    sessions: &[String],
    resume: Option<&str>,
) -> Result<Vec<fs::File>> {
    let mut guards = Vec::with_capacity(sessions.len());
    for sid in sessions {
        let guard = session_activity::reserve_backup(root, sid).map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                conflict(e.to_string())
            } else {
                storage(e)
            }
        })?;
        check_session_markers(root, sid, resume)?;
        guards.push(guard);
    }
    Ok(guards)
}
