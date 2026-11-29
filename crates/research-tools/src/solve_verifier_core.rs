//! Pure host-side Solve verifier core shared by the in-core verifier loop (`agent`),
//! MCP verifier wire (`mcp-server`), and CLI verifier coordinator (`desktop-server`).

#[path = "solve_verifier_batch.rs"]
mod batch;
#[path = "solve_verifier_prompt.rs"]
mod prompt;

pub use self::batch::{
    batch_review_targets, clamp_ledger_query_output, count_review_loops, effective_solver_role,
    pause_trigger_json, persist_solve_verdicts, select_finish_review_targets,
    select_finish_review_targets_for,
};
pub use self::prompt::{
    build_handle_sources, build_solve_review_prompt, build_solve_review_prompt_with_code,
    extract_sympy_code_by_call, render_claim_with_provenance, solve_verifier_system_prompt,
    MAX_HANDLE_SOURCE_CALLS, MAX_HANDLE_SOURCE_CODE_CHARS,
};

use crate::solve_defs::{CHECK_RUN, EXPR_SHOW};
use crate::solve_model::{compute_entry_sha256, SolveCheck, SolveEntry, SolveSetup};
use crate::solve_state::SolveState;
use crate::solve_status::check_is_trivial;
use policy::EffectClass;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use tools::{ApprovalScope, ToolDef};

/// Terminal host-handled tool used by the Solve verifier to submit its verdict batch.
pub const REPORT_VERDICT: &str = "report_verdict";
/// Maximum model calls per verifier batch (`solve.md` 5.3).
pub const SOLVE_VERIFIER_MAX_MODEL_CALLS: u32 = 12;
/// Token ceiling per verifier model call (`solve.md` 5.3).
pub const SOLVE_VERIFIER_MAX_TOKENS: u32 = 16_384;
/// Maximum number of target steps reviewed in one verifier batch (`solve.md` 5.2 & 5.3).
pub const SOLVE_VERIFIER_MAX_BATCH_SIZE: usize = 5;
/// Default character budget for the serialized union closure prompt (deepest-first clipping).
pub const SOLVE_VERIFIER_CLOSURE_CHAR_BUDGET: usize = 48_000;
/// Event kind written when a verifier batch stops without a valid verdict (`solve.md` 5.3).
pub const EVENT_VERIFIER_INCOMPLETE: &str = "verifier.incomplete";
/// `kind` tag recorded on Solve verifier ledger events.
pub const SOLVE_VERIFIER_KIND: &str = "solve_review";

/// Exact `solve/1` registry tools exposed to `verifier:solve` (`solve.md` 5.1 & 5.3).
pub const VERIFIER_REGISTRY_TOOL_IDS: &[&str] = &[
    "ledger_query",
    EXPR_SHOW,
    "sympy_eval",
    CHECK_RUN,
    "read_paper_lines",
    "search_paper_passages",
];

