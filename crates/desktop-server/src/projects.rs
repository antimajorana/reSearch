//! Local research projects and their user-maintained records.

#[path = "project_backup.rs"]
pub(crate) mod backup;
#[path = "projects_ext.rs"]
mod ext;
pub(crate) use ext::{
    export_bibtex, handle_add_item, handle_add_source, handle_delete_item, handle_delete_source,
};
use ext::{validated_doi, validated_url};

use crate::routes_session::{bad, conflict, internal, not_found, parse_json_body, ApiResult};
use crate::state::{DesktopState, SessionMeta};
use ledger::Event;
use research_tools::{validate_session_id, WorkspaceSandbox};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use tools::canon::random_hex;

const STORE_FILE: &str = "projects.json";
const MAX_STORE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PROJECTS: usize = 128;
pub(crate) const MAX_SESSIONS: usize = 1024;
pub(crate) const MAX_ITEMS: usize = 256;
pub(crate) const MAX_SOURCES: usize = 256;

pub(crate) type ApiError = (u16, String);
type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Project {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) question: String,
    pub(crate) conventions: String,
    pub(crate) revision: u64,
    pub(crate) session_ids: Vec<String>,
    pub(crate) items: Vec<ProjectItem>,
    pub(crate) sources: Vec<ProjectSource>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectItemKind {
    Finding,
    OpenQuestion,
    FailedApproach,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ProjectItem {
    pub(crate) id: String,
    pub(crate) kind: ProjectItemKind,
    pub(crate) text: String,
    pub(crate) session_id: Option<String>,
    pub(crate) entry_id: Option<String>,
    pub(crate) source_id: Option<String>,
    pub(crate) location: Option<String>,
    pub(crate) quote: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub(crate) struct ProjectSource {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) revision: u64,
    pub(crate) title: String,
    pub(crate) url: Option<String>,
    pub(crate) doi: Option<String>,
    pub(crate) bibtex: Option<String>,
    pub(crate) notes: Option<String>,
    pub(crate) location: Option<String>,
    pub(crate) quote: Option<String>,
    pub(crate) session_id: Option<String>,
    pub(crate) source_id: Option<String>,
}

struct ProjectStore {
    _lock: File,
    root: PathBuf,
    projects: Vec<Project>,
}

impl ProjectStore {
    fn open(state: &DesktopState) -> Result<Self> {
        fs::create_dir_all(&state.cfg.data_dir).map_err(io_error)?;
        let root = state.cfg.data_dir.canonicalize().map_err(io_error)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("projects.lock"))
            .map_err(io_error)?;
        lock.lock().map_err(io_error)?;
        let projects = read_projects(&root)?;
        Ok(Self {
            _lock: lock,
            root,
            projects,
        })
    }

    fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec(&self.projects).map_err(|e| internal(e.to_string()))?;
        if bytes.len() > MAX_STORE_BYTES {
            return Err(conflict("the project store has reached its size limit"));
        }
        WorkspaceSandbox::atomic_write_in_root(&self.root, &[STORE_FILE.into()], &bytes)
            .map_err(|e| internal(format!("could not save projects: {e}")))?;
        #[cfg(unix)]
        let _ = File::open(&self.root).and_then(|directory| directory.sync_all());
        Ok(())
    }

    fn project_index(&self, id: &str) -> Result<usize> {
        self.projects
            .iter()
            .position(|project| project.id == id)
            .ok_or_else(|| not_found(format!("project `{id}` not found")))
    }

    fn session_owner(&self, session_id: &str) -> Option<&Project> {
        self.projects.iter().find(|project| {
            project
                .session_ids
                .iter()
                .any(|session| session == session_id)
        })
    }

    fn link_session(&mut self, index: usize, session_id: &str) -> Result<()> {
        let project = &mut self.projects[index];
        if project.session_ids.len() >= MAX_SESSIONS {
            return Err(conflict("the project has reached its session limit"));
        }
        project.session_ids.push(session_id.to_string());
        revise(project)
    }
}

fn io_error(error: io::Error) -> ApiError {
    internal(format!("project storage: {error}"))
}

fn read_projects(root: &Path) -> Result<Vec<Project>> {
    let file = match File::open(root.join(STORE_FILE)) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(io_error(err)),
    };
    let mut bytes = Vec::new();
    file.take((MAX_STORE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(internal("the project store exceeds its size limit"));
    }
    serde_json::from_slice(&bytes).map_err(|e| internal(format!("could not read projects: {e}")))
}

pub(crate) fn validate_id(id: &str) -> Result<()> {
    validate_session_id(id).map_err(|e| bad(e.to_string()))
}

pub(crate) fn read_body<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_value(parse_json_body(body)?)
        .map_err(|e| bad(format!("invalid project request: {e}")))
}

