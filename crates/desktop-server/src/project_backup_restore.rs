//! Portable project backup validation and restore extracted from `project_backup.rs`.
use super::super::{conflict, ApiResult, ProjectStore, Result, MAX_PROJECTS};
use super::{
    checked_path, components, invalid, is_digest, read_limited, recorded_sources, reserve_sessions,
    storage, Manifest, Objects, FORMAT, MAX_ARCHIVE, MAX_CONTENT, MAX_ENTRIES,
};
use crate::state::DesktopState;
use crate::{experiments, validation_plans};
use ledger::{sha256_hex, Ledger};
use research_tools::{session_activity, validate_session_id, WorkspaceSandbox};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Cursor;
use std::path::Path;

fn finish_restore(root: &Path, sessions: &[String], marker: &str) -> Result<()> {
    // Remove the project marker last. A crash during cleanup can retry the same archive.
    for name in sessions
        .iter()
        .map(|sid| session_activity::pending_name(sid))
        .chain([marker.to_owned()])
    {
        if let Some(path) = checked_path(root, &name)? {
            fs::remove_file(path).map_err(storage)?;
        }
    }
    Ok(())
}

fn unpack(body: &[u8]) -> Result<(Manifest, Objects)> {
    if body.len() > MAX_ARCHIVE {
        return Err(invalid("project backup exceeds 60 MiB"));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(body)).map_err(invalid)?;
    if archive.len() > MAX_ENTRIES {
        return Err(invalid("too many entries"));
    }
    let mut names = BTreeSet::new();
    let mut manifest = Vec::new();
    let mut checksum = Vec::new();
    let mut objects = Objects::default();
    let mut remaining = MAX_CONTENT;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(invalid)?;
        let name = file.name().map_err(invalid)?.into_owned();
        if !names.insert(name.clone()) {
            return Err(invalid("duplicate archive entry"));
        }
        if file.size() > remaining as u64 {
            return Err(invalid("expanded backup exceeds 256 MiB"));
        }
        let bytes = read_limited(&mut file, remaining)?;
        remaining -= bytes.len();
        match name.as_str() {
            "project.json" => manifest = bytes,
            "project.sha256" => checksum = bytes,
            _ => {
                let expected = name
                    .strip_prefix("objects/")
                    .filter(|s| is_digest(s))
                    .ok_or_else(|| invalid("unrecognized ZIP entry"))?;
                if objects.add(bytes)? != expected {
                    return Err(invalid("damaged backup object"));
                }
            }
        }
    }
    if checksum != sha256_hex(&manifest).as_bytes() {
        return Err(invalid("project manifest checksum mismatch"));
    }
    let data: Manifest = serde_json::from_slice(&manifest).map_err(invalid)?;
    if data.format != FORMAT {
        return Err(invalid("unsupported project backup version"));
    }
    Ok((data, objects))
}

