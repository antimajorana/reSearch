//! Project experiments compare researcher-recorded observations from one frozen fork point.

#[path = "experiments_model.rs"]
mod model;
pub(crate) use model::{
    collect_tool_receipts, Baseline, Branch, Budget, Direction, Evidence, Experiment, Metric,
    NewBranch, NewExperiment, NewObservation, Observation, Outcome, MAX_BRANCHES,
    MAX_OBSERVATIONS,
};

use crate::projects::{load_project, ApiError, Project};
use crate::routes_session::{bad, conflict, internal, not_found, parse_json_body, ApiResult};
use crate::state::{now_ms, DesktopState};
use ledger::Event;
use research_tools::{is_symlink_or_junction, validate_session_id, WorkspaceSandbox};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use tools::canon::random_hex;

const STORE_FILE: &str = "experiments.json";
const MAX_STORE_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXPERIMENTS: usize = 64;
type Result<T> = std::result::Result<T, ApiError>;

fn read_experiments_from_root(root: &Path) -> Result<Vec<Experiment>> {
    let target = root.join(STORE_FILE);
    match fs::symlink_metadata(&target) {
        Ok(meta) => {
            if !meta.is_file() || is_symlink_or_junction(&target, &meta) {
                return Err(internal("invalid experiment storage file"));
            }
            let mut bytes = Vec::new();
            File::open(target)
                .map_err(storage_error)?
                .take((MAX_STORE_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(storage_error)?;
            if bytes.len() > MAX_STORE_BYTES {
                return Err(internal("the experiment store exceeds its size limit"));
            }
            serde_json::from_slice(&bytes)
                .map_err(|err| internal(format!("could not load experiments: {err}")))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(storage_error(err)),
    }
}

fn read_experiments_readonly(state: &DesktopState) -> Result<Vec<Experiment>> {
    if !state.cfg.data_dir.is_dir() {
        return Ok(Vec::new());
    }
    let root = state.cfg.data_dir.canonicalize().map_err(storage_error)?;
    read_experiments_from_root(&root)
}

struct Store {
    _lock: File,
    root: PathBuf,
    experiments: Vec<Experiment>,
}

impl Store {
    fn open(state: &DesktopState) -> Result<Self> {
        fs::create_dir_all(&state.cfg.data_dir).map_err(storage_error)?;
        let root = state.cfg.data_dir.canonicalize().map_err(storage_error)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("experiments.lock"))
            .map_err(storage_error)?;
        lock.lock().map_err(storage_error)?;
        let experiments = read_experiments_from_root(&root)?;
        Ok(Self {
            _lock: lock,
            root,
            experiments,
        })
    }

    fn save(&self) -> Result<()> {
        let bytes =
            serde_json::to_vec(&self.experiments).map_err(|err| internal(err.to_string()))?;
        if bytes.len() > MAX_STORE_BYTES {
            return Err(conflict("the experiment store has reached its size limit"));
        }
        WorkspaceSandbox::atomic_write_in_root(&self.root, &[STORE_FILE.into()], &bytes)
            .map_err(|err| internal(format!("could not save experiments: {err}")))?;
        #[cfg(unix)]
        let _ = File::open(&self.root).and_then(|dir| dir.sync_all());
        Ok(())
    }

    fn get_mut(&mut self, project_id: &str, experiment_id: &str) -> Result<&mut Experiment> {
        self.experiments
            .iter_mut()
            .find(|experiment| {
                experiment.project_id == project_id && experiment.id == experiment_id
            })
            .ok_or_else(|| not_found("experiment not found in this project"))
    }
}

fn storage_error(err: io::Error) -> ApiError {
    internal(format!("experiment storage: {err}"))
}

fn read_body<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_value(parse_json_body(body)?)
        .map_err(|err| bad(format!("invalid experiment request: {err}")))
}

fn get_project(state: &DesktopState, id: &str) -> Result<Project> {
    load_project(state, id)?.ok_or_else(|| not_found(format!("project `{id}` not found")))
}

pub(crate) fn backup_experiments(state: &DesktopState, id: &str) -> Result<Vec<Experiment>> {
    Ok(read_experiments_readonly(state)?
        .into_iter()
        .filter(|row| row.project_id == id)
        .collect())
}

pub(crate) fn check_backup_anchors(rows: &[Experiment], ledgers: &std::collections::BTreeMap<String, Vec<Event>>) -> Result<()> {
    let events = |id: &str| ledgers.get(id).map(Vec::as_slice).ok_or_else(|| bad("missing experiment session"));
    for experiment in rows {
        if experiment.branches.len() > MAX_BRANCHES || !experiment.budget.limit.is_finite() || experiment.budget.limit <= 0.0 {
            return Err(bad("invalid branch count or experiment budget in backup"));
        }
        let mut branch_sessions = std::collections::HashSet::new();
        let base = &experiment.baseline;
        let anchor = event_at(events(&base.session_id)?, base.at_seq)?;
        if anchor.event_hash != base.event_hash || entry_id(anchor) != base.entry_id {
            return Err(bad("experiment baseline does not match its saved ledger"));
        }
        for branch in &experiment.branches {
            if branch.observations.len() > MAX_OBSERVATIONS || !branch_sessions.insert(&branch.session_id) {
                return Err(bad("invalid observations or duplicate experiment branch in backup"));
            }
            let trace = events(&branch.session_id)?;
            let fork = event_at(trace, branch.fork_seq)?;
            if fork.kind != "session.fork" || fork.event_hash != branch.fork_event_hash
                || fork.payload["parent_session"].as_str() != Some(base.session_id.as_str())
                || fork.payload["parent_event_hash"].as_str() != Some(base.event_hash.as_str())
                || fork.payload["parent_seq"].as_u64() != Some(base.at_seq) {
                return Err(bad("experiment branch does not match its saved fork"));
            }
            for item in &branch.observations {
                if !item.actual_budget.is_finite() || item.actual_budget < 0.0
                    || item.within_budget != (item.actual_budget <= experiment.budget.limit)
                    || item.score.is_some_and(|score| !score.is_finite())
                    || (matches!(item.status, Outcome::Completed) && item.score.is_none()) {
                    return Err(bad("invalid experimental observation in backup"));
                }
                let reference = &item.evidence;
                let anchor = event_at(trace, reference.seq)?;
                if reference.seq < fork.seq || anchor.event_hash != reference.event_hash || entry_id(anchor) != reference.entry_id {
                    return Err(bad("experiment observation does not match its saved evidence"));
                }
                let (tools, omitted) = collect_tool_receipts(&trace[fork.seq as usize..reference.seq as usize]);
                if json!(tools) != json!(reference.tools) || omitted != reference.tools_omitted {
                    return Err(bad("experiment tool receipts do not match their saved evidence"));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn restore_experiments(state: &DesktopState, project: &Project, rows: &[Experiment], apply: bool) -> Result<()> {
    let mut store = Store::open(state)?;
    let mut ids = std::collections::HashSet::new();
    for row in rows {
        if row.project_id != project.id || !ids.insert(&row.id) || rows.len() > MAX_EXPERIMENTS {
            return Err(bad("invalid experiment in backup"));
        }
        validate_session_id(&row.id).map_err(|e| bad(e.to_string()))?;
        linked_session(project, &row.baseline.session_id)?;
        for branch in &row.branches { linked_session(project, &branch.session_id)?; }
    }
    let matches: Vec<_> = store.experiments.iter().filter(|row| row.project_id == project.id).collect();
    if !matches.is_empty() {
        if json!(matches) == json!(rows) { return Ok(()); }
        return Err(conflict("experiment records already exist for this project"));
    }
    if rows.is_empty() { return Ok(()); }
    let imported = serde_json::from_value::<Vec<Experiment>>(json!(rows)).map_err(|e| bad(e.to_string()))?;
    store.experiments.extend(imported);
    if serde_json::to_vec(&store.experiments).map_err(|e| bad(e.to_string()))?.len() > MAX_STORE_BYTES {
        return Err(conflict("experiment storage size limit exceeded"));
    }
    if apply { store.save()?; }
    Ok(())
}

fn linked_session(project: &Project, session_id: &str) -> Result<()> {
    validate_session_id(session_id).map_err(|err| bad(err.to_string()))?;
    if !project.session_ids.iter().any(|id| id == session_id) {
        return Err(not_found("session not linked to this project"));
    }
    Ok(())
}

fn required_text(text: &str, field: &str, limit: usize) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > limit {
        return Err(bad(format!("{field} must contain 1 to {limit} characters")));
    }
    Ok(text.to_string())
}

fn verified_events(state: &DesktopState, session_id: &str) -> Result<Vec<Event>> {
    state
        .open_ledger_readonly()
        .map_err(|err| bad(format!("could not verify session `{session_id}`: {err}")))?
        .ok_or_else(|| bad(format!("could not verify session `{session_id}`: ledger database not found")))?
        .read_verified_session(session_id)
        .map(|(_, events)| events)
        .map_err(|err| bad(format!("could not verify session `{session_id}`: {err}")))
}

fn event_at(events: &[Event], seq: u64) -> Result<&Event> {
    let index = seq.checked_sub(1).and_then(|n| usize::try_from(n).ok());
    index
        .and_then(|i| events.get(i))
        .filter(|event| event.seq == seq)
        .ok_or_else(|| bad("the ledger sequence does not exist"))
}

fn entry_id(event: &Event) -> Option<String> {
    if event.kind == "proof.entry" {
        event.payload["entry_id"].as_str().map(str::to_string)
    } else {
        None
    }
}

fn experiment_json(experiment: &Experiment) -> Value {
    let mut pending = 0;
    let mut failed = 0;
    let mut completed_over_budget = 0;
    let mut eligible = 0;
    let mut best_score = None;
    let mut best_session_ids = Vec::new();
    for branch in &experiment.branches {
        match branch.observations.last() {
            None => pending += 1,
            Some(observation) => match observation.status {
                Outcome::Failed => failed += 1,
                Outcome::Completed if !observation.within_budget => completed_over_budget += 1,
                Outcome::Completed => {
                    if let Some(score) = observation.score {
                        eligible += 1;
                        let better =
                            best_score.is_none_or(|best| match experiment.metric.direction {
                                Direction::Minimize => score < best,
                                Direction::Maximize => score > best,
                            });
                        if better {
                            best_score = Some(score);
                            best_session_ids.clear();
                        }
                        if best_score == Some(score) {
                            best_session_ids.push(&branch.session_id);
                        }
                    }
                }
            },
        }
    }
    let mut value = json!(experiment);
    value["comparison"] = json!({
        "completed_within_budget": eligible,
        "completed_over_budget": completed_over_budget,
        "failed": failed,
        "pending": pending,
        "best_score": best_score,
        "best_session_ids": best_session_ids,
    });
    value
}

pub(crate) fn handle_list(state: &DesktopState, project_id: &str) -> ApiResult {
    get_project(state, project_id)?;
    let experiments: Vec<_> = read_experiments_readonly(state)?
        .iter()
        .filter(|experiment| experiment.project_id == project_id)
        .map(experiment_json)
        .collect();
    Ok((200, json!({"experiments": experiments})))
}

pub(crate) fn experiment_context(
    state: &DesktopState,
    project_id: &str,
    session_id: &str,
) -> Result<Vec<Value>> {
    Ok(read_experiments_readonly(state)?
        .iter()
        .rev()
        .filter_map(|experiment| {
            if experiment.project_id != project_id {
                return None;
            }
            let branch = experiment
                .branches
                .iter()
                .find(|branch| branch.session_id == session_id)?;
            Some(json!({
                "id": experiment.id,
                "question": experiment.question.chars().take(600).collect::<String>(),
                "metric": experiment.metric,
                "budget": experiment.budget,
                "branch_label": branch.label,
            }))
        })
        .take(3)
        .collect())
}

pub(crate) fn handle_create(state: &DesktopState, project_id: &str, body: &[u8]) -> ApiResult {
    let project = get_project(state, project_id)?;
    let input: NewExperiment = read_body(body)?;
    linked_session(&project, &input.baseline.session_id)?;
    let question = required_text(&input.question, "experiment question", 4_000)?;
    let metric = Metric {
        name: required_text(&input.metric.name, "metric name", 128)?,
        unit: required_text(&input.metric.unit, "metric unit", 64)?,
        direction: input.metric.direction,
    };
    if !input.budget.limit.is_finite() || input.budget.limit <= 0.0 {
        return Err(bad("the budget limit must be finite and positive"));
    }
    let budget = Budget {
        limit: input.budget.limit,
        unit: required_text(&input.budget.unit, "budget unit", 64)?,
    };
    let events = verified_events(state, &input.baseline.session_id)?;
    let anchor = event_at(&events, input.baseline.at_seq)?;
    let baseline = Baseline {
        session_id: input.baseline.session_id,
        at_seq: anchor.seq,
        event_hash: anchor.event_hash.clone(),
        entry_id: entry_id(anchor),
    };
    let mut store = Store::open(state)?;
    if store
        .experiments
        .iter()
        .filter(|experiment| experiment.project_id == project_id)
        .count()
        >= MAX_EXPERIMENTS
    {
        return Err(conflict("the project has reached its experiment limit"));
    }
    let id = loop {
        let id = format!("exp-{}", random_hex(8));
        if !store
            .experiments
            .iter()
            .any(|experiment| experiment.id == id)
        {
            break id;
        }
    };
    let experiment = Experiment {
        id,
        project_id: project_id.to_string(),
        question,
        metric,
        budget,
        baseline,
        created_ms: now_ms(),
        revision: 1,
        branches: Vec::new(),
    };
    let value = experiment_json(&experiment);
    store.experiments.push(experiment);
    store.save()?;
    Ok((201, value))
}

pub(crate) fn handle_add_branch(
    state: &DesktopState,
    project_id: &str,
    experiment_id: &str,
    body: &[u8],
) -> ApiResult {
    let project = get_project(state, project_id)?;
    let input: NewBranch = read_body(body)?;
    linked_session(&project, &input.session_id)?;
    let label = required_text(&input.label, "branch label", 128)?;
    let events = verified_events(state, &input.session_id)?;
    let fork = events
        .iter()
        .rev()
        .find(|event| event.kind == "session.fork")
        .ok_or_else(|| bad("the session has no ledger-backed fork point"))?;
    let mut store = Store::open(state)?;
    let experiment = store.get_mut(project_id, experiment_id)?;
    let baseline = &experiment.baseline;
    if fork.payload["parent_session"].as_str() != Some(baseline.session_id.as_str())
        || fork.payload["parent_seq"].as_u64() != Some(baseline.at_seq)
        || fork.payload["parent_event_hash"].as_str() != Some(baseline.event_hash.as_str())
        || fork.seq != baseline.at_seq.saturating_add(1)
    {
        return Err(conflict(
            "the fork does not use the experiment's baseline cutoff",
        ));
    }
    if let Some(existing) = experiment
        .branches
        .iter()
        .find(|branch| branch.session_id == input.session_id)
    {
        if existing.label != label {
            return Err(conflict(
                "the fork already belongs to this experiment with a different label",
            ));
        }
        return Ok((200, experiment_json(experiment)));
    }
    if experiment.branches.len() >= MAX_BRANCHES {
        return Err(conflict("the experiment has reached its branch limit"));
    }
    experiment.branches.push(Branch {
        session_id: input.session_id,
        label,
        fork_seq: fork.seq,
        fork_event_hash: fork.event_hash.clone(),
        registered_ms: now_ms(),
        observations: Vec::new(),
    });
    experiment.revision += 1;
    let value = experiment_json(experiment);
    store.save()?;
    Ok((201, value))
}

pub(crate) fn handle_branch_diff(
    state: &DesktopState,
    project_id: &str,
    experiment_id: &str,
    session_id: &str,
) -> ApiResult {
    let project = get_project(state, project_id)?;
    linked_session(&project, session_id)?;
    let (fork_seq, fork_hash) = {
        let experiments = read_experiments_readonly(state)?;
        let experiment = experiments
            .iter()
            .find(|experiment| experiment.project_id == project_id && experiment.id == experiment_id)
            .ok_or_else(|| not_found("experiment not found in this project"))?;
        let branch = experiment
            .branches
            .iter()
            .find(|branch| branch.session_id == session_id)
            .ok_or_else(|| not_found("fork not registered in this experiment"))?;
        (branch.fork_seq, branch.fork_event_hash.clone())
    };
    let ledger = state
        .open_ledger_readonly()
        .map_err(internal)?
        .ok_or_else(|| not_found("ledger database not found"))?;
    let report =
        export::diff::compute_fork_diff(&ledger, session_id, fork_seq, &fork_hash).map_err(bad)?;
    Ok((200, json!(report)))
}

pub(crate) fn handle_record_observation(
    state: &DesktopState,
    project_id: &str,
    experiment_id: &str,
    session_id: &str,
    body: &[u8],
) -> ApiResult {
    let project = get_project(state, project_id)?;
    linked_session(&project, session_id)?;
    let input: NewObservation = read_body(body)?;
    if !input.actual_budget.is_finite() || input.actual_budget < 0.0 {
        return Err(bad("actual budget must be finite and nonnegative"));
    }
    if input.score.is_some_and(|score| !score.is_finite()) {
        return Err(bad("score must be finite"));
    }
    if matches!(input.status, Outcome::Completed) && input.score.is_none() {
        return Err(bad("a completed observation requires a score"));
    }
    let note = input.note.trim();
    if note.chars().count() > 4_000 {
        return Err(bad("observation notes may contain at most 4000 characters"));
    }

    let events = verified_events(state, session_id)?;
    let seq = input
        .at_seq
        .unwrap_or_else(|| events.last().map_or(0, |event| event.seq));
    let anchor = event_at(&events, seq)?;
    let mut store = Store::open(state)?;
    let experiment = store.get_mut(project_id, experiment_id)?;
    let branch = experiment
        .branches
        .iter_mut()
        .find(|branch| branch.session_id == session_id)
        .ok_or_else(|| not_found("fork not registered in this experiment"))?;
    let fork = event_at(&events, branch.fork_seq)?;
    if fork.event_hash != branch.fork_event_hash || seq < branch.fork_seq {
        return Err(conflict(
            "observation must be anchored at or after its registered fork event",
        ));
    }
    if branch.observations.len() >= MAX_OBSERVATIONS {
        return Err(conflict("this branch has reached its observation limit"));
    }
    let (tools, tools_omitted) =
        collect_tool_receipts(&events[branch.fork_seq as usize..seq as usize]);
    branch.observations.push(Observation {
        status: input.status,
        actual_budget: input.actual_budget,
        score: input.score,
        note: note.to_string(),
        within_budget: input.actual_budget <= experiment.budget.limit,
        observed_ms: now_ms(),
        evidence: Evidence {
            seq,
            event_hash: anchor.event_hash.clone(),
            entry_id: entry_id(anchor),
            tools,
            tools_omitted,
        },
    });
    experiment.revision += 1;
    let value = experiment_json(experiment);
    store.save()?;
    Ok((200, value))
}