pub(crate) fn project_res(status: u16, project: Project) -> ApiResult {
    Ok((status, json!(project)))
}

fn read_projects_readonly(state: &DesktopState) -> Result<Vec<Project>> {
    if !state.cfg.data_dir.is_dir() {
        return Ok(Vec::new());
    }
    let root = state.cfg.data_dir.canonicalize().map_err(io_error)?;
    read_projects(&root)
}

pub(crate) fn list_projects(state: &DesktopState) -> Result<Vec<Project>> {
    read_projects_readonly(state)
}

pub(crate) fn load_project(state: &DesktopState, id: &str) -> Result<Option<Project>> {
    validate_id(id)?;
    Ok(read_projects_readonly(state)?
        .into_iter()
        .find(|project| project.id == id))
}

pub(crate) fn project_for_session(
    state: &DesktopState,
    session_id: &str,
) -> Result<Option<Project>> {
    validate_id(session_id)?;
    Ok(read_projects_readonly(state)?.into_iter().find(|project| {
        project
            .session_ids
            .iter()
            .any(|session| session == session_id)
    }))
}

pub(crate) fn get_project(state: &DesktopState, id: &str) -> Result<Project> {
    load_project(state, id)?.ok_or_else(|| not_found(format!("project `{id}` not found")))
}

/// Inspect a project read-only without creating `projects.lock` or mutating `data_dir`.
pub(crate) fn with_project_readonly<T>(
    state: &DesktopState,
    id: &str,
    action: impl FnOnce(&Path, &Project) -> Result<T>,
) -> Result<T> {
    validate_id(id)?;
    let project = get_project(state, id)?;
    let root = state.cfg.data_dir.canonicalize().map_err(io_error)?;
    action(&root, &project)
}

/// Hold the shared project lock while reading or updating local project adjuncts.
pub(crate) fn with_project<T>(
    state: &DesktopState,
    id: &str,
    action: impl FnOnce(&Path, &Project) -> Result<T>,
) -> Result<T> {
    validate_id(id)?;
    let store = ProjectStore::open(state)?;
    let index = store.project_index(id)?;
    action(&store.root, &store.projects[index])
}

fn revise(project: &mut Project) -> Result<()> {
    project.revision = project
        .revision
        .checked_add(1)
        .ok_or_else(|| conflict("the project revision counter is exhausted"))?;
    Ok(())
}

pub(crate) fn edit_project(
    state: &DesktopState,
    id: &str,
    edit: impl FnOnce(&mut Project) -> Result<()>,
) -> Result<Project> {
    validate_id(id)?;
    let mut store = ProjectStore::open(state)?;
    let index = store.project_index(id)?;
    let mut project = store.projects[index].clone();
    edit(&mut project)?;
    if project != store.projects[index] {
        revise(&mut project)?;
        store.projects[index] = project.clone();
        store.save()?;
    }
    Ok(project)
}

pub(crate) fn attach_session(state: &DesktopState, id: &str, session_id: &str) -> Result<Project> {
    validate_id(id)?;
    validate_id(session_id)?;
    let mut store = ProjectStore::open(state)?;
    let index = store.project_index(id)?;
    if !state.session_exists(session_id).map_err(internal)? {
        return Err(not_found(format!("session `{session_id}` not found")));
    }
    if let Some(owner) = store.session_owner(session_id) {
        if owner.id == id {
            return Ok(owner.clone());
        }
        return Err(conflict(format!(
            "session `{session_id}` already belongs to project `{}`",
            owner.id
        )));
    }
    store.link_session(index, session_id)?;
    store.save()?;
    Ok(store.projects[index].clone())
}

pub(crate) fn save_new_session(
    state: &DesktopState,
    meta: &SessionMeta,
    project_id: Option<&str>,
) -> Result<()> {
    // Serialize creation with other creators and with project attach. In particular a
    // competing request for the same ID must never roll back a session it did not create.
    let mut store = ProjectStore::open(state)?;
    if state.session_restore_pending(&meta.id).map_err(internal)? {
        return Err(conflict("Finish the interrupted project restore before reusing this session."));
    }
    if state.session_exists(&meta.id).map_err(internal)? {
        return Err(conflict(format!("session `{}` already exists", meta.id)));
    }
    if store.session_owner(&meta.id).is_some() {
        return Err(conflict(format!(
            "session `{}` is retained in a project",
            meta.id
        )));
    }
    if let Some(project_id) = project_id {
        validate_id(project_id)?;
        let index = store.project_index(project_id)?;
        store.link_session(index, &meta.id)?;
    }
    state.save_meta(meta).map_err(internal)?;
    if project_id.is_some() {
        if let Err(error) = store.save() {
            let tombstone = SessionMeta {
                deleted: true,
                ..meta.clone()
            };
            state.save_meta(&tombstone).map_err(internal)?;
            return Err(error);
        }
    }
    Ok(())
}