/// Complete MCP tool allowlist for `CORE_SOLVE_ROLE=verifier`.
pub const VERIFIER_MCP_TOOL_IDS: &[&str] = &[
    "ledger_query",
    EXPR_SHOW,
    "sympy_eval",
    CHECK_RUN,
    "read_paper_lines",
    "search_paper_passages",
    REPORT_VERDICT,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerificationVerdict {
    Accepted,
    Rejected,
}

impl VerificationVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            VerificationVerdict::Accepted => "accepted",
            VerificationVerdict::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationIssue {
    pub severity: String,
    pub message: String,
}

/// Per-step verdict persisted as `proof.verification` by the Solve verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolveStepVerdictRecord {
    pub entry_id: String,
    pub verdict: VerificationVerdict,
    pub summary: String,
    pub counterexample: Option<String>,
    pub issues: Vec<Value>,
    pub checks_cited: Vec<String>,
    pub entry_sha256: String,
    pub event_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedVerdict {
    pub entry_id: String,
    pub verdict: VerificationVerdict,
    pub summary: String,
    pub counterexample: Option<String>,
    pub issues: Vec<VerificationIssue>,
    pub checks_cited: Vec<String>,
}

const ALLOWED_VERDICT_ROOT_KEYS: &[&str] = &["verdicts"];
const ALLOWED_VERDICT_ITEM_KEYS: &[&str] = &[
    "entry_id",
    "verdict",
    "summary",
    "counterexample",
    "issues",
    "checks_cited",
];
const ALLOWED_ISSUE_SEVERITIES: &[&str] = &["info", "warning", "error", "blocker"];
const MAX_VERDICT_SUMMARY_CHARS: usize = 4_000;
const MAX_VERDICT_COUNTEREXAMPLE_CHARS: usize = 2_000;
const MAX_VERDICT_ISSUE_CHARS: usize = 1_000;
const MAX_VERDICT_ID_CHARS: usize = 64;

/// Tool definition for `report_verdict`, shared between in-core loop and MCP `CORE_SOLVE_ROLE=verifier`.
pub fn report_verdict_tool_def() -> ToolDef {
    ToolDef {
        id: REPORT_VERDICT.to_string(),
        description: "Submit the final verification verdict for every target step in this batch. \
                      Every `checks_cited` id must exist in the session ledger and match the \
                      target step's current claim and setup mathematics."
            .to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "verdicts": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 5,
                    "items": {
                        "type": "object",
                        "properties": {
                            "entry_id": { "type": "string", "maxLength": 64 },
                            "verdict": { "type": "string", "enum": ["accepted", "rejected"] },
                            "summary": { "type": "string", "maxLength": 4000 },
                            "counterexample": { "type": ["string", "null"], "maxLength": 2000 },
                            "issues": {
                                "type": "array",
                                "items": {
                                    "oneOf": [
                                        { "type": "string", "maxLength": 1000 },
                                        {
                                            "type": "object",
                                            "properties": {
                                                "severity": {
                                                    "type": "string",
                                                    "enum": ["info", "warning", "error", "blocker"]
                                                },
                                                "message": { "type": "string", "maxLength": 1000 }
                                            },
                                            "required": ["message"],
                                            "additionalProperties": false
                                        }
                                    ]
                                }
                            },
                            "checks_cited": {
                                "type": "array",
                                "items": { "type": "string", "maxLength": 64 }
                            }
                        },
                        "required": ["entry_id", "verdict", "summary"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["verdicts"],
            "additionalProperties": false
        }),
        effect: EffectClass::ObserveLocal,
        approval_scope: ApprovalScope::Once,
    }
}

pub fn entry_digest(entry: &SolveEntry) -> String {
    entry.entry_sha256.clone().unwrap_or_else(|| {
        compute_entry_sha256(entry.claim_sha256.as_deref(), &entry.summary, &entry.details)
    })
}

/// Reject citing a `Trivial` or identical-side check as evidence in `report_verdict.checks_cited`.
pub fn reject_trivial_check_citation(
    state: &SolveState,
    entry_id: &str,
    check: &SolveCheck,
) -> Result<(), String> {
    if check_is_trivial(state, check) {
        return Err(format!(
            "cited check `{}` for `{entry_id}` is trivial (both sides identical before simplification) and is not valid evidence; do not cite trivial checks",
            check.check_id
        ));
    }
    Ok(())
}

pub fn validate_target_batch(target_entry_ids: &[String]) -> Result<Vec<String>, String> {
    if target_entry_ids.is_empty() || target_entry_ids.len() > SOLVE_VERIFIER_MAX_BATCH_SIZE {
        return Err(format!(
            "verifier batch must contain 1..={SOLVE_VERIFIER_MAX_BATCH_SIZE} target step IDs (got {})",
            target_entry_ids.len()
        ));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(target_entry_ids.len());
    for raw in target_entry_ids {
        let id = raw.trim();
        if id.is_empty() {
            return Err("verifier target step ID must not be empty".into());
        }
        if !seen.insert(id.to_string()) {
            return Err(format!("duplicate target step ID `{id}` in verifier batch"));
        }
        out.push(id.to_string());
    }
    Ok(out)
}

pub fn validate_report_verdict(
    state: &SolveState,
    targets: &[String],
    initial_shas: &BTreeMap<String, String>,
    input: &Value,
) -> Result<Vec<ValidatedVerdict>, String> {
    let setup = state
        .setup
        .as_ref()
        .ok_or("missing `solve.setup` when validating `report_verdict`")?;
    let root = input
        .as_object()
        .ok_or("`report_verdict` arguments must be a JSON object")?;
    for key in root.keys() {
        if !ALLOWED_VERDICT_ROOT_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown field `{key}` in `report_verdict` (rule R3)"
            ));
        }
    }
    let arr = root
        .get("verdicts")
        .and_then(Value::as_array)
        .ok_or("`report_verdict.verdicts` must be a non-empty array")?;
    let target_set: BTreeSet<&str> = targets.iter().map(String::as_str).collect();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut by_id: BTreeMap<String, ValidatedVerdict> = BTreeMap::new();

    for item in arr {
        let obj = item
            .as_object()
            .ok_or("each item in `verdicts` must be a JSON object")?;
        for key in obj.keys() {
            if !ALLOWED_VERDICT_ITEM_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "disallowed field `{key}` in `report_verdict` item (rule R3)"
                ));
            }
        }
        let entry_id = obj
            .get("entry_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_VERDICT_ID_CHARS)
            .ok_or("verdict entry missing valid `entry_id`")?
            .to_string();
        if !target_set.contains(entry_id.as_str()) {
            return Err(format!(
                "verdict references `{entry_id}`, which is not in the requested target batch"
            ));
        }
        if !seen.insert(entry_id.clone()) {
            return Err(format!("duplicate verdict for `{entry_id}`"));
        }
        let current_entry = state
            .entry(&entry_id)
            .ok_or_else(|| format!("target step `{entry_id}` no longer exists"))?;
        if current_entry.superseded_by.is_some() {
            return Err(format!(
                "target step `{entry_id}` was superseded during review; verdict rejected"
            ));
        }
        let current_sha = entry_digest(current_entry);
        if initial_shas.get(&entry_id).is_some_and(|orig| *orig != current_sha) {
            return Err(format!(
                "target step `{entry_id}` changed during review (`entry_sha256` mismatch)"
            ));
        }

        let verdict_str = obj
            .get("verdict")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("verdict for `{entry_id}` missing string `verdict`"))?;
        let verdict = match verdict_str {
            "accepted" => VerificationVerdict::Accepted,
            "rejected" => VerificationVerdict::Rejected,
            other => {
                return Err(format!(
                    "verdict for `{entry_id}` has invalid value `{other}` (expected `accepted` or `rejected`)"
                ))
            }
        };
        let summary = obj
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("verdict for `{entry_id}` missing non-empty `summary`"))?
            .to_string();
        if summary.chars().count() > MAX_VERDICT_SUMMARY_CHARS {
            return Err(format!(
                "verdict `summary` for `{entry_id}` exceeds {MAX_VERDICT_SUMMARY_CHARS} characters"
            ));
        }
        let counterexample = match obj.get("counterexample") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let t = s.trim();
                if t.chars().count() > MAX_VERDICT_COUNTEREXAMPLE_CHARS {
                    return Err(format!(
                        "`counterexample` for `{entry_id}` exceeds {MAX_VERDICT_COUNTEREXAMPLE_CHARS} characters"
                    ));
                }
                (!t.is_empty()).then(|| t.to_string())
            }
            Some(_) => {
                return Err(format!(
                    "`counterexample` for `{entry_id}` must be a string or null"
                ))
            }
        };
        let issues = parse_issues(obj.get("issues"), &entry_id)?;
        if verdict == VerificationVerdict::Accepted
            && (counterexample.is_some()
                || issues
                    .iter()
                    .any(|i| !matches!(i.severity.as_str(), "info" | "warning")))
        {
            return Err(format!(
                "verdict for `{entry_id}` cannot be `accepted` alongside a counterexample or blocking/error issue"
            ));
        }

        let checks_cited = validate_checks_cited(state, setup, &entry_id, obj.get("checks_cited"))?;
        by_id.insert(
            entry_id.clone(),
            ValidatedVerdict {
                entry_id,
                verdict,
                summary,
                counterexample,
                issues,
                checks_cited,
            },
        );
    }

    let missing: Vec<&str> = targets
        .iter()
        .map(String::as_str)
        .filter(|t| !seen.contains(*t))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "`report_verdict` missing verdicts for target step(s): {}",
            missing.join(", ")
        ));
    }

    let mut ordered = Vec::with_capacity(targets.len());
    for tid in targets {
        if let Some(v) = by_id.remove(tid) {
            ordered.push(v);
        }
    }
    Ok(ordered)
}

