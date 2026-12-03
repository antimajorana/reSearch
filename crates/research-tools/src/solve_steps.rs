//! Typed `step_record` handler for Solve mode (`solve.md` 5.1, rules R5, R9, R10, R17; package S8).
//!
//! Enforces schema, handle portability & latest-version checks, computation receipt provenance,
//! `depends_on` non-emptiness for derivations/results/final answers, Failed-closure refusal for
//! `final_answer`, F4 `verify_quote_ref` + `lines_sent_with_ledger` on `reference_lookup`, R5 LaTeX
//! rendering strictly from `solve.expr`, host-computed `derived_depends_on`, and atomic hashes.

#[path = "solve_steps_parse.rs"]
mod parse;

use self::parse::parse_step_input;
use crate::lines_sent::lines_sent_with_ledger;
use crate::proof_closure::{compute_derived_deps, proper_ancestor_ids};
use crate::proof_dag::tool_reference_matches;
use crate::quote_core::{verify_quote_ref, QuoteRef};
use crate::solve_checkpoint::StepNodeState;
use crate::solve_defs::STEP_RECORD;
use crate::solve_model::{
    compute_claim_sha256, compute_entry_sha256, event_kinds, Claim, ClaimForm, ClaimRelation,
    HandleRef, SolveExpr, StepEntryType, StepOrigin, TaskKind,
};
use crate::solve_receipts::{
    build_receipts, has_successful_sympy_receipt, resolve_cited_receipts,
};
use crate::solve_state::SolveState;
use crate::solve_status::{badge_for_step, Tier};
use crate::ResearchEnv;
use ledger::{Event, Ledger};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tools::{CallCtx, ToolHandler};

const EVENT_SCHEMA_VERSION: u32 = 1;

/// Real `step_record` handler (`solve.md` 5.1, package S8).
pub fn step_record_handler(env: Arc<ResearchEnv>) -> Arc<dyn ToolHandler> {
    Arc::new(move |ctx: &CallCtx<'_>, args: &Value| {
        let guard = ctx.ledger.lock().map_err(|_| "ledger lock poisoned".to_string())?;
        run_step_record(&env, &guard, ctx.session, ctx.caller, args)
    })
}

/// Build a [`crate::tool_profile::SolveCheckHost`] wired with S8's real `step_record` handler.
pub fn solve_check_host_s8(
    check_epoch: Arc<dyn tools::WorkerEpoch>,
    env: Arc<ResearchEnv>,
) -> crate::tool_profile::SolveCheckHost {
    crate::tool_profile::SolveCheckHost::new(check_epoch)
        .with_step_record_handler(step_record_handler(env))
}

