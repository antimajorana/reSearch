//! Core cited-premise types, validation, entry payload builders, and read-only
//! SolveState citation collectors for structured mode-to-mode hand-offs (Lesson 5).
//!
//! Pure code: zero I/O, zero network, zero model calls.
//! Rule 2: `CitedPremiseSpec` enforces `#[serde(deny_unknown_fields)]` so badges,
//! tiers, and verdicts can never be smuggled across a hand-over.
//! Word rule (R22): cited premises always carry `wording::BADGE_CITED` (never `"Verified"`).

use crate::paper_key::Mode;
use crate::quote_core::{clip_quote, clip_to_chars, QuoteRef};
use crate::sandbox::validate_session_id;
use crate::solve_badge::wording;
use crate::solve_model::{compute_entry_sha256, StepEntryType, StepOrigin};
use crate::solve_state::SolveState;
use crate::solve_status::{badge_for_step, Tier};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_CITED_PREMISES: usize = 64;
pub const MAX_PREMISE_ID_CHARS: usize = 64;
pub const MAX_PREMISE_LABEL_CHARS: usize = 160;
pub const MAX_PREMISE_TEXT_CHARS: usize = 4_000;
pub const MAX_PREMISE_EXCERPT_CHARS: usize = 300;

/// Structured premise carried from an origin mode (Explore / Investigate) into Solve setup.
///
/// `#[serde(deny_unknown_fields)]` ensures `tier`, `badge`, or `verdict` can never be smuggled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CitedPremiseSpec {
    pub id: String,
    pub role: String,
    pub from_mode: Mode,
    pub from_session: String,
    pub from_node_id: String,
    pub label: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_ref: Option<QuoteRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_key: Option<String>,
}

/// Read-only summary of a genuinely `Cited` active entry in [`SolveState`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitedInputSummary {
    pub entry_id: String,
    pub summary: String,
    pub source_id: String,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub file_sha256: String,
    pub quote_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_seq: Option<u64>,
    pub badge_label: String,
    pub tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    pub ocr: bool,
}

/// Section heading for inherited premises grouped by origin mode.
pub fn premise_section_heading(from_mode: Mode) -> &'static str {
    match from_mode {
        Mode::Explore => "Premises from Explore",
        Mode::Investigate => "Premises from Investigate",
        _ => "Inherited premises",
    }
}

/// Single-entry summary prefix for an inherited premise by origin mode.
pub fn premise_origin_prefix(from_mode: Mode) -> &'static str {
    match from_mode {
        Mode::Explore => "Premise from Explore",
        Mode::Investigate => "Premise from Investigate",
        _ => "Inherited premise",
    }
}