fn parse_issues(raw: Option<&Value>, entry_id: &str) -> Result<Vec<VerificationIssue>, String> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let arr = val
        .as_array()
        .ok_or_else(|| format!("`issues` for `{entry_id}` must be an array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(msg) = item.as_str() {
            let trimmed = msg.trim();
            if trimmed.chars().count() > MAX_VERDICT_ISSUE_CHARS {
                return Err(format!(
                    "issue message for `{entry_id}` exceeds {MAX_VERDICT_ISSUE_CHARS} characters"
                ));
            }
            if !trimmed.is_empty() {
                out.push(VerificationIssue {
                    severity: "error".into(),
                    message: trimmed.to_string(),
                });
            }
        } else if let Some(obj) = item.as_object() {
            for k in obj.keys() {
                if !matches!(k.as_str(), "severity" | "message") {
                    return Err(format!("unknown issue field `{k}` for `{entry_id}`"));
                }
            }
            let msg = obj
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("issue object for `{entry_id}` missing `message`"))?;
            if msg.chars().count() > MAX_VERDICT_ISSUE_CHARS {
                return Err(format!(
                    "issue message for `{entry_id}` exceeds {MAX_VERDICT_ISSUE_CHARS} characters"
                ));
            }
            let sev = obj
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .trim()
                .to_ascii_lowercase();
            if !ALLOWED_ISSUE_SEVERITIES.contains(&sev.as_str()) {
                return Err(format!(
                    "invalid issue severity `{sev}` for `{entry_id}` (expected one of info, warning, error, blocker)"
                ));
            }
            out.push(VerificationIssue {
                severity: sev,
                message: msg.to_string(),
            });
        } else {
            return Err(format!("invalid issue entry for `{entry_id}`"));
        }
    }
    Ok(out)
}

