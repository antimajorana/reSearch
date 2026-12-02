//! Pure event-parsing helpers for incremental [`crate::solve_state::SolveState`] folding.
//! Extracted from `solve_state.rs` so both modules stay well below the 600-line ceiling.

use crate::proof_dag::effective_verification_verdict;
use crate::solve_dropped_deps::DroppedDependency;
use crate::solve_model::{
    AckKind, CheckpointReason, Claim, CriterionOutcome, EvidenceQuoteRecord, ModelCallsBreakdown,
    PauseReason, QuoteRef, ReceiptProcess, RestsOnSummary, ReviewIndependence, ReviewVerdict,
    SolveAck, SolveCheckpoint, SolveDone, SolveDoneStatus, SolveEntry, SolveLockedTarget,
    SolvePaused, SolveReceipt, SolveReview, StepEntryType, StepOrigin, TranscriptionMeta,
};
use crate::solve_state::InFlightTool;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn string_vec(p: &Value, key: &str) -> Vec<String> {
    p.get(key)
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

pub(crate) fn extract_exprs_out(p: &Value) -> Vec<String> {
    match p.get("exprs_out") {
        Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

pub(super) fn parse_solve_target(seq: u64, p: &Value) -> Option<SolveLockedTarget> {
    let mut target: SolveLockedTarget = serde_json::from_value(p.clone()).ok()?;
    target.seq = seq;
    Some(target)
}

pub(super) fn parse_proof_entry(seq: u64, p: &Value) -> Option<SolveEntry> {
    let entry_id = p.get("entry_id").and_then(Value::as_str)?.trim().to_string();
    if entry_id.is_empty() {
        return None;
    }
    let entry_type: StepEntryType = p
        .get("entry_type")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(StepEntryType::Derivation);
    let claims: Vec<Claim> = p
        .get("claims")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let origin: Option<StepOrigin> =
        p.get("origin").and_then(|v| serde_json::from_value(v.clone()).ok());
    let source_ref: Option<QuoteRef> =
        p.get("source_ref").and_then(|v| serde_json::from_value(v.clone()).ok());
    let transcription: Option<TranscriptionMeta> =
        p.get("transcription").and_then(|v| serde_json::from_value(v.clone()).ok());
    let blocked_reason = p
        .get("blocked_reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(SolveEntry {
        entry_id,
        seq,
        entry_type,
        summary: p.get("summary").and_then(Value::as_str).unwrap_or_default().to_string(),
        details: p.get("details").and_then(Value::as_str).unwrap_or_default().to_string(),
        latex: p.get("latex").and_then(Value::as_str).map(str::to_string),
        depends_on: string_vec(p, "depends_on"),
        derived_depends_on: string_vec(p, "derived_depends_on"),
        tool_call_ref: p.get("tool_call_ref").and_then(Value::as_str).map(str::to_string),
        tool_call_refs: string_vec(p, "tool_call_refs"),
        claims,
        claim_sha256: p.get("claim_sha256").and_then(Value::as_str).map(str::to_string),
        entry_sha256: p.get("entry_sha256").and_then(Value::as_str).map(str::to_string),
        origin,
        source_ref,
        transcription,
        superseded_by: None,
        blocked_reason,
    })
}

pub(super) fn parse_proof_verification(seq: u64, p: &Value) -> Option<SolveReview> {
    let target_entry_id = p.get("target_entry_id").and_then(Value::as_str)?.to_string();
    let verdict = match effective_verification_verdict(p) {
        Some("accepted") => ReviewVerdict::Accepted,
        Some("rejected") => ReviewVerdict::Rejected,
        Some("incomplete") => ReviewVerdict::Incomplete,
        _ => ReviewVerdict::Pending,
    };
    let independence: Option<ReviewIndependence> =
        p.get("independence").and_then(|v| serde_json::from_value(v.clone()).ok());
    let issues = p.get("issues").and_then(Value::as_array).cloned().unwrap_or_default();
    Some(SolveReview {
        seq,
        target_entry_id,
        entry_sha256: p.get("entry_sha256").and_then(Value::as_str).map(str::to_string),
        verdict,
        independence,
        verifier_model: p.get("verifier_model").and_then(Value::as_str).map(str::to_string),
        checks_cited: string_vec(p, "checks_cited"),
        model_calls_used: p.get("model_calls_used").and_then(Value::as_u64).map(|n| n as u32),
        issues,
        counterexample: p.get("counterexample").and_then(Value::as_str).map(str::to_string),
    })
}

pub(super) fn parse_solve_ack(seq: u64, p: &Value) -> Option<SolveAck> {
    let entry_id = p.get("entry_id").and_then(Value::as_str)?.to_string();
    let kind: AckKind = serde_json::from_value(p.get("kind")?.clone()).ok()?;
    let entry_sha256 = p.get("entry_sha256").and_then(Value::as_str)?.to_string();
    Some(SolveAck { seq, entry_id, kind, entry_sha256 })
}

pub(super) fn parse_evidence_quote(seq: u64, p: &Value) -> Option<EvidenceQuoteRecord> {
    let ocr = p.get("ocr").and_then(Value::as_bool).unwrap_or(false)
        || p.get("scanned").and_then(Value::as_bool).unwrap_or(false)
        || p.get("source_kind").and_then(Value::as_str) == Some("ocr");
    let user_attached = p.get("by").and_then(Value::as_str) == Some("user");
    Some(EvidenceQuoteRecord {
        seq,
        source_id: p.get("source_id").and_then(Value::as_str)?.to_string(),
        path: p.get("path").and_then(Value::as_str)?.to_string(),
        start_line: p.get("start_line").and_then(Value::as_u64)? as usize,
        end_line: p.get("end_line").and_then(Value::as_u64)? as usize,
        file_sha256: p.get("file_sha256").and_then(Value::as_str)?.to_string(),
        quote_sha256: p.get("quote_sha256").and_then(Value::as_str)?.to_string(),
        ocr,
        user_attached,
    })
}

pub(super) fn parse_tool_result(
    seq: u64,
    p: &Value,
    in_flight: &mut BTreeMap<String, InFlightTool>,
) -> Option<(SolveReceipt, bool)> {
    let call_id = p.get("call_id").and_then(Value::as_str)?.to_string();
    let ok = p.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let inflight = in_flight.remove(&call_id);
    let tool = inflight
        .as_ref()
        .map(|f| f.tool.clone())
        .or_else(|| p.get("tool").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let caller = inflight.as_ref().and_then(|f| f.caller.clone());
    let request_seq = inflight.map(|f| f.request_seq);

    let result = p.get("result");
    let result_blob = result
        .and_then(|r| r.get("blob"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let decoded: Option<Value> = match result {
        Some(r) if r.get("inline").and_then(Value::as_str).is_some() => {
            r.get("inline").and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok())
        }
        Some(_) if result_blob.is_some() => None,
        Some(r) if r.is_object() => Some(r.clone()),
        _ => None,
    };

    let meta = decoded.as_ref().unwrap_or(p);
    let code_sha256 = meta
        .get("code_sha256")
        .or_else(|| p.get("code_sha256"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let wall_ms = meta.get("wall_ms").or_else(|| p.get("wall_ms")).and_then(Value::as_u64);
    let process: Option<ReceiptProcess> = p
        .get("process")
        .or_else(|| meta.get("process"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .or(match caller.as_deref() {
            Some("verifier:solve" | "worker:blind_compute") => Some(ReceiptProcess::Verifier),
            Some("host:check") => Some(ReceiptProcess::Check),
            _ => None,
        });
    let exprs_out = extract_exprs_out(meta);
    let env = meta.get("env").or_else(|| p.get("env")).cloned();

    let sympy_succeeded = ok
        && match &decoded {
            Some(v) => v.get("value").is_some() && v["error"].is_null(),
            None => result_blob.is_some(),
        };

    let receipt = SolveReceipt {
        call_id,
        tool,
        request_seq,
        result_seq: seq,
        ok,
        code_sha256,
        wall_ms,
        process,
        exprs_out,
        env,
        result_blob,
    };
    Some((receipt, sympy_succeeded))
}

pub(super) fn parse_solve_paused(seq: u64, p: &Value) -> Option<SolvePaused> {
    let reason: PauseReason = serde_json::from_value(p.get("reason")?.clone()).ok()?;
    Some(SolvePaused {
        seq,
        reason,
        leg: p.get("leg").and_then(Value::as_u64).unwrap_or(0) as u32,
        turn: p.get("turn").and_then(Value::as_u64).unwrap_or(0) as u32,
        model_calls_used: p.get("model_calls_used").and_then(Value::as_u64).unwrap_or(0) as u32,
        open_items: p.get("open_items").and_then(Value::as_array).cloned().unwrap_or_default(),
    })
}

pub(super) fn parse_solve_checkpoint(seq: u64, p: &Value) -> Option<SolveCheckpoint> {
    let reason: CheckpointReason = serde_json::from_value(p.get("reason")?.clone()).ok()?;
    Some(SolveCheckpoint {
        seq,
        leg: p.get("leg").and_then(Value::as_u64).unwrap_or(0) as u32,
        upto_seq: p.get("upto_seq").and_then(Value::as_u64).unwrap_or(0),
        brief_blob: p.get("brief_blob").and_then(Value::as_str)?.to_string(),
        brief_sha256: p.get("brief_sha256").and_then(Value::as_str)?.to_string(),
        reason,
    })
}

pub(super) fn parse_solve_done(seq: u64, p: &Value) -> Option<SolveDone> {
    let status: SolveDoneStatus = serde_json::from_value(p.get("status")?.clone()).ok()?;
    let criteria: Vec<CriterionOutcome> = p
        .get("criteria")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let rests_on: RestsOnSummary = p
        .get("rests_on")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let model_calls: ModelCallsBreakdown = p
        .get("model_calls")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let summary_markdown = p
        .get("summary_markdown")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let open_items = string_vec(p, "open_items");
    let dropped_dependencies: Vec<DroppedDependency> = p
        .get("dropped_dependencies")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    Some(SolveDone {
        seq,
        final_entry_id: p.get("final_entry_id").and_then(Value::as_str)?.to_string(),
        own_tier: p.get("own_tier").and_then(Value::as_str)?.to_string(),
        effective_tier: p.get("effective_tier").and_then(Value::as_str)?.to_string(),
        criteria,
        rests_on,
        status,
        model_calls,
        summary_markdown,
        open_items,
        dropped_dependencies,
    })
}
