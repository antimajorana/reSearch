//! Validation plan candidate scanning and evaluation routes extracted from `validation_plans.rs`.

use super::math::{parse_decimal, sample_level, Comparator, Decimal};
use super::{
    bad, body, conflict, evaluation_event, internal, snapshot_plan, with_plan_readonly,
    with_plan_readwrite, Axis, Protocol, StoredPlan, EVALUATION_KIND, SCHEMA_VERSION,
};
use crate::routes_session::ApiResult;
use crate::state::DesktopState;
use ledger::{Event, Ledger};
use research_tools::proof_dag::tool_reference_matches;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

#[derive(Serialize)]
struct Candidate<'a> {
    session_id: &'a str,
    entry_id: &'a str,
    entry_seq: u64,
    entry_hash: &'a str,
    entry_summary: &'a str,
    request_seq: u64,
    request_hash: &'a str,
    result_seq: u64,
    result_hash: &'a str,
    call_id: &'a str,
    axis: Axis,
    value: String,
}

fn result_value(slot: &Value, ledger: &Ledger) -> Option<Value> {
    if let Some(text) = slot["inline"].as_str() {
        serde_json::from_str(text).ok()
    } else if let Some(hash) = slot["blob"].as_str() {
        let bytes = ledger.get_blob(hash).ok()?;
        serde_json::from_slice(&bytes).ok()
    } else {
        slot.is_object().then(|| slot.clone())
    }
}

fn candidate_value(result: &Value, protocol: &Protocol) -> Option<String> {
    if result.get("value").is_none()
        || !result["error"].is_null()
        || result["validation_truncated"] == true
    {
        return None;
    }
    let report = &result["validation"];
    if report["schema_version"] != SCHEMA_VERSION
        || report["kind"] != "numerical_convergence"
        || report["axis"] != protocol.axis.as_str()
        || report["status"] != "within_tolerance"
        || report["stable"] != true
    {
        return None;
    }
    let reported_atol = Decimal::parse(report["atol"].as_str()?)?;
    let reported_rtol = Decimal::parse(report["rtol"].as_str()?)?;
    let atol = Decimal::parse(&protocol.atol)?;
    let rtol = Decimal::parse(&protocol.rtol)?;
    if reported_atol.negative_flag()
        || reported_rtol.negative_flag()
        || reported_atol.magnitude().compare(atol.magnitude()) == Ordering::Greater
        || reported_rtol.magnitude().compare(rtol.magnitude()) == Ordering::Greater
    {
        return None;
    }
    let samples = report["samples"].as_array()?;
    let tail = usize::try_from(report["tail"].as_u64()?).ok()?;
    if !(1..=31).contains(&tail)
        || !(tail + 1..=32).contains(&samples.len())
        || samples.iter().any(|sample| !sample["error"].is_null())
        || !samples
            .iter()
            .rev()
            .take(tail)
            .all(|sample| sample["passes"] == true)
    {
        return None;
    }
    let levels = samples
        .iter()
        .map(|sample| sample_level(sample, protocol.axis))
        .collect::<Option<Vec<_>>>()?;
    if !levels
        .windows(2)
        .all(|pair| pair[0].compare(&pair[1]) == Ordering::Less)
    {
        return None;
    }
    let values = samples
        .iter()
        .map(|sample| Decimal::parse(sample["value"].as_str()?))
        .collect::<Option<Vec<_>>>()?;
    let stable = values[values.len() - tail - 1..].windows(2).all(|pair| {
        let (previous, next) = (&pair[0], &pair[1]);
        let scale = if previous.magnitude().compare(next.magnitude()) == Ordering::Greater {
            previous.magnitude()
        } else {
            next.magnitude()
        };
        let limit = reported_atol
            .magnitude()
            .add(&reported_rtol.magnitude().multiply(scale));
        previous.absolute_difference(next).compare(&limit) != Ordering::Greater
    });
    if !stable {
        return None;
    }
    samples.last()?["value"].as_str().map(str::to_string)
}