/// Execute `step_record` synchronously against `ledger` for `session` and `caller`.
pub fn run_step_record(
    env: &ResearchEnv,
    ledger: &Ledger,
    session: &str,
    caller: &str,
    args: &Value,
) -> Result<Value, String> {
    let input = parse_step_input(args)?;
    let events = ledger.read_session(session).map_err(|e| e.to_string())?;
    let state = SolveState::from_events(&events);
    let receipts = build_receipts(&events, Some(ledger));

    for dep in &input.depends_on {
        if !state.entry_index.contains_key(dep) {
            return Err(format!("`depends_on` references unknown step `{dep}`"));
        }
    }
    if matches!(
        input.entry_type,
        StepEntryType::Derivation | StepEntryType::Result | StepEntryType::FinalAnswer
    ) && input.depends_on.is_empty()
    {
        return Err(format!(
            "`{}` step requires non-empty `depends_on` (rule R9)",
            input.entry_type.as_str()
        ));
    }

    let cited = resolve_cited_receipts(&receipts, &input.tool_call_refs)?;
    if input.entry_type.is_computation() && !has_successful_sympy_receipt(&cited) {
        return Err(format!(
            "`{}` step requires at least one successful `sympy_eval` receipt in `tool_call_refs` (rule R10)",
            input.entry_type.as_str()
        ));
    }

    let rendered = validate_and_render_claims(&state, &input.claims)?;
    refuse_subset_claim_duplicate(&state, input.entry_type, &input.claims, &input.depends_on)?;
    let warnings = identical_side_warnings(&state, &input.claims);

    if input.entry_type == StepEntryType::ReferenceLookup {
        let qref = input.source_ref.as_ref().ok_or_else(|| {
            "`reference_lookup` step requires `source_ref` naming a verified `evidence.quote` record (rule R17)"
                .to_string()
        })?;
        verify_reference_quote(env, ledger, session, caller, &events, &state, qref)?;
    } else if let Some(qref) = input.source_ref.as_ref() {
        verify_reference_quote(env, ledger, session, caller, &events, &state, qref)?;
    }

    let entry_id = allocate_next_entry_id(&state);
    let working_handles = handles_with_effective_owners(&state);
    let derived_depends_on = compute_derived_deps(
        &input.claims,
        &input.tool_call_refs,
        &working_handles,
        &state.entries,
        Some(&entry_id),
    );

    if input.entry_type == StepEntryType::FinalAnswer {
        refuse_if_closure_has_failed(&state, &input.depends_on, &derived_depends_on)?;
        refuse_claimless_final(&state, &input.claims, input.source_ref.is_some())?;
    }

    let claim_sha256 = if input.claims.is_empty() {
        None
    } else {
        Some(compute_claim_sha256(&input.claims, |h| {
            state.handles.get(h).map(|e| e.srepr_sha256.as_str())
        })?)
    };
    let entry_sha256 =
        compute_entry_sha256(claim_sha256.as_deref(), &input.summary, &input.details);
    let latex = (!rendered.is_empty()).then(|| rendered.join("; "));

    if let Some(items) = input.plan {
        if state.plan.is_none() {
            ledger
                .append_with_hash(session, event_kinds::SOLVE_PLAN, EVENT_SCHEMA_VERSION, &json!({ "items": items }))
                .map_err(|e| format!("failed to write solve.plan: {e}"))?;
        }
    }

    let mut payload = json!({
        "entry_id": entry_id,
        "entry_type": input.entry_type.as_str(),
        "summary": input.summary,
        "details": input.details,
        "depends_on": input.depends_on,
        "derived_depends_on": derived_depends_on,
        "origin": StepOrigin::Solver,
        "entry_sha256": entry_sha256,
    });
    if let Some(lx) = &latex {
        payload["latex"] = json!(lx);
    }
    if !input.tool_call_refs.is_empty() {
        payload["tool_call_refs"] = json!(input.tool_call_refs);
    }
    if !input.claims.is_empty() {
        payload["claims"] = json!(input.claims);
    }
    if let Some(csh) = &claim_sha256 {
        payload["claim_sha256"] = json!(csh);
    }
    if let Some(sref) = &input.source_ref {
        payload["source_ref"] = json!(sref);
    }
    if let Some(reason) = &input.blocked_reason {
        payload["blocked_reason"] = json!(reason);
    }
    if input.entry_type == StepEntryType::Blocked {
        let reason = input
            .blocked_reason
            .clone()
            .unwrap_or_else(|| input.summary.clone());
        payload["node_state"] = json!(StepNodeState::Blocked { reason });
    }

    let appended = ledger
        .append_with_hash(session, event_kinds::PROOF_ENTRY, EVENT_SCHEMA_VERSION, &payload)
        .map_err(|e| format!("{STEP_RECORD} failed to append proof.entry: {e}"))?;

    let updated_events = ledger.read_session(session).map_err(|e| e.to_string())?;
    let updated_state = SolveState::from_events(&updated_events);
    let badge = badge_for_step(&updated_state, &entry_id);
    let tier = updated_state.tier(&entry_id);
    let own_tier = tier.map(|t| t.own);
    let effective_tier = tier.map(|t| t.effective);
    let own_tier_reason = tier.and_then(|t| explain_unchecked_own_tier(&updated_state, &entry_id, t));
    let node_state = updated_state.node_state(&entry_id);

    let mut out = json!({
        "entry_id": entry_id,
        "seq": appended.seq,
        "entry_type": input.entry_type.as_str(),
        "depends_on": input.depends_on,
        "derived_depends_on": derived_depends_on,
        "rendered": rendered,
        "latex": latex,
        "claim_sha256": claim_sha256,
        "entry_sha256": entry_sha256,
        "own_tier": own_tier,
        "effective_tier": effective_tier,
        "badge": badge,
        "node_state": node_state,
    });
    if let Some(reason) = &input.blocked_reason {
        out["blocked_reason"] = json!(reason);
    }
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    if let Some(reason) = own_tier_reason {
        out["own_tier_reason"] = json!(reason);
    }
    Ok(out)
}

