//! Frozen scalar validation protocols with local, withheld reference values.

#[path = "validation_eval.rs"]
mod eval;
#[path = "validation_math.rs"]
mod math;

pub(crate) use eval::{handle_candidates, handle_evaluate};

use self::math::Comparator;
use crate::projects::{project_for_session, with_project, with_project_readonly, ApiError, Project};
pub(super) use crate::routes_session::{bad, conflict, internal, not_found, parse_json_body, ApiResult};
use crate::state::DesktopState;
use ledger::{canonical_json, sha256_hex, Event, Ledger};
use research_tools::{validate_session_id, WorkspaceSandbox};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use tools::canon::random_hex;

const PLAN_STORE: &str = "validation_plans.json";
const MAX_STORE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PROJECT_PLANS: usize = 64;
const PLAN_KIND: &str = "validation.plan.committed";
pub(super) const EVALUATION_KIND: &str = "validation.plan.evaluated";
pub(super) const SCHEMA_VERSION: u32 = 1;
pub(super) const MAX_NUMBER_LENGTH: usize = 384;
pub(super) const MAX_DECIMAL_EXPONENT: i32 = 512;

pub(super) type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Axis {
    Resolution,
    Basis,
    Precision,
}

impl Axis {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Resolution => "resolution",
            Self::Basis => "basis",
            Self::Precision => "precision",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Protocol {
    pub(super) session_id: String,
    claim: String,
    candidate_method: String,
    reference_method: String,
    pub(super) axis: Axis,
    pub(super) atol: String,
    pub(super) rtol: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct PrivateValues {
    salt: String,
    pub(super) reference: String,
    pub(super) known_pass: String,
    pub(super) planted_fail: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct StoredPlan {
    pub(super) id: String,
    project_id: String,
    pub(super) protocol: Protocol,
    pub(super) values: PrivateValues,
}

impl StoredPlan {
    fn commitment_payload(&self) -> Value {
        // The salt stays in the local store along with the values. A commitment
        // by itself should not allow guesses against a low-entropy reference.
        let commitment = sha256_hex(canonical_json(&json!(self.values)).as_bytes());
        json!({
            "project_id": self.project_id,
            "plan_id": self.id,
            "protocol": self.protocol,
            "comparison": "abs(candidate - reference) <= atol + rtol * abs(reference)",
            "control_criteria": "known_pass must pass and planted_fail must fail the same comparison",
            "private_commitment": commitment,
        })
    }

    pub(super) fn public_fields(&self, commit_seq: u64, commit_hash: &str) -> Value {
        json!({
            "id": self.id,
            "session_id": self.protocol.session_id,
            "claim": self.protocol.claim,
            "candidate_method": self.protocol.candidate_method,
            "reference_method": self.protocol.reference_method,
            "axis": self.protocol.axis,
            "atol": self.protocol.atol,
            "rtol": self.protocol.rtol,
            "status": "open",
            "commit_seq": commit_seq,
            "commit_hash": commit_hash,
            "private_commitment": self.commitment_payload()["private_commitment"],
            "evaluation": null,
        })
    }

    fn commit<'a>(&self, events: &'a [Event]) -> Result<Option<&'a Event>> {
        let mut commits = events.iter().filter(|event| {
            event.kind == PLAN_KIND && event.payload["plan_id"].as_str() == Some(&self.id)
        });
        let first = commits.next();
        if commits.next().is_some()
            || first.is_some_and(|event| event.payload != self.commitment_payload())
        {
            return Err(conflict(
                "validation plan does not match its recorded commitment",
            ));
        }
        Ok(first)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanInput {
    session_id: String,
    claim: String,
    candidate_method: String,
    reference_method: String,
    axis: Axis,
    atol: String,
    rtol: String,
    reference: String,
    known_pass: String,
    planted_fail: String,
}

fn checked_text(text: &str, name: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty()
        || text.chars().count() > 2000
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(bad(format!(
            "{name} must contain 1 to 2000 characters without control codes"
        )));
    }
    Ok(text.to_string())
}

impl PlanInput {
    fn validate(self, project: &Project) -> Result<StoredPlan> {
        validate_session_id(&self.session_id).map_err(|e| bad(e.to_string()))?;
        if !project.session_ids.contains(&self.session_id) {
            return Err(bad("validation requires an attached project session"));
        }
        let candidate_method = checked_text(&self.candidate_method, "candidate_method")?;
        let reference_method = checked_text(&self.reference_method, "reference_method")?;
        if candidate_method.eq_ignore_ascii_case(&reference_method) {
            return Err(bad(
                "describe a reference method independent of the candidate method",
            ));
        }
        let protocol = Protocol {
            session_id: self.session_id,
            claim: checked_text(&self.claim, "claim")?,
            candidate_method,
            reference_method,
            axis: self.axis,
            atol: self.atol.trim().to_string(),
            rtol: self.rtol.trim().to_string(),
        };
        let values = PrivateValues {
            salt: random_hex(32),
            reference: self.reference.trim().to_string(),
            known_pass: self.known_pass.trim().to_string(),
            planted_fail: self.planted_fail.trim().to_string(),
        };
        let plan = StoredPlan {
            id: format!("plan-{}", random_hex(12)),
            project_id: project.id.clone(),
            protocol,
            values,
        };
        let comparator = Comparator::new(&plan)?;
        if !comparator.known_pass_passed || !comparator.planted_fail_rejected {
            return Err(bad("controls must straddle the committed tolerance"));
        }
        Ok(plan)
    }
}

pub(super) fn body<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_value(parse_json_body(bytes)?)
        .map_err(|_| bad("validation request does not match its field schema"))
}

fn read_store(root: &Path) -> Result<Vec<StoredPlan>> {
    let file = match File::open(root.join(PLAN_STORE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(internal(format!(
                "could not open validation plans: {error}"
            )))
        }
    };
    let mut bytes = Vec::new();
    file.take((MAX_STORE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| internal(format!("could not read validation plans: {error}")))?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(internal("validation plan storage exceeds its size limit"));
    }
    serde_json::from_slice(&bytes).map_err(|_| internal("validation plan storage is invalid"))
}

fn write_store(root: &Path, plans: &[StoredPlan]) -> Result<()> {
    let bytes =
        serde_json::to_vec(plans).map_err(|_| internal("could not encode validation plans"))?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(conflict(
            "validation plan storage has reached its size limit",
        ));
    }
    WorkspaceSandbox::atomic_write_in_root(root, &[PLAN_STORE.into()], &bytes)
        .map_err(|error| internal(format!("could not save validation plans: {error}")))?;
    #[cfg(unix)]
    let _ = File::open(root).and_then(|directory| directory.sync_all());
    Ok(())
}