fn validate_checks_cited(
    state: &SolveState,
    setup: &SolveSetup,
    entry_id: &str,
    raw: Option<&Value>,
) -> Result<Vec<String>, String> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let arr = val
        .as_array()
        .ok_or_else(|| format!("`checks_cited` for `{entry_id}` must be an array of check IDs"))?;
    let entry = state
        .entry(entry_id)
        .ok_or_else(|| format!("unknown step `{entry_id}` during `checks_cited` validation"))?;

    let mut cited = Vec::with_capacity(arr.len());
    let mut seen = BTreeSet::new();
    for item in arr {
        let cid = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_VERDICT_ID_CHARS)
            .ok_or_else(|| {
                format!("`checks_cited` for `{entry_id}` contains an invalid or empty check ID")
            })?;
        let Some(check) = state.checks.iter().find(|c| c.check_id == cid) else {
            return Err(format!(
                "cited check `{cid}` for `{entry_id}` does not exist in the session ledger (rule R13)"
            ));
        };
        if check.math_sha256 != setup.math_sha256 {
            return Err(format!(
                "cited check `{cid}` for `{entry_id}` is stale (`math_sha256` mismatch, rule R13)"
            ));
        }
        let Some(ref expected_claim_sha) = entry.claim_sha256 else {
            return Err(format!(
                "cited check `{cid}` cannot bind to claimless step `{entry_id}` (rule R13)"
            ));
        };
        if check.claim_sha256 != *expected_claim_sha {
            return Err(format!(
                "cited check `{cid}` does not match step `{entry_id}` (`claim_sha256` mismatch, rule R13)"
            ));
        }
        reject_trivial_check_citation(state, entry_id, check)?;
        if seen.insert(cid.to_string()) {
            cited.push(cid.to_string());
        }
    }
    Ok(cited)
}