fn single_claim_key(state: &SolveState, claim: &Claim) -> String {
    let lhs_sha = state
        .handles
        .get(&claim.lhs)
        .map(|e| e.srepr_sha256.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(claim.lhs.name.as_str());
    let rhs_sha = state
        .handles
        .get(&claim.rhs)
        .map(|e| e.srepr_sha256.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(claim.rhs.name.as_str());
    let order = claim
        .order
        .as_ref()
        .map(|o| format!("{}:{}:{}", o.variable, o.point, o.n))
        .unwrap_or_default();
    let domain = claim.domain.as_deref().unwrap_or("");
    format!("{:?}|{:?}|{lhs_sha}|{rhs_sha}|{order}|{domain}", claim.form, claim.relation)
}

/// Refuse a step whose claim set is a subset of an active step's claims. A `correction` is
/// exempt (it replaces that step), and so is a `final_answer` that lists the covering step in
/// `depends_on`: the final may restate a checked step's decisive claim (F1/F25), and it still
/// depends on that step, so its effective tier can never exceed the step's tier.
fn refuse_subset_claim_duplicate(
    state: &SolveState,
    entry_type: StepEntryType,
    claims: &[Claim],
    depends_on: &[String],
) -> Result<(), String> {
    if claims.is_empty() || entry_type == StepEntryType::Correction {
        return Ok(());
    }
    let new_set: BTreeSet<String> = claims.iter().map(|c| single_claim_key(state, c)).collect();
    for existing in state.active_entries() {
        if existing.claims.is_empty() {
            continue;
        }
        if entry_type == StepEntryType::FinalAnswer && depends_on.contains(&existing.entry_id) {
            continue;
        }
        let existing_set: BTreeSet<String> =
            existing.claims.iter().map(|c| single_claim_key(state, c)).collect();
        if new_set.is_subset(&existing_set) {
            let id = &existing.entry_id;
            return Err(format!(
                "claims are already covered by active step `{id}` (subset/duplicate claim set); drop these claims and cite `{id}` in `depends_on`, record a `final_answer` that lists `{id}` in `depends_on` (a final answer may restate it), or record a `correction` step and supersede `{id}` via `ledger_supersede`"
            ));
        }
    }
    Ok(())
}

fn identical_side_warnings(state: &SolveState, claims: &[Claim]) -> Vec<String> {
    let mut warnings = Vec::new();
    for (idx, claim) in claims.iter().enumerate() {
        if crate::solve_status::claim_sides_identical(state, claim) {
            warnings.push(format!(
                "claims[{idx}] (`{}` vs `{}`) has identical sides before simplification; host checks will return `trivial` and earn no tier",
                claim.lhs, claim.rhs
            ));
        }
    }
    warnings
}

/// Explain why a step's `own_tier` remained `Unchecked` (for `step_record` results).
pub(crate) fn explain_unchecked_own_tier(
    state: &SolveState,
    entry_id: &str,
    tier: &crate::solve_status::StepTier,
) -> Option<String> {
    if tier.own != Tier::Unchecked {
        return None;
    }
    let entry = state.entry(entry_id)?;
    if entry.claims.is_empty() {
        let expects_claims = entry.source_ref.is_none()
            && matches!(
                entry.entry_type,
                StepEntryType::SymbolicComputation
                    | StepEntryType::NumericalComputation
                    | StepEntryType::Result
                    | StepEntryType::FinalAnswer
                    | StepEntryType::Verification
                    | StepEntryType::Correction
            );
        if expects_claims && entry.entry_type == StepEntryType::FinalAnswer {
            if let Some(kind) = state.setup.as_ref().and_then(|s| final_claims_task_kind(s.task_kind)) {
                return Some(final_answer_needs_claims_reason(kind));
            }
        }
        if expects_claims {
            return Some(
                "step stayed Unchecked: no `claims` were attached, so no host auto-check ran; save both sides with `save_expr` in `sympy_eval` and re-record (or supersede via `ledger_supersede`) this step with `claims` naming those handles"
                    .to_string(),
            );
        }
        return None;
    }
    if let Some(note) = &tier.check_note {
        return Some(format!("step stayed Unchecked: {note}"));
    }
    if entry.claims.iter().any(|c| c.form == ClaimForm::Inequality) {
        return Some(
            "step stayed Unchecked: inequality claims can only run sampled `counterexample_search` (sublabel only, never earns a computed tier); split inequalities from equation claims or seek model/user review"
                .to_string(),
        );
    }
    Some("step stayed Unchecked: not all claims passed a tier-granting check".to_string())
}

/// Task kinds whose `final_answer` must carry checkable `claims` (F25), as their snake_case
/// name. A `prove` conclusion usually has no claim `save_expr` can check, so it is exempt.
fn final_claims_task_kind(task_kind: TaskKind) -> Option<&'static str> {
    match task_kind {
        TaskKind::Calculate => Some("calculate"),
        TaskKind::CheckDerivation => Some("check_derivation"),
        TaskKind::Prove => None,
    }
}

/// Gate (F25): refuse a claim-less, unsourced `final_answer` under `calculate` or
/// `check_derivation`. Such a final stays Unchecked even when every dependency is Verified,
/// so accepting it only defers the problem to `solve_finish`.
fn refuse_claimless_final(state: &SolveState, claims: &[Claim], has_source: bool) -> Result<(), String> {
    if !claims.is_empty() || has_source {
        return Ok(());
    }
    let Some(kind) = state.setup.as_ref().and_then(|s| final_claims_task_kind(s.task_kind)) else {
        return Ok(());
    };
    Err(format!(
        "`final_answer` requires `claims` for task kind `{kind}`: save both sides with `save_expr` in `sympy_eval` and attach `claims` naming those handles (a final answer may restate a checked step's claim if it lists that step in `depends_on`), or use entry_type `result` for a prose verdict"
    ))
}

/// Advisory for a claim-less `final_answer` recorded before the F25 gate existed (legacy
/// ledgers): the final itself must carry checkable `claims`; checked dependencies do not lift it.
fn final_answer_needs_claims_reason(kind: &str) -> String {
    format!(
        "step stayed Unchecked: this `final_answer` has no `claims`, so no host auto-check ran, and a claim-less `final_answer` stays Unchecked even when every step it depends on is Verified. For task kind `{kind}` the `final_answer` itself must carry checkable `claims` stating the target: save both sides with `save_expr` in `sympy_eval`, record a new `final_answer` whose own `claims` name those handles (it may restate a checked step's claim if it lists that step in `depends_on`), then supersede this one via `ledger_supersede`"
    )
}

fn validate_and_render_claims(state: &SolveState, claims: &[Claim]) -> Result<Vec<String>, String> {
    let mut latest: BTreeMap<&str, u32> = BTreeMap::new();
    for h in state.handles.keys() {
        latest
            .entry(h.name.as_str())
            .and_modify(|v| *v = (*v).max(h.version))
            .or_insert(h.version);
    }

    let mut rendered = Vec::with_capacity(claims.len());
    for (idx, claim) in claims.iter().enumerate() {
        for (side, href) in [("lhs", &claim.lhs), ("rhs", &claim.rhs)] {
            let expr = state
                .handles
                .get(href)
                .ok_or_else(|| format!("claims[{idx}].{side} names unknown handle `{href}`"))?;
            if !expr.portable {
                return Err(format!(
                    "claims[{idx}].{side} handle `{href}` is non-portable and cannot anchor a claim"
                ));
            }
            if let Some(&max_v) = latest.get(href.name.as_str()) {
                if href.version < max_v {
                    return Err(format!(
                        "claims[{idx}].{side} handle `{href}` is superseded by `{}@{max_v}`",
                        href.name
                    ));
                }
            }
        }
        let lhs_tex = &state.handles[&claim.lhs].latex;
        let rhs_tex = &state.handles[&claim.rhs].latex;
        let line = if claim.form == ClaimForm::Value && claim.lhs == claim.rhs {
            lhs_tex.clone()
        } else {
            let rel = match claim.relation {
                ClaimRelation::Eq => "=",
                ClaimRelation::Le => "\\le",
                ClaimRelation::Ge => "\\ge",
                ClaimRelation::Approx => "\\approx",
            };
            format!("{lhs_tex} {rel} {rhs_tex}")
        };
        rendered.push(line);
    }
    Ok(rendered)
}

fn verify_reference_quote(
    env: &ResearchEnv,
    ledger: &Ledger,
    session: &str,
    caller: &str,
    events: &[Event],
    state: &SolveState,
    qref: &QuoteRef,
) -> Result<(), String> {
    let seq = qref
        .evidence_seq
        .ok_or_else(|| "`source_ref` requires `evidence_seq`".to_string())?;
    let rec = state
        .quotes
        .get(&seq)
        .filter(|r| r.matches_ref(qref))
        .ok_or_else(|| {
            format!("`source_ref` does not match an `evidence.quote` record at seq {seq}")
        })?;
    let quote_ev = events
        .iter()
        .find(|ev| ev.seq == seq && ev.kind == event_kinds::EVIDENCE_QUOTE)
        .ok_or_else(|| format!("missing `evidence.quote` ledger event at seq {seq}"))?;
    let quote_text = quote_ev
        .payload
        .get("quote")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`evidence.quote` at seq {seq} has no quote text"))?;

    verify_quote_ref(&env.sandbox(), session, events, qref, quote_text)
        .map_err(|fault| format!("`source_ref` quote verification failed: {fault}"))?;

    let sent = lines_sent_with_ledger(events, Some(ledger), None);
    if !sent.covers(
        caller,
        &rec.source_id,
        &rec.path,
        &rec.file_sha256,
        rec.start_line,
        rec.end_line,
    ) {
        return Err(format!(
            "lines {}-{} of `{}` (source `{}`) were never sent to caller `{caller}` (rule R17)",
            rec.start_line, rec.end_line, rec.path, rec.source_id
        ));
    }
    Ok(())
}

fn allocate_next_entry_id(state: &SolveState) -> String {
    let mut next_num = state
        .entries
        .iter()
        .filter_map(|e| e.entry_id.strip_prefix("e-").and_then(|n| n.parse::<u64>().ok()))
        .max()
        .unwrap_or(0)
        + 1;
    let mut candidate = format!("e-{next_num}");
    while state.entry_index.contains_key(&candidate) {
        next_num += 1;
        candidate = format!("e-{next_num}");
    }
    candidate
}

fn handles_with_effective_owners(state: &SolveState) -> BTreeMap<HandleRef, SolveExpr> {
    let mut out = state.handles.clone();
    for expr in out.values_mut() {
        if expr.owner_entry.is_some() {
            continue;
        }
        let owner = state.active_entries().into_iter().find(|entry| {
            entry
                .tool_call_ref
                .iter()
                .chain(entry.tool_call_refs.iter())
                .any(|r| {
                    tool_reference_matches(
                        r,
                        &expr.produced_by.call_id,
                        expr.produced_by.result_seq,
                    )
                })
        });
        if let Some(entry) = owner {
            expr.owner_entry = Some(entry.entry_id.clone());
        }
    }
    out
}

fn refuse_if_closure_has_failed(
    state: &SolveState,
    depends_on: &[String],
    derived_depends_on: &[String],
) -> Result<(), String> {
    let mut failed = BTreeSet::new();
    let roots: Vec<&str> = depends_on
        .iter()
        .chain(derived_depends_on.iter())
        .map(String::as_str)
        .collect();
    for root in roots {
        if state
            .tier(root)
            .is_some_and(|t| t.effective == Tier::Failed || t.own == Tier::Failed)
        {
            failed.insert(root.to_string());
        }
        for anc in proper_ancestor_ids(&state.entries, root) {
            if state
                .tier(&anc)
                .is_some_and(|t| t.effective == Tier::Failed || t.own == Tier::Failed)
            {
                failed.insert(anc);
            }
        }
    }
    if !failed.is_empty() {
        let ids: Vec<String> = failed.into_iter().collect();
        return Err(format!(
            "cannot record `final_answer`: closure contains Failed step(s): {}",
            ids.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "solve_steps_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "solve_steps_supersede_tests.rs"]
mod supersede_tests;