fn has_disallowed_control(s: &str) -> bool {
    s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn clip_excerpt(raw: &str) -> String {
    clip_to_chars(clip_quote(raw), MAX_PREMISE_EXCERPT_CHARS).to_string()
}

/// Validate and normalize one [`CitedPremiseSpec`].
///
/// Enforces non-empty `id`/`label`/`text`/`from_node_id`, valid `from_session`, character bounds,
/// and no disallowed control characters. When `quote_ref` is `None`, strips `excerpt` to `None`;
/// otherwise clips `excerpt` via [`clip_quote`] to [`MAX_PREMISE_EXCERPT_CHARS`].
pub fn validate_cited_premise(spec: &CitedPremiseSpec) -> Result<CitedPremiseSpec, String> {
    let id = spec.id.trim();
    if id.is_empty() || id.chars().count() > MAX_PREMISE_ID_CHARS || has_disallowed_control(id) {
        return Err(format!("invalid cited premise id `{id}`"));
    }

    let role = spec.role.trim();
    if role.chars().count() > MAX_PREMISE_ID_CHARS || has_disallowed_control(role) {
        return Err(format!("invalid cited premise role `{role}` for `{id}`"));
    }

    let from_session = spec.from_session.trim();
    validate_session_id(from_session)
        .map_err(|e| format!("invalid cited premise `{id}` from_session: {e}"))?;

    let from_node_id = spec.from_node_id.trim();
    if from_node_id.is_empty()
        || from_node_id.chars().count() > MAX_PREMISE_LABEL_CHARS
        || has_disallowed_control(from_node_id)
    {
        return Err(format!("invalid cited premise `{id}` from_node_id `{from_node_id}`"));
    }

    let label = spec.label.trim();
    if label.is_empty()
        || label.chars().count() > MAX_PREMISE_LABEL_CHARS
        || has_disallowed_control(label)
    {
        return Err(format!("invalid cited premise `{id}` label"));
    }

    let text = spec.text.trim();
    if text.is_empty()
        || text.chars().count() > MAX_PREMISE_TEXT_CHARS
        || has_disallowed_control(text)
    {
        return Err(format!("invalid cited premise `{id}` text"));
    }

    let paper_key = match spec.paper_key.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(pk) => {
            if pk.chars().count() > MAX_PREMISE_LABEL_CHARS || has_disallowed_control(pk) {
                return Err(format!("invalid cited premise `{id}` paper_key"));
            }
            Some(pk.to_string())
        }
    };

    let quote_ref = match &spec.quote_ref {
        None => None,
        Some(q) => {
            let sid = q.source_id.trim();
            let path = q.path.trim();
            if sid.is_empty()
                || path.is_empty()
                || q.start_line == 0
                || q.end_line < q.start_line
                || has_disallowed_control(sid)
                || has_disallowed_control(path)
                || has_disallowed_control(&q.file_sha256)
                || has_disallowed_control(&q.quote_sha256)
            {
                return Err(format!("invalid cited premise `{id}` quote_ref"));
            }
            Some(QuoteRef {
                source_id: sid.to_string(),
                path: path.to_string(),
                start_line: q.start_line,
                end_line: q.end_line,
                file_sha256: q.file_sha256.trim().to_string(),
                quote_sha256: q.quote_sha256.trim().to_string(),
                evidence_seq: q.evidence_seq,
            })
        }
    };

    let excerpt = if quote_ref.is_some() {
        match spec.excerpt.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(ex) => {
                if has_disallowed_control(ex) {
                    return Err(format!("invalid cited premise `{id}` excerpt"));
                }
                Some(clip_excerpt(ex))
            }
        }
    } else {
        None
    };

    Ok(CitedPremiseSpec {
        id: id.to_string(),
        role: role.to_string(),
        from_mode: spec.from_mode,
        from_session: from_session.to_string(),
        from_node_id: from_node_id.to_string(),
        label: label.to_string(),
        text: text.to_string(),
        quote_ref,
        excerpt,
        paper_key,
    })
}

/// Validate a slice of [`CitedPremiseSpec`] values, enforcing [`MAX_CITED_PREMISES`] and unique IDs.
pub fn validate_cited_premises(list: &[CitedPremiseSpec]) -> Result<Vec<CitedPremiseSpec>, String> {
    if list.len() > MAX_CITED_PREMISES {
        return Err(format!(
            "too many cited premises (max {MAX_CITED_PREMISES}, got {})",
            list.len()
        ));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for spec in list {
        let clean = validate_cited_premise(spec)?;
        if !seen.insert(clean.id.clone()) {
            return Err(format!("duplicate cited premise id `{}`", clean.id));
        }
        out.push(clean);
    }
    Ok(out)
}

/// Format the one-line summary for a premise entry, prefixed by [`premise_origin_prefix`] when absent.
pub fn format_premise_summary(spec: &CitedPremiseSpec) -> String {
    let prefix = premise_origin_prefix(spec.from_mode);
    let label = spec.label.trim();
    if label.is_empty() {
        return prefix.to_string();
    }
    if label.starts_with(prefix) {
        label.to_string()
    } else {
        format!("{prefix}: {label}")
    }
}

/// Format the body details for a premise entry, appending matched source metadata and clipped quote
/// excerpt strictly when `verified_qref` is present.
pub fn format_premise_details(
    spec: &CitedPremiseSpec,
    verified_qref: Option<&QuoteRef>,
    verified_excerpt: Option<&str>,
) -> String {
    let mut out = spec.text.trim().to_string();
    if let Some(q) = verified_qref {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!(
            "Source: {} ({}:L{}-{})",
            q.source_id, q.path, q.start_line, q.end_line
        ));
        if let Some(pk) = spec.paper_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str(&format!(" [{pk}]"));
        }
        let excerpt_src = verified_excerpt
            .or(spec.excerpt.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(ex) = excerpt_src {
            let clipped = clip_excerpt(ex);
            out.push_str(&format!("\nQuote: \"{clipped}\""));
        }
    }
    out
}