fn validate(data: &Manifest, objects: &Objects) -> Result<()> {
    let project = &data.project;
    validate_session_id(&project.id).map_err(invalid)?;
    components(&project.id)?;
    if project.session_ids.len() > super::super::MAX_SESSIONS
        || project.items.len() > super::super::MAX_ITEMS
        || project.sources.len() > super::super::MAX_SOURCES
        || project.title.trim().is_empty()
        || project.title.chars().count() > 256
        || project.revision == 0
    {
        return Err(invalid("invalid project metadata"));
    }
    let ids: BTreeSet<_> = project.session_ids.iter().collect();
    if ids.len() != project.session_ids.len() || ids != data.sessions.keys().collect() {
        return Err(invalid("project and session IDs do not agree"));
    }
    if data
        .folders
        .keys()
        .any(|sid| !data.sessions.contains_key(sid))
    {
        return Err(invalid("folder assignment outside project"));
    }
    super::super::check_text(project.title.clone(), "title", 256)?;
    super::super::check_text(project.question.clone(), "question", 16_000)?;
    super::super::check_text(project.conventions.clone(), "conventions", 2000)?;
    let session_events = |id: Option<&str>| {
        id.and_then(|id| data.ledgers.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    };
    for item in &project.items {
        let ingested = item
            .source_id
            .as_deref()
            .filter(|id| !project.sources.iter().any(|paper| paper.id == *id));
        super::super::check_event_links(
            session_events(item.session_id.as_deref()),
            item.entry_id.as_deref(),
            ingested,
        )?;
    }
    for source in &project.sources {
        super::super::check_event_links(
            session_events(source.session_id.as_deref()),
            None,
            source.source_id.as_deref(),
        )?;
        if let Some(doi) = &source.doi {
            super::super::validated_doi(doi.clone())?;
        }
        if let Some(url) = &source.url {
            super::super::validated_url(url.clone())?;
        }
    }
    for sid in project
        .items
        .iter()
        .filter_map(|item| item.session_id.as_ref())
        .chain(
            project
                .sources
                .iter()
                .filter_map(|source| source.session_id.as_ref()),
        )
    {
        if !data.sessions.contains_key(sid) {
            return Err(invalid(
                "project note or source refers to another project's session",
            ));
        }
    }
    experiments::check_backup_anchors(&data.experiments, &data.ledgers)?;
    let mut allowed = BTreeMap::new();
    for (sid, meta) in &data.sessions {
        validate_session_id(sid).map_err(invalid)?;
        components(sid)?;
        if sid != &meta.id {
            return Err(invalid("session metadata ID mismatch"));
        }
        if meta.workspace_root.is_some() {
            return Err(invalid(
                "a portable backup cannot bind an external workspace folder",
            ));
        }
        if !meta.deleted {
            let events = data.ledgers.get(sid).map(Vec::as_slice).unwrap_or_default();
            for (path, expected) in recorded_sources(events)? {
                let rel = format!("sessions/{sid}/sources/{path}");
                if !data.files.contains_key(&rel) {
                    return Err(invalid("referenced source file is missing"));
                }
                allowed.insert(rel, expected);
            }
            for name in ["sidetalk.jsonl", "manuscript-drafts.json"] {
                allowed.insert(format!("sessions/{sid}/{name}"), None);
            }
        }
    }
    let mut case_names = BTreeSet::new();
    for (rel, hash) in &data.files {
        let expected = allowed
            .get(rel)
            .ok_or_else(|| invalid("unexpected session file"))?;
        if !case_names.insert(rel.to_lowercase())
            || !objects.bytes.contains_key(hash)
            || expected.as_ref().is_some_and(|expected| expected != hash)
        {
            return Err(invalid("damaged or ambiguous session file"));
        }
        if rel.ends_with("/manuscript-drafts.json") && rel.split('/').count() == 3 {
            crate::manuscript_drafts::validate_backup(&objects.bytes[hash])?;
        }
    }
    for key in data.ledgers.keys() {
        let sid = key.strip_prefix("sidetalk:").unwrap_or(key);
        if !data.sessions.contains_key(sid) {
            return Err(invalid("ledger belongs to a different project"));
        }
    }
    Ok(())
}

pub(crate) fn restore(state: &DesktopState, body: &[u8]) -> ApiResult {
    let (mut data, objects) = unpack(body)?;
    validate(&data, &objects)?;
    let mut store = ProjectStore::open(state)?;
    let id = &data.project.id;
    let marker_name = format!(".restore-{}.pending", sha256_hex(id.as_bytes()));
    let archive_hash = sha256_hex(body);
    let resuming = match checked_path(&store.root, &marker_name)? {
        Some(path) if fs::read(&path).map_err(storage)? == archive_hash.as_bytes() => true,
        Some(_) => {
            return Err(conflict(
                "An interrupted restore is waiting for its original backup file.",
            ))
        }
        None => false,
    };
    let _activity = reserve_sessions(
        &store.root,
        &data.project.session_ids,
        resuming.then_some(archive_hash.as_str()),
    )?;
    if let Some(existing) = store.projects.iter().find(|p| &p.id == id) {
        if resuming && existing == &data.project {
            finish_restore(&store.root, &data.project.session_ids, &marker_name)?;
            return Ok((
                200,
                json!({"id": id, "title": existing.title, "sessions": existing.session_ids.len()}),
            ));
        }
        return Err(conflict(
            "This project already exists. Restore into a separate data directory to keep both copies.",
        ));
    }
    if store.projects.len() >= MAX_PROJECTS {
        return Err(conflict("the project limit has been reached"));
    }
    let stage = tempfile::Builder::new()
        .prefix(".restore-")
        .tempdir_in(&store.root)
        .map_err(storage)?;
    let staged = Ledger::open_readwrite(stage.path()).map_err(storage)?;
    let mut refs = BTreeSet::new();
    for (hash, bytes) in &objects.bytes {
        if staged.put_blob(bytes).map_err(storage)? != *hash {
            return Err(invalid("object checksum mismatch"));
        }
    }
    staged.restore_sessions(&data.ledgers).map_err(invalid)?;
    for (sid, events) in &data.ledgers {
        if !events.is_empty() {
            refs.extend(staged.backup_session(sid).map_err(invalid)?.1);
        }
    }
    let file_hashes: BTreeSet<_> = data.files.values().collect();
    if objects
        .bytes
        .keys()
        .any(|h| !refs.contains(h) && !file_hashes.contains(h))
    {
        return Err(invalid("unreferenced backup object"));
    }

    // Materialize in a private tree before publishing anything. Workspace bindings and process grants
    // are local capabilities, so the restored session keeps only its scientific record and settings.
    for (sid, meta) in &mut data.sessions {
        meta.workspace_root = None;
        meta.workspace_detached = true;
        let parts = components(&format!("sessions/{sid}/meta.json"))?;
        WorkspaceSandbox::atomic_write_in_root(
            stage.path(),
            &parts,
            &serde_json::to_vec(meta).map_err(storage)?,
        )
        .map_err(storage)?;
    }
    let mut staged_file_hashes = data.files.clone();
    for (rel, hash) in &data.files {
        let portable;
        let bytes = if rel.ends_with("/manuscript-drafts.json") && rel.split('/').count() == 3 {
            // An older archive can still contain a machine-local workspace label.
            portable = crate::manuscript_drafts::portable_backup(&objects.bytes[hash])?;
            staged_file_hashes.insert(rel.clone(), sha256_hex(&portable));
            portable.as_slice()
        } else {
            objects.bytes[hash].as_slice()
        };
        WorkspaceSandbox::atomic_write_in_root(stage.path(), &components(rel)?, bytes)
            .map_err(storage)?;
    }
    experiments::restore_experiments(state, &data.project, &data.experiments, false)?;
    crate::session_folders::restore_members(state, &data.folders, false)?;
    validation_plans::restore_plans(
        &store.root,
        &data.project,
        &data.validation_plans,
        &staged,
        false,
    )?;
    let db = state.open_ledger_readwrite().map_err(storage)?;
    checked_path(&store.root, "sessions")?;
    let mut published_sessions = BTreeSet::new();
    for sid in &data.project.session_ids {
        if store.session_owner(sid).is_some()
            || crate::session_lifecycle::is_turn_running(state, sid)
        {
            return Err(conflict(format!(
                "Session {sid} already belongs to this installation."
            )));
        }
        let dest = checked_path(&store.root, &format!("sessions/{sid}"))?;
        if !resuming && dest.is_some() {
            return Err(conflict(format!("Session {sid} already exists.")));
        }
        for key in [sid.clone(), format!("sidetalk:{sid}")] {
            let rows = db.read_session(&key).map_err(storage)?;
            if !rows.is_empty() && (!resuming || data.ledgers.get(&key) != Some(&rows)) {
                return Err(conflict(format!(
                    "Session {sid} has existing research data."
                )));
            }
        }
        if resuming && dest.is_some() {
            published_sessions.insert(sid.clone());
            let meta = format!("sessions/{sid}/meta.json");
            let expected = serde_json::to_vec(&data.sessions[sid]).map_err(storage)?;
            let current = checked_path(&store.root, &meta)?
                .ok_or_else(|| conflict("existing session conflicts with restore"))?;
            if fs::read(current).map_err(storage)? != expected {
                return Err(conflict("restored session has since changed"));
            }
            for (rel, hash) in staged_file_hashes.range(format!("sessions/{sid}/")..) {
                if !rel.starts_with(&format!("sessions/{sid}/")) {
                    break;
                }
                let path = checked_path(&store.root, rel)?
                    .ok_or_else(|| conflict("restored files have since changed"))?;
                if sha256_hex(&read_limited(
                    fs::File::open(path).map_err(storage)?,
                    MAX_CONTENT,
                )?) != *hash
                {
                    return Err(conflict("restored files have since changed"));
                }
            }
        }
    }
    store.projects.push(data.project.clone());
    if serde_json::to_vec(&store.projects).map_err(storage)?.len() > super::super::MAX_STORE_BYTES
    {
        return Err(conflict("project storage size limit exceeded"));
    }
    // The shared project lock serializes publishers. The marker makes a process or disk interruption
    // retryable with the exact same validated archive. Existing sessions are never overwritten.
    if !resuming {
        WorkspaceSandbox::atomic_write_in_root(
            &store.root,
            std::slice::from_ref(&marker_name),
            archive_hash.as_bytes(),
        )
        .map_err(storage)?;
    }
    for sid in &data.project.session_ids {
        WorkspaceSandbox::atomic_write_in_root(
            &store.root,
            &[session_activity::pending_name(sid)],
            archive_hash.as_bytes(),
        )
        .map_err(storage)?;
    }
    for hash in refs {
        db.put_blob(&objects.bytes[&hash]).map_err(storage)?;
        db.get_blob(&hash).map_err(storage)?;
    }
    db.restore_sessions(&data.ledgers).map_err(invalid)?;
    fs::create_dir_all(store.root.join("sessions")).map_err(storage)?;
    for sid in data.sessions.keys() {
        let rel = format!("sessions/{sid}");
        if !published_sessions.contains(sid) {
            if checked_path(&store.root, &rel)?.is_some() {
                return Err(conflict(format!(
                    "Session {sid} was created during restore."
                )));
            }
            fs::rename(stage.path().join(&rel), store.root.join(&rel)).map_err(storage)?;
        }
    }
    experiments::restore_experiments(state, &data.project, &data.experiments, true)?;
    crate::session_folders::restore_members(state, &data.folders, true)?;
    validation_plans::restore_plans(
        &store.root,
        &data.project,
        &data.validation_plans,
        &staged,
        true,
    )?;
    store.save()?;
    finish_restore(&store.root, &data.project.session_ids, &marker_name)?;
    Ok((
        201,
        json!({"id": id, "title": data.project.title, "sessions": data.sessions.len()}),
    ))
}
