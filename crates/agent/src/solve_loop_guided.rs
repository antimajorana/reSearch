//! Tool filtering, turn caps, and reply guards for guided `Work together` Solve turns.

use super::SolveLoopConfig;
use crate::interaction::ask_user_tool_spec;
use crate::runner::{tool_defs_json, Audit};
use crate::solve_prompts::{invalid_guided_reply, GuidedSolveTurn};
use crate::transport::{ContentBlock, ModelResponse, StopReason, ToolSpec};
use research_tools::solve_defs::SOLVE_FINISH;
use research_tools::solve_gates::PauseTrigger;
use research_tools::solve_model::{PauseReason, SolveSetup};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use tools::{Router, ToolDef};

const REVIEW_READ_ONLY_TOOLS: &[&str] = &[
    "sympy_eval",
    "check_run",
    "expr_show",
    "check_expression_sanity",
    "ledger_query",
    "read_paper_lines",
    "search_paper_passages",
    "lean_verify",
    "external_cas_eval",
];

/// Filter `all` tool specs according to the active guided turn policy:
/// - `"approaches"` / `"recap"`: no tools.
/// - `"review"`: strictly read-only/verification tools plus `mcp_ext__*`.
/// - other guided turns (`"step"`, `"revise"`, `"check"`, `"challenge"`, `"explain"`):
///   all registered `solve/1` and host tools except `solve_finish`.
pub(super) fn filter_guided_tools(turn: &GuidedSolveTurn, all: Vec<ToolSpec>) -> Vec<ToolSpec> {
    if !turn.allows_tools() {
        return Vec::new();
    }
    if turn.is_read_only_review() {
        return all
            .into_iter()
            .filter(|spec| {
                REVIEW_READ_ONLY_TOOLS.contains(&spec.name.as_str())
                    || spec.name.starts_with("mcp_ext__")
            })
            .collect();
    }
    all.into_iter()
        .filter(|spec| spec.name != SOLVE_FINISH)
        .collect()
}

pub(super) fn guided_tool_defs_json(
    guided: Option<&GuidedSolveTurn>,
    defs: &[&ToolDef],
) -> Vec<Value> {
    let Some(turn) = guided else {
        return tool_defs_json(defs);
    };
    let specs: Vec<ToolSpec> = defs
        .iter()
        .map(|d| ToolSpec {
            name: d.id.clone(),
            description: d.description.clone(),
            input_schema: d.input_schema.clone(),
        })
        .collect();
    let allowed: BTreeSet<String> = filter_guided_tools(turn, specs)
        .into_iter()
        .map(|s| s.name)
        .collect();
    let filtered: Vec<&ToolDef> = defs
        .iter()
        .copied()
        .filter(|d| allowed.contains(&d.id))
        .collect();
    tool_defs_json(&filtered)
}

pub(super) fn build_tool_specs(router: &Router, cfg: &SolveLoopConfig<'_>) -> Vec<ToolSpec> {
    let mut tool_specs: Vec<ToolSpec> = router
        .registry()
        .defs()
        .iter()
        .map(|d| ToolSpec {
            name: d.id.clone(),
            description: d.description.clone(),
            input_schema: d.input_schema.clone(),
        })
        .collect();
    if cfg.human.is_some() {
        tool_specs.push(ask_user_tool_spec());
    }
    if let Some(hooks) = cfg.hooks {
        tool_specs.extend(hooks.extra_tool_specs());
    }
    if let Some(turn) = cfg.guided() {
        tool_specs = filter_guided_tools(turn, tool_specs);
    }
    tool_specs
}

pub(super) fn initial_user_text(cfg: &SolveLoopConfig<'_>, setup: &SolveSetup) -> String {
    if let Some(turn) = cfg.guided() {
        turn.message.clone()
    } else if cfg.prompt.trim().is_empty() {
        let stmt = setup.statement.trim();
        if stmt.is_empty() {
            "Solve the problem stated in the instructions.".to_string()
        } else {
            format!("Solve the problem stated in the instructions.\n\n## Problem\n{stmt}")
        }
    } else {
        cfg.prompt.clone()
    }
}

pub(super) fn guided_leg_cap_trigger(
    cfg: &SolveLoopConfig<'_>,
    setup: &SolveSetup,
    turns_used: u32,
) -> Option<PauseTrigger> {
    let turn = cfg.guided()?;
    let cap = cfg.max_leg_turns(setup);
    (turns_used >= cap).then(|| PauseTrigger {
        reason: PauseReason::LegCap,
        message: format!(
            "guided `{}` turn reached its per-turn model-call limit ({cap})",
            turn.action
        ),
        open_items: Vec::new(),
    })
}

pub(super) fn check_guided_reply(
    audit: &mut Audit<'_>,
    cfg: &SolveLoopConfig<'_>,
    resp: &ModelResponse,
    turn_num: u32,
    allowed_specs: &[ToolSpec],
) -> Result<Option<PauseTrigger>, String> {
    let Some(guided) = cfg.guided() else {
        return Ok(None);
    };
    if let Some(trigger) = invalid_guided_reply(resp, guided.allows_tools()) {
        audit.emit(
            "model.error",
            json!({ "message": trigger.message, "turn": turn_num, "kind": "guided_reply" }),
        )?;
        return Ok(Some(trigger));
    }
    if guided.allows_tools() && resp.stop_reason == StopReason::ToolUse {
        let allowed: BTreeSet<&str> = allowed_specs.iter().map(|s| s.name.as_str()).collect();
        for block in &resp.content {
            if let ContentBlock::ToolUse { name, .. } = block {
                if !allowed.contains(name.as_str()) {
                    let trigger = PauseTrigger {
                        reason: PauseReason::ApprovalNeeded,
                        message: format!(
                            "tool `{name}` is withheld during guided `{}` turns; no tool ran",
                            guided.action
                        ),
                        open_items: vec![json!({
                            "kind": "guided_tool_withheld",
                            "action": guided.action,
                            "tool": name,
                        })],
                    };
                    audit.emit(
                        "model.error",
                        json!({ "message": trigger.message, "turn": turn_num, "kind": "guided_reply" }),
                    )?;
                    return Ok(Some(trigger));
                }
            }
        }
    }
    Ok(None)
}