pub(crate) fn check_text(value: String, field: &str, max: usize) -> Result<String> {
    let value = value.trim();
    if value.chars().count() > max {
        return Err(bad(format!(
            "{field} must contain at most {max} characters"
        )));
    }
    if value
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
    {
        return Err(bad(format!("{field} contains control characters")));
    }
    Ok(value.to_string())
}

pub(crate) fn clear_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

pub(crate) fn required(value: String, field: &str) -> Result<String> {
    clear_empty(value).ok_or_else(|| bad(format!("{field} is required")))
}

pub(crate) fn check_optional(value: Option<String>, field: &str, max: usize) -> Result<Option<String>> {
    value.map(|text| check_text(text, field, max)).transpose()
}

pub(crate) fn check_reference(id: Option<&str>) -> Result<()> {
    if let Some(id) = id {
        validate_id(id)?;
    }
    Ok(())
}

pub(crate) fn check_backlinks(
    state: &DesktopState,
    project: &Project,
    session_id: Option<&str>,
    entry_id: Option<&str>,
    source_id: Option<&str>,
) -> Result<()> {
    let session_events = if let Some(session) = session_id {
        if !project.session_ids.iter().any(|id| id == session)
            || !state.session_exists(session).map_err(internal)?
        {
            return Err(bad(format!(
                "session `{session}` must belong to this project"
            )));
        }
        if entry_id.is_some() || source_id.is_some() {
            state
                .open_ledger_readonly()
                .map_err(internal)?
                .ok_or_else(|| bad(format!("session `{session}` has no recorded ledger")))?
                .read_verified_session(session)
                .map_err(|e| {
                    bad(format!(
                        "could not verify backlinks in session `{session}`: {e}"
                    ))
                })?
                .1
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    check_event_links(&session_events, entry_id, source_id)
}

fn check_event_links(session_events: &[Event], entry_id: Option<&str>, source_id: Option<&str>) -> Result<()> {
    let has = |events: &[Event], kind: &str, field: &str, id: &str| {
        events
            .iter()
            .any(|event| event.kind == kind && event.payload[field].as_str() == Some(id))
    };
    if let Some(entry) = entry_id {
        if !has(session_events, "proof.entry", "entry_id", entry) {
            return Err(bad(format!(
                "proof entry `{entry}` was not found in the linked session"
            )));
        }
    }
    if let Some(source) = source_id {
        if !has(session_events, "source.ingested", "source_id", source) {
            return Err(bad(format!(
                "source `{source}` was not found in the linked session"
            )));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectInput {
    title: Option<String>,
    question: Option<String>,
    conventions: Option<String>,
    revision: Option<u64>,
}

impl ProjectInput {
    fn apply(self, project: &mut Project) -> Result<()> {
        if self
            .revision
            .is_some_and(|revision| revision != project.revision)
        {
            return Err(conflict("the project changed since it was loaded"));
        }
        if let Some(title) = self.title {
            project.title = required(check_text(title, "title", 256)?, "title")?;
        }
        if let Some(question) = self.question {
            project.question = check_text(question, "question", 16_000)?;
        }
        if let Some(conventions) = self.conventions {
            project.conventions = check_text(conventions, "conventions", 2000)?;
        }
        Ok(())
    }
}

pub(crate) fn handle_list(state: &DesktopState) -> ApiResult {
    Ok((200, json!({ "projects": list_projects(state)? })))
}

pub(crate) fn handle_create(state: &DesktopState, body: &[u8]) -> ApiResult {
    let input: ProjectInput = read_body(body)?;
    let mut store = ProjectStore::open(state)?;
    if store.projects.len() >= MAX_PROJECTS {
        return Err(conflict("the project store has reached its project limit"));
    }
    let mut project = Project {
        id: format!("p-{}", random_hex(12)),
        title: String::new(),
        question: String::new(),
        conventions: String::new(),
        revision: 1,
        session_ids: Vec::new(),
        items: Vec::new(),
        sources: Vec::new(),
    };
    input.apply(&mut project)?;
    if project.title.is_empty() {
        return Err(bad("title is required"));
    }
    store.projects.push(project.clone());
    store.save()?;
    project_res(201, project)
}

pub(crate) fn handle_get(state: &DesktopState, id: &str) -> ApiResult {
    project_res(200, get_project(state, id)?)
}

pub(crate) fn handle_put(state: &DesktopState, id: &str, body: &[u8]) -> ApiResult {
    let input: ProjectInput = read_body(body)?;
    project_res(
        200,
        edit_project(state, id, |project| input.apply(project))?,
    )
}

pub(crate) fn handle_attach(state: &DesktopState, id: &str, session_id: &str) -> ApiResult {
    project_res(200, attach_session(state, id, session_id)?)
}