/// Build the `proof.entry` JSON payload for an inherited premise.
///
/// Produces a `reference_lookup` step with `source_ref` strictly when `verified_qref` is `Some`
/// AND carries a child `evidence_seq`; otherwise downgrades to an unquoted `assumption` step
/// (`origin: given`, no `source_ref`).
pub fn build_cited_premise_entry_payload(
    entry_id: &str,
    spec: &CitedPremiseSpec,
    verified_qref: Option<&QuoteRef>,
    verified_excerpt: Option<&str>,
) -> Value {
    let usable_qref = verified_qref.filter(|q| q.evidence_seq.is_some());
    let summary = format_premise_summary(spec);
    let details = format_premise_details(spec, usable_qref, usable_qref.and(verified_excerpt));
    let entry_sha256 = compute_entry_sha256(None, &summary, &details);

    match usable_qref {
        Some(qref) => json!({
            "entry_id": entry_id,
            "entry_type": StepEntryType::ReferenceLookup.as_str(),
            "origin": StepOrigin::Given,
            "source_ref": qref,
            "summary": summary,
            "details": details,
            "depends_on": [],
            "entry_sha256": entry_sha256,
        }),
        None => json!({
            "entry_id": entry_id,
            "entry_type": StepEntryType::Assumption.as_str(),
            "origin": StepOrigin::Given,
            "summary": summary,
            "details": details,
            "depends_on": [],
            "entry_sha256": entry_sha256,
        }),
    }
}