fn verified_events(ledger: &Ledger, session: &str) -> Result<Vec<Event>> {
    match ledger.read_verified_session(session) {
        Ok((_, events)) => Ok(events),
        Err(ledger::Error::UnknownSession(_)) => Ok(Vec::new()),
        Err(error) => Err(conflict(format!(
            "could not verify validation session `{session}`: {error}"
        ))),
    }
}

pub(crate) fn backup_plans(root: &Path, id: &str) -> Result<Vec<StoredPlan>> {
    Ok(read_store(root)?.into_iter().filter(|plan| plan.project_id == id).collect())
}

pub(crate) fn restore_plans(root: &Path, project: &Project, rows: &[StoredPlan], ledger: &Ledger, apply: bool) -> Result<()> {
    let mut plans = read_store(root)?;
    let mut ids = HashSet::new();
    for row in rows {
        if row.project_id != project.id || !ids.insert(&row.id) || rows.len() > MAX_PROJECT_PLANS
            || !project.session_ids.contains(&row.protocol.session_id) {
            return Err(bad("invalid validation plan in backup"));
        }
        validate_session_id(&row.id).map_err(|e| bad(e.to_string()))?;
        let comparator = Comparator::new(row)?;
        if !comparator.known_pass_passed || !comparator.planted_fail_rejected {
            return Err(bad("archived validation controls do not straddle the committed tolerance"));
        }
        if snapshot_plan(row, &verified_events(ledger, &row.protocol.session_id)?)?.is_none() {
            return Err(bad("backup validation plan is missing its ledger commitment"));
        }
    }
    let matches: Vec<_> = plans.iter().filter(|row| row.project_id == project.id).collect();
    if !matches.is_empty() {
        if json!(matches) == json!(rows) { return Ok(()); }
        return Err(conflict("validation records already exist for this project"));
    }
    if rows.is_empty() { return Ok(()); }
    let imported = serde_json::from_value::<Vec<StoredPlan>>(json!(rows)).map_err(|e| bad(e.to_string()))?;
    plans.extend(imported);
    if serde_json::to_vec(&plans).map_err(|e| bad(e.to_string()))?.len() > MAX_STORE_BYTES {
        return Err(conflict("validation plan storage size limit exceeded"));
    }
    if apply { write_store(root, &plans)?; }
    Ok(())
}

