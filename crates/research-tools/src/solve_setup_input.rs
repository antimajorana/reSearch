//! Deserialization of [`SolveSetupInput`] with task-kind-aware default budgets and review
//! policies when optional fields are omitted from JSON payloads.

use crate::paper_key::NodeRef;
use crate::solve_model::{
    event_kinds, DoneCriterion, GivenSource, ReviewPolicy, RoleModel, SetupAssumption,
    SolveBudgets, SolveRoles, SolveTarget, SymbolSpec, TaskKind,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Request payload accepted by `POST /api/sessions/{id}/solve/setup`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SolveSetupInput {
    pub statement: String,
    pub task_kind: TaskKind,
    pub target: SolveTarget,
    #[serde(default)]
    pub done: Vec<DoneCriterion>,
    #[serde(default)]
    pub conventions: String,
    #[serde(default)]
    pub symbols: Vec<SymbolSpec>,
    #[serde(default)]
    pub dimensions: BTreeMap<String, BTreeMap<String, Value>>,
    #[serde(default)]
    pub assumptions: Vec<SetupAssumption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given_source: Option<GivenSource>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default = "empty_solve_roles")]
    pub roles: SolveRoles,
    #[serde(default)]
    pub budgets: SolveBudgets,
    #[serde(default)]
    pub review: ReviewPolicy,
    #[serde(default = "default_tool_profile")]
    pub tool_profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<NodeRef>,
    /// Opt-in switch (`solve.md` D20: false by default).
    #[serde(default)]
    pub ask_before_running: bool,
}

#[derive(Deserialize)]
struct RawSolveSetupInput {
    statement: String,
    task_kind: TaskKind,
    target: SolveTarget,
    #[serde(default)]
    done: Vec<DoneCriterion>,
    #[serde(default)]
    conventions: String,
    #[serde(default)]
    symbols: Vec<SymbolSpec>,
    #[serde(default)]
    dimensions: BTreeMap<String, BTreeMap<String, Value>>,
    #[serde(default)]
    assumptions: Vec<SetupAssumption>,
    #[serde(default)]
    given_source: Option<GivenSource>,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default = "empty_solve_roles")]
    roles: SolveRoles,
    #[serde(default)]
    budgets: Option<SolveBudgets>,
    #[serde(default)]
    review: Option<ReviewPolicy>,
    #[serde(default = "default_tool_profile")]
    tool_profile: String,
    #[serde(default)]
    origin: Option<NodeRef>,
    #[serde(default)]
    ask_before_running: bool,
}

impl<'de> Deserialize<'de> for SolveSetupInput {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawSolveSetupInput::deserialize(deserializer)?;
        let task_kind = raw.task_kind;
        Ok(Self {
            statement: raw.statement,
            task_kind,
            target: raw.target,
            done: raw.done,
            conventions: raw.conventions,
            symbols: raw.symbols,
            dimensions: raw.dimensions,
            assumptions: raw.assumptions,
            given_source: raw.given_source,
            sources: raw.sources,
            roles: raw.roles,
            budgets: raw.budgets.unwrap_or_else(|| SolveBudgets::for_task_kind(task_kind)),
            review: raw.review.unwrap_or_else(|| ReviewPolicy::for_task_kind(task_kind)),
            tool_profile: raw.tool_profile,
            origin: raw.origin,
            ask_before_running: raw.ask_before_running,
        })
    }
}

fn empty_solve_roles() -> SolveRoles {
    SolveRoles {
        solver: RoleModel { provider: String::new(), model: String::new() },
        verifier: RoleModel { provider: String::new(), model: String::new() },
        compute: None,
    }
}

fn default_tool_profile() -> String {
    event_kinds::SOLVE_TOOL_PROFILE_V1.to_string()
}