fn candidates<'a>(
    plan: &'a StoredPlan,
    ledger: &Ledger,
    events: &'a [Event],
    commit_seq: u64,
) -> Vec<Candidate<'a>> {
    let axis = plan.protocol.axis;
    let mut requests = HashMap::new();
    let mut results = Vec::new();
    let mut retired = HashSet::new();
    let mut rejected = HashSet::new();
    for event in events {
        let call = event.payload["call_id"].as_str();
        let entry = event.payload["entry_id"].as_str();
        match event.kind.as_str() {
            "tool.request" => {
                if let Some(call) = call {
                    requests.insert(call, event);
                }
            }
            "tool.result" | "tool.denied" => {
                let Some(call) = call else { continue };
                let Some(request) = requests.remove(call) else {
                    continue;
                };
                if event.kind == "tool.result" {
                    let value = if request.seq > commit_seq
                        && request.payload["tool"] == "sympy_eval"
                        && event.payload["ok"] == true
                    {
                        result_value(&event.payload["result"], ledger)
                            .and_then(|result| candidate_value(&result, &plan.protocol))
                    } else {
                        None
                    };
                    results.push((call, request, event, value));
                }
            }
            "proof.supersede" => {
                if let Some(entry) = entry {
                    retired.insert(entry);
                }
            }
            "proof.verification" => {
                if let Some(entry) = event.payload["target_entry_id"].as_str() {
                    match research_tools::effective_verification_verdict(&event.payload) {
                        Some("rejected") => {
                            rejected.insert(entry);
                        }
                        Some("accepted") => {
                            rejected.remove(entry);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    events
        .iter()
        .rev()
        .filter(|event| {
            event.seq > commit_seq
                && event.kind == "proof.entry"
                && matches!(
                    event.payload["entry_type"].as_str(),
                    Some("numerical_computation" | "result")
                )
        })
        .filter_map(|entry| {
            let entry_id = entry.payload["entry_id"].as_str()?;
            if retired.contains(entry_id) || rejected.contains(entry_id) {
                return None;
            }
            let reference = entry.payload["tool_call_ref"].as_str()?;
            let mut matches = results.iter().filter(|(call, _, result, _)| {
                result.seq < entry.seq && tool_reference_matches(reference, call, result.seq)
            });
            let (call, request, result, value) = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            Some(Candidate {
                session_id: &plan.protocol.session_id,
                entry_id,
                entry_seq: entry.seq,
                entry_hash: &entry.event_hash,
                entry_summary: entry.payload["summary"].as_str().unwrap_or_default(),
                request_seq: request.seq,
                request_hash: &request.event_hash,
                result_seq: result.seq,
                result_hash: &result.event_hash,
                call_id: call,
                axis,
                value: value.as_ref()?.clone(),
            })
        })
        .collect()
}

pub(crate) fn handle_candidates(
    state: &DesktopState,
    project_id: &str,
    plan_id: &str,
) -> ApiResult {
    with_plan_readonly(
        state,
        project_id,
        plan_id,
        |plan, ledger, events, commit| {
            let candidates = candidates(plan, ledger, events, commit.seq);
            Ok((
                200,
                json!({ "candidates": candidates.into_iter().take(100).collect::<Vec<_>>() }),
            ))
        },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvaluationInput {
    entry_id: String,
    result_seq: u64,
}

pub(crate) fn handle_evaluate(
    state: &DesktopState,
    project_id: &str,
    plan_id: &str,
    bytes: &[u8],
) -> ApiResult {
    let input: EvaluationInput = body(bytes)?;
    with_plan_readwrite(
        state,
        project_id,
        plan_id,
        |plan, ledger, events, commit| {
            if let Some(evaluation) = evaluation_event(plan, commit, events)? {
                if evaluation.payload["evaluation"]["entry_id"] == input.entry_id
                    && evaluation.payload["evaluation"]["result_seq"] == input.result_seq
                {
                    return snapshot_plan(plan, events)
                        .map(|value| (200, value.unwrap_or(Value::Null)));
                }
                return Err(conflict(
                    "this validation plan already evaluated its frozen candidate",
                ));
            }
            let candidate = candidates(plan, ledger, events, commit.seq).into_iter()
                .find(|candidate| candidate.entry_id == input.entry_id && candidate.result_seq == input.result_seq)
                .ok_or_else(|| bad("select an eligible linked numerical result recorded after the plan was committed"))?;
            let comparator = Comparator::new(plan)?;
            let value = parse_decimal(&candidate.value, "candidate value")?;
            let accepted = comparator.known_pass_passed
                && comparator.planted_fail_rejected
                && comparator.matches(&value);
            let status = if accepted { "accepted" } else { "rejected" };
            let mut evaluation = json!(candidate);
            evaluation["known_pass_passed"] = json!(comparator.known_pass_passed);
            evaluation["planted_fail_rejected"] = json!(comparator.planted_fail_rejected);
            evaluation["snapshot_head_hash"] = json!(events.last().map(|event| &event.event_hash));
            let receipt = ledger
                .append_with_hash(
                    &plan.protocol.session_id,
                    EVALUATION_KIND,
                    SCHEMA_VERSION,
                    &json!({
                        "project_id": project_id,
                        "plan_id": plan_id,
                        "commit_hash": commit.event_hash,
                        "status": status,
                        "evaluation": evaluation,
                    }),
                )
                .map_err(|error| {
                    internal(format!("could not record validation evaluation: {error}"))
                })?;
            evaluation["evaluation_seq"] = json!(receipt.seq);
            evaluation["evaluation_hash"] = json!(receipt.event_hash);
            let mut public = plan.public_fields(commit.seq, &commit.event_hash);
            public["status"] = json!(status);
            public["evaluation"] = evaluation;
            Ok((200, public))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn protocol(atol: &str, rtol: &str) -> Protocol {
        Protocol {
            session_id: "s-example".into(),
            claim: "Refinement estimate".into(),
            candidate_method: "Grid integration".into(),
            reference_method: "Closed-form primitive".into(),
            axis: Axis::Resolution,
            atol: atol.into(),
            rtol: rtol.into(),
        }
    }

    #[test]
    fn candidate_requires_sample_stability_under_the_frozen_tolerance() {
        let mut value = json!({
            "value": "recorded report",
            "validation": {
                "schema_version": 1, "kind": "numerical_convergence",
                "axis": "resolution", "status": "within_tolerance",
                "stable": true, "atol": "0.001", "rtol":"0", "tail": 1,
                "samples": [
                    { "level": "4", "value": "1", "error": null },
                    { "level": "8", "value": "1.01", "passes": true, "error": null },
                ]
            }
        });
        let protocol = protocol("0.001", "0");
        assert_eq!(candidate_value(&value, &protocol), None);
        value["validation"]["samples"][1]["value"] = json!("1.001");
        assert_eq!(candidate_value(&value, &protocol).as_deref(), Some("1.001"));
        value["validation"]["atol"] = json!("0.0001");
        assert_eq!(candidate_value(&value, &protocol), None);
    }

    #[test]
    fn candidate_requires_strictly_increasing_levels_in_the_axis_range() {
        let mut value = json!({
            "value": "recorded report",
            "validation": {
                "schema_version": 1, "kind": "numerical_convergence",
                "axis": "resolution", "status": "within_tolerance",
                "stable": true, "atol": "0.001", "rtol":"0", "tail": 1,
                "samples": [
                    { "level": "4", "value": "1", "error": null },
                    { "level": "1e9", "value": "1", "passes": true, "error": null },
                ]
            }
        });
        let mut protocol = protocol("0.001", "0");
        assert!(candidate_value(&value, &protocol).is_some());
        for invalid in [
            json!("4.0"),
            json!("3"),
            json!("1.000000001e9"),
            Value::Null,
        ] {
            value["validation"]["samples"][1]["level"] = invalid;
            assert!(candidate_value(&value, &protocol).is_none());
        }
        protocol.axis = Axis::Precision;
        value["validation"]["axis"] = json!("precision");
        value["validation"]["samples"][0]["level"] = json!(4);
        value["validation"]["samples"][1]["level"] = json!(256);
        assert!(candidate_value(&value, &protocol).is_some());
        for invalid in [json!(257), json!(2), json!(4.5), json!("8")] {
            value["validation"]["samples"][1]["level"] = invalid;
            assert!(candidate_value(&value, &protocol).is_none());
        }
    }
}