pub(super) fn snapshot_plan(plan: &StoredPlan, events: &[Event]) -> Result<Option<Value>> {
    let Some(commit) = plan.commit(events)? else {
        // A process may stop after writing the private record and before committing
        // its public ledger marker. Such a pending record never opens a plan.
        return Ok(None);
    };
    let mut public = plan.public_fields(commit.seq, &commit.event_hash);
    if let Some(evaluation) = evaluation_event(plan, commit, events)? {
        let mut result = evaluation.payload["evaluation"].clone();
        result["evaluation_seq"] = json!(evaluation.seq);
        result["evaluation_hash"] = json!(evaluation.event_hash);
        public["status"] = evaluation.payload["status"].clone();
        public["evaluation"] = result;
    }
    Ok(Some(public))
}

pub(super) fn evaluation_event<'a>(
    plan: &StoredPlan,
    commit: &Event,
    events: &'a [Event],
) -> Result<Option<&'a Event>> {
    let mut results = events.iter().filter(|event| {
        event.kind == EVALUATION_KIND && event.payload["plan_id"].as_str() == Some(&plan.id)
    });
    let result = results.next();
    if results.next().is_some()
        || result.is_some_and(|event| {
            event.seq <= commit.seq
                || event.payload["commit_hash"].as_str() != Some(&commit.event_hash)
                || !matches!(
                    event.payload["status"].as_str(),
                    Some("accepted" | "rejected")
                )
                || !event.payload["evaluation"].is_object()
        })
    {
        return Err(conflict(
            "validation session contains an inconsistent evaluation",
        ));
    }
    Ok(result)
}

pub(crate) fn handle_create(state: &DesktopState, project_id: &str, bytes: &[u8]) -> ApiResult {
    let input: PlanInput = body(bytes)?;
    let plan = with_project(state, project_id, |root, project| {
        let mut plans = read_store(root)?;
        if plans
            .iter()
            .filter(|plan| plan.project_id == project_id)
            .count()
            >= MAX_PROJECT_PLANS
        {
            return Err(conflict(
                "the project has reached its validation plan limit",
            ));
        }
        let plan = input.validate(project)?;
        if !state
            .session_exists(&plan.protocol.session_id)
            .map_err(internal)?
        {
            return Err(not_found("validation session is unavailable"));
        }
        // Keep a new desktop turn from starting between this check and the
        // commit, so the next turn receives the frozen public protocol.
        let active_turns = state
            .active_turns
            .lock()
            .map_err(|_| internal("active turn lock poisoned"))?;
        if active_turns.contains(&plan.protocol.session_id) {
            return Err(conflict(
                "finish the current session turn before committing a validation plan",
            ));
        }
        let ledger = state.open_ledger_readwrite().map_err(internal)?;
        verified_events(&ledger, &plan.protocol.session_id)?;
        plans.push(plan);
        write_store(root, &plans)?;
        let plan = plans
            .last()
            .ok_or_else(|| internal("validation plan was not stored"))?;
        let event = ledger.append_with_hash(
            &plan.protocol.session_id,
            PLAN_KIND,
            SCHEMA_VERSION,
            &plan.commitment_payload(),
        );
        match event {
            Ok(event) => Ok(plan.public_fields(event.seq, &event.event_hash)),
            Err(error) => {
                plans.pop();
                let _ = write_store(root, &plans);
                Err(internal(format!(
                    "could not commit validation plan: {error}"
                )))
            }
        }
    })?;
    Ok((201, plan))
}