/// Collect all active entries in `state` whose own tier is genuinely [`Tier::Cited`] and that
/// carry a matched `source_ref`. Forged `source_ref` entries without a matching `evidence.quote`
/// record evaluate to `Tier::Unchecked` and are excluded.
pub fn collect_cited_inputs_from_solve_state(
    state: &SolveState,
    origin_mode: Option<Mode>,
    quote_excerpts: &BTreeMap<u64, String>,
) -> Vec<CitedInputSummary> {
    let mut out = Vec::new();
    for entry in state.active_entries() {
        let Some(qref) = entry.source_ref.as_ref() else {
            continue;
        };
        let Some(badge) = badge_for_step(state, &entry.entry_id) else {
            continue;
        };
        if badge.own != Tier::Cited {
            continue;
        }
        let ocr = qref
            .evidence_seq
            .and_then(|seq| state.quotes.get(&seq))
            .is_some_and(|rec| rec.ocr);
        let excerpt = qref
            .evidence_seq
            .and_then(|seq| quote_excerpts.get(&seq))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(clip_excerpt);
        out.push(CitedInputSummary {
            entry_id: entry.entry_id.clone(),
            summary: entry.summary.clone(),
            source_id: qref.source_id.clone(),
            path: qref.path.clone(),
            start_line: qref.start_line,
            end_line: qref.end_line,
            file_sha256: qref.file_sha256.clone(),
            quote_sha256: qref.quote_sha256.clone(),
            evidence_seq: qref.evidence_seq,
            badge_label: wording::BADGE_CITED.to_string(),
            tier: "cited".to_string(),
            origin_mode,
            excerpt,
            ocr,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve_model::event_kinds;
    use ledger::Event;

    fn sample_qref(ev_seq: Option<u64>) -> QuoteRef {
        QuoteRef {
            source_id: "src-1".into(),
            path: "src-1/paper.tex".into(),
            start_line: 10,
            end_line: 12,
            file_sha256: "a".repeat(64),
            quote_sha256: "b".repeat(64),
            evidence_seq: ev_seq,
        }
    }

    fn sample_spec(qref: Option<QuoteRef>) -> CitedPremiseSpec {
        CitedPremiseSpec {
            id: "cp-1".into(),
            role: "known_result".into(),
            from_mode: Mode::Investigate,
            from_session: "s-origin-1".into(),
            from_node_id: "n-thm1".into(),
            label: "Theorem 1 (toy integral)".into(),
            text: "For alpha > 0, I(alpha) = pi / alpha.".into(),
            quote_ref: qref,
            excerpt: Some("I(alpha) = pi / alpha".into()),
            paper_key: Some("arxiv:2401.00001".into()),
        }
    }

    fn mk_event(seq: u64, kind: &str, payload: Value) -> Event {
        Event {
            session: "s-solve".into(),
            seq,
            ts_ms: (seq as i64) * 100,
            kind: kind.into(),
            schema_version: 1,
            payload,
            prev_hash: "0".repeat(64),
            event_hash: "1".repeat(64),
        }
    }

    #[test]
    fn deny_unknown_fields_rejects_smuggled_tier_badge_verdict() {
        for forbidden in ["tier", "badge", "verdict"] {
            let mut val = serde_json::to_value(sample_spec(None)).expect("serialize spec");
            val.as_object_mut()
                .expect("object")
                .insert(forbidden.into(), json!("verified"));
            let err = serde_json::from_value::<CitedPremiseSpec>(val)
                .expect_err("must reject smuggled field");
            assert!(
                err.to_string().contains("unknown field"),
                "unexpected error for `{forbidden}`: {err}"
            );
        }
    }

    #[test]
    fn validation_enforces_bounds_control_chars_excerpt_strip_and_uniqueness() {
        // Unquoted premise strips excerpt to None.
        let cleaned = validate_cited_premise(&sample_spec(None)).expect("valid unquoted");
        assert_eq!(cleaned.excerpt, None);

        // Quoted premise clips excerpt to MAX_PREMISE_EXCERPT_CHARS.
        let mut long_spec = sample_spec(Some(sample_qref(None)));
        long_spec.excerpt = Some("x".repeat(MAX_PREMISE_EXCERPT_CHARS + 50));
        let cleaned_q = validate_cited_premise(&long_spec).expect("valid quoted");
        assert_eq!(
            cleaned_q.excerpt.as_deref().map(|s| s.chars().count()),
            Some(MAX_PREMISE_EXCERPT_CHARS)
        );

        // Empty id, bad session, over-long text, control char rejected.
        let mut bad = sample_spec(None);
        bad.id = "  ".into();
        assert!(validate_cited_premise(&bad).is_err());

        let mut bad_sess = sample_spec(None);
        bad_sess.from_session = "../escape".into();
        assert!(validate_cited_premise(&bad_sess).is_err());

        let mut bad_text = sample_spec(None);
        bad_text.text = "a".repeat(MAX_PREMISE_TEXT_CHARS + 1);
        assert!(validate_cited_premise(&bad_text).is_err());

        let mut bad_ctrl = sample_spec(None);
        bad_ctrl.label = "bad\x07bell".into();
        assert!(validate_cited_premise(&bad_ctrl).is_err());

        // Duplicate IDs and > MAX_CITED_PREMISES rejected.
        let s1 = sample_spec(None);
        assert!(validate_cited_premises(&[s1.clone(), s1]).is_err());

        let too_many: Vec<CitedPremiseSpec> = (0..=MAX_CITED_PREMISES)
            .map(|i| {
                let mut s = sample_spec(None);
                s.id = format!("cp-{i}");
                s
            })
            .collect();
        assert!(validate_cited_premises(&too_many).is_err());
    }

    #[test]
    fn headings_prefixes_and_payloads_follow_r22_and_downgrade_unverified() {
        for mode in [Mode::Explore, Mode::Investigate, Mode::Solve, Mode::Research] {
            for label in [premise_section_heading(mode), premise_origin_prefix(mode)] {
                let lower = label.to_ascii_lowercase();
                for banned in ["verified", "proved", "new", "novel"] {
                    assert!(!lower.contains(banned), "`{label}` violates R22 (`{banned}`)");
                }
            }
        }
        assert_eq!(premise_section_heading(Mode::Explore), "Premises from Explore");
        assert_eq!(premise_section_heading(Mode::Investigate), "Premises from Investigate");
        assert_eq!(premise_section_heading(Mode::Solve), "Inherited premises");

        let spec = sample_spec(Some(sample_qref(Some(5))));
        assert_eq!(
            format_premise_summary(&spec),
            "Premise from Investigate: Theorem 1 (toy integral)"
        );
        // Already prefixed label is not double-prefixed.
        let mut already = spec.clone();
        already.label = "Premise from Investigate: Lemma 2".into();
        assert_eq!(format_premise_summary(&already), "Premise from Investigate: Lemma 2");

        // Verified qref WITH evidence_seq -> reference_lookup with source_ref.
        let q_verified = sample_qref(Some(5));
        let cited_payload = build_cited_premise_entry_payload(
            "e-1",
            &spec,
            Some(&q_verified),
            Some("Verbatim theorem text"),
        );
        assert_eq!(cited_payload["entry_type"], "reference_lookup");
        assert_eq!(cited_payload["origin"], "given");
        assert_eq!(cited_payload["source_ref"]["evidence_seq"], 5);
        assert!(cited_payload["details"]
            .as_str()
            .expect("details")
            .contains("Source: src-1 (src-1/paper.tex:L10-12) [arxiv:2401.00001]"));
        assert!(cited_payload["details"]
            .as_str()
            .expect("details")
            .contains("Verbatim theorem text"));

        // Downgraded: qref WITHOUT evidence_seq -> assumption, no source_ref, no Source line.
        let q_unmatched = sample_qref(None);
        let downgraded =
            build_cited_premise_entry_payload("e-2", &spec, Some(&q_unmatched), Some("Ignored"));
        assert_eq!(downgraded["entry_type"], "assumption");
        assert_eq!(downgraded["origin"], "given");
        assert!(downgraded.get("source_ref").is_none());
        assert!(!downgraded["details"].as_str().expect("details").contains("Source:"));
    }

    #[test]
    fn collect_cited_inputs_includes_real_cited_and_excludes_forged_source_ref() {
        let mut state = SolveState::new();
        state.apply(&mk_event(1, event_kinds::SOLVE_STARTED, json!({})));

        // Legitimate evidence.quote at seq 2 (OCR = true).
        let file_sha = "a".repeat(64);
        let quote_sha = "b".repeat(64);
        state.apply(&mk_event(
            2,
            event_kinds::EVIDENCE_QUOTE,
            json!({
                "source_id": "src-1",
                "path": "src-1/paper.tex",
                "start_line": 10,
                "end_line": 12,
                "file_sha256": file_sha,
                "quote_sha256": quote_sha,
                "ocr": true,
            }),
        ));

        // e-1: legitimate cited premise backed by seq 2.
        let spec = sample_spec(Some(sample_qref(Some(2))));
        let p_good = build_cited_premise_entry_payload(
            "e-1",
            &spec,
            Some(&sample_qref(Some(2))),
            Some("Verbatim quote"),
        );
        state.apply(&mk_event(3, event_kinds::PROOF_ENTRY, p_good));

        // e-2: forged reference_lookup pointing at nonexistent evidence_seq 99.
        let p_forged = build_cited_premise_entry_payload(
            "e-2",
            &spec,
            Some(&sample_qref(Some(99))),
            Some("Forged quote"),
        );
        state.apply(&mk_event(4, event_kinds::PROOF_ENTRY, p_forged));

        // e-3: downgraded Given assumption (no source_ref).
        let p_given = build_cited_premise_entry_payload("e-3", &spec, None, None);
        state.apply(&mk_event(5, event_kinds::PROOF_ENTRY, p_given));

        let mut excerpts = BTreeMap::new();
        excerpts.insert(2, "Verbatim quote from seq 2".to_string());
        excerpts.insert(99, "Should never appear".to_string());

        let cited = collect_cited_inputs_from_solve_state(
            &state,
            Some(Mode::Investigate),
            &excerpts,
        );
        assert_eq!(cited.len(), 1, "only real cited entry e-1 may appear");
        assert_eq!(cited[0].entry_id, "e-1");
        assert_eq!(cited[0].evidence_seq, Some(2));
        assert_eq!(cited[0].badge_label, wording::BADGE_CITED);
        assert_eq!(cited[0].tier, "cited");
        assert_eq!(cited[0].origin_mode, Some(Mode::Investigate));
        assert_eq!(cited[0].excerpt.as_deref(), Some("Verbatim quote from seq 2"));
        assert!(cited[0].ocr);

        // Confirm e-2 (forged) is Unchecked and e-3 (downgraded) is Given.
        assert_eq!(badge_for_step(&state, "e-2").expect("e-2").own, Tier::Unchecked);
        assert_eq!(badge_for_step(&state, "e-3").expect("e-3").own, Tier::Given);
    }
}