fn public_plans(
    state: &DesktopState,
    root: &Path,
    project: &Project,
    session: Option<&str>,
) -> Result<Vec<Value>> {
    let Some(ledger) = state.open_ledger_readonly().map_err(internal)? else {
        return Ok(Vec::new());
    };
    let mut sessions = HashMap::new();
    let mut public = Vec::new();
    for plan in read_store(root)? {
        if plan.project_id != project.id || session.is_some_and(|id| id != plan.protocol.session_id)
        {
            continue;
        }
        let events = match sessions.entry(plan.protocol.session_id.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(verified_events(&ledger, &plan.protocol.session_id)?)
            }
        };
        if let Some(snapshot) = snapshot_plan(&plan, events)? {
            public.push(snapshot);
        }
    }
    Ok(public)
}

pub(crate) fn handle_list(state: &DesktopState, project_id: &str) -> ApiResult {
    let plans = with_project_readonly(state, project_id, |root, project| {
        public_plans(state, root, project, None)
    })?;
    Ok((200, json!({ "plans": plans })))
}

pub(crate) fn public_context(state: &DesktopState, session_id: &str) -> Result<Vec<Value>> {
    let Some(project) = project_for_session(state, session_id)? else {
        return Ok(Vec::new());
    };
    let plans = with_project_readonly(state, &project.id, |root, project| {
        public_plans(state, root, project, Some(session_id))
    })?;
    Ok(plans
        .into_iter()
        .rev()
        .filter(|plan| plan["status"] == "open")
        .take(3)
        .map(|plan| {
            // Only send public instructions, never held-out data or evaluated outcomes.
            json!({
                "id": plan["id"],
                "claim": plan["claim"],
                "candidate_method": plan["candidate_method"],
                "reference_method": plan["reference_method"],
                "axis": plan["axis"],
                "atol": plan["atol"],
                "rtol": plan["rtol"],
                "commit_seq": plan["commit_seq"],
            })
        })
        .collect())
}

pub(super) fn with_plan_readonly<T>(
    state: &DesktopState,
    project_id: &str,
    plan_id: &str,
    action: impl FnOnce(&StoredPlan, &Ledger, &[Event], &Event) -> Result<T>,
) -> Result<T> {
    validate_session_id(plan_id).map_err(|error| bad(error.to_string()))?;
    with_project_readonly(state, project_id, |root, project| {
        let plans = read_store(root)?;
        let plan = plans
            .iter()
            .find(|plan| plan.id == plan_id && plan.project_id == project_id)
            .ok_or_else(|| not_found("validation plan was not found"))?;
        if !project.session_ids.contains(&plan.protocol.session_id) {
            return Err(conflict(
                "validation session is no longer attached to this project",
            ));
        }
        let ledger = state
            .open_ledger_readonly()
            .map_err(internal)?
            .ok_or_else(|| not_found("validation plan was not committed"))?;
        let events = verified_events(&ledger, &plan.protocol.session_id)?;
        let commit = plan
            .commit(&events)?
            .ok_or_else(|| not_found("validation plan was not committed"))?;
        action(plan, &ledger, &events, commit)
    })
}

pub(super) fn with_plan_readwrite<T>(
    state: &DesktopState,
    project_id: &str,
    plan_id: &str,
    action: impl FnOnce(&StoredPlan, &Ledger, &[Event], &Event) -> Result<T>,
) -> Result<T> {
    validate_session_id(plan_id).map_err(|error| bad(error.to_string()))?;
    with_project(state, project_id, |root, project| {
        let plans = read_store(root)?;
        let plan = plans
            .iter()
            .find(|plan| plan.id == plan_id && plan.project_id == project_id)
            .ok_or_else(|| not_found("validation plan was not found"))?;
        if !project.session_ids.contains(&plan.protocol.session_id) {
            return Err(conflict(
                "validation session is no longer attached to this project",
            ));
        }
        let ledger = state.open_ledger_readwrite().map_err(internal)?;
        let events = verified_events(&ledger, &plan.protocol.session_id)?;
        let commit = plan
            .commit(&events)?
            .ok_or_else(|| not_found("validation plan was not committed"))?;
        action(plan, &ledger, &events, commit)
    })
}
