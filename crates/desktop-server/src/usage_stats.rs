//! Ledger-derived token and call usage aggregation (`GET /api/usage`).
//!
//! Single source of truth: aggregates from `model.response` and durable
//! `model.attempt` (failed/retried/cancelled) ledger events (joining
//! session/request metadata for provider, model, title, and mode; falling back
//! to `cli.result` only on subscription-CLI turns that emit no `model.response`
//! events). Uses cached [`SessionUsageProjection`] folds per session (`H3`).

use crate::routes_session::{bad, internal, not_found, ApiResult};
use crate::state::{now_ms, DesktopState, SessionMeta};
use crate::usage_projection::{ResolvedCall, SessionUsageProjection};
use ledger::{fold_events, Ledger, SessionProjection};
use research_tools::validate_session_id;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

const MS_PER_DAY: i64 = 86_400_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UsageTotalsBucket {
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub unreported_calls: u64,
    #[serde(skip)]
    any_reported: bool,
}

impl UsageTotalsBucket {
    fn record(&mut self, call: &ResolvedCall) {
        self.calls = self.calls.saturating_add(call.calls);
        if call.has_tokens {
            self.any_reported = true;
            self.input_tokens = self.input_tokens.saturating_add(call.input_tokens);
            self.output_tokens = self.output_tokens.saturating_add(call.output_tokens);
            self.cached_tokens = self.cached_tokens.saturating_add(call.cached_tokens);
        }
        if !call.fully_reported {
            self.unreported_calls = self.unreported_calls.saturating_add(call.calls);
        }
    }

    fn tokens_reported(&self) -> bool {
        self.calls > 0 && self.any_reported
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UsageTotals {
    pub today: UsageTotalsBucket,
    pub last_7_days: UsageTotalsBucket,
    pub all_time: UsageTotalsBucket,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderModelUsage {
    pub provider: String,
    pub model: String,
    #[serde(flatten)]
    pub bucket: UsageTotalsBucket,
    pub tokens_reported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DailyUsage {
    pub date: String,
    #[serde(flatten)]
    pub bucket: UsageTotalsBucket,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionUsageSummary {
    pub session_id: String,
    pub title: String,
    pub mode: String,
    pub updated_at_ms: i64,
    #[serde(flatten)]
    pub bucket: UsageTotalsBucket,
    pub tokens_reported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageReport {
    pub totals: UsageTotals,
    pub by_provider_model: Vec<ProviderModelUsage>,
    pub by_day: Vec<DailyUsage>,
    pub by_session: Vec<SessionUsageSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionUsageSummary>,
}

pub fn handle_get_usage(state: &DesktopState, query: &HashMap<String, String>) -> ApiResult {
    let session_filter = query
        .get("session_id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    if let Some(sid) = session_filter {
        validate_session_id(sid).map_err(|e| bad(e.to_string()))?;
        if !state.session_exists(sid).map_err(internal)? {
            return Err(not_found(format!("session `{sid}` not found")));
        }
    }
    let report = collect_usage_report(state, session_filter, now_ms())?;
    let val = serde_json::to_value(report).map_err(|e| internal(e.to_string()))?;
    Ok((200, val))
}

pub fn summarize_session_usage(
    session_id: &str,
    meta: Option<&SessionMeta>,
    events: &[ledger::Event],
) -> SessionUsageSummary {
    let proj = fold_events::<SessionUsageProjection>(events);
    summarize_from_projection(session_id, meta, &proj)
}

pub(crate) fn summarize_session_usage_cached(
    state: &DesktopState,
    ledger: Option<&Ledger>,
    session_id: &str,
    meta: Option<&SessionMeta>,
) -> Result<SessionUsageSummary, String> {
    let proj = crate::projection_cache::get_or_empty(&state.projections.usage, ledger, session_id)?;
    let vrf_sid = verifier_audit_session(session_id);
    let vrf = crate::projection_cache::get_or_empty(&state.projections.usage, ledger, &vrf_sid)?;
    let mut bucket = UsageTotalsBucket::default();
    for call in proj.resolve_calls(meta).iter().chain(verifier_review_calls(&vrf).iter()) {
        bucket.record(call);
    }
    Ok(build_session_summary(session_id, meta, &proj, bucket))
}

/// Ledger session holding a Solve session's CLI verifier turns (`verifier:<sid>-vrf`). Those
/// provider calls belong to the parent session's usage; the audit session never appears on its
/// own (its id fails `validate_session_id`), so without this fold verifier calls and tokens were
/// missing from the top bar and Settings > Usage (v0.3.1 audit F5/F6).
pub(crate) fn verifier_audit_session(session_id: &str) -> String {
    format!("verifier:{}", crate::solve_cli_verifier::verifier_sandbox_id(session_id))
}

/// The verifier audit session's calls with each review counted as one model call, the unit the
/// run budget charges (`verifier.request`, D8), so the top bar and the run bar agree (F5).
/// Tokens keep every provider turn the review actually used.
fn verifier_review_calls(vrf: &SessionUsageProjection) -> Vec<ResolvedCall> {
    let mut calls = vrf.resolve_calls(None);
    for call in &mut calls {
        call.calls = call.calls.min(1);
    }
    calls
}

pub fn summarize_from_projection(
    session_id: &str,
    meta: Option<&SessionMeta>,
    proj: &SessionUsageProjection,
) -> SessionUsageSummary {
    let mut bucket = UsageTotalsBucket::default();
    for call in &proj.resolve_calls(meta) {
        bucket.record(call);
    }
    build_session_summary(session_id, meta, proj, bucket)
}

fn build_session_summary(
    session_id: &str,
    meta: Option<&SessionMeta>,
    proj: &SessionUsageProjection,
    bucket: UsageTotalsBucket,
) -> SessionUsageSummary {
    let updated_at_ms = proj
        .last_ts_ms
        .or_else(|| meta.map(|m| m.created_ms))
        .unwrap_or(0);
    let tokens_reported = bucket.tokens_reported();
    SessionUsageSummary {
        session_id: session_id.to_string(),
        title: proj.session_title(meta, session_id),
        mode: crate::session_mode::api_mode_name(proj.mode).to_string(),
        updated_at_ms,
        bucket,
        tokens_reported,
    }
}

fn collect_usage_report(
    state: &DesktopState,
    session_filter: Option<&str>,
    reference_now_ms: i64,
) -> Result<UsageReport, (u16, String)> {
    let Some(ledger) = state.open_ledger_readonly().map_err(internal)? else {
        let session = if let Some(sid) = session_filter {
            if !state.session_exists(sid).map_err(internal)? {
                return Err(not_found(format!("session `{sid}` not found")));
            }
            let meta = state.load_meta(sid);
            Some(summarize_from_projection(
                sid,
                meta.as_ref(),
                &SessionUsageProjection::empty(),
            ))
        } else {
            None
        };
        return Ok(UsageReport {
            totals: UsageTotals::default(),
            by_provider_model: Vec::new(),
            by_day: Vec::new(),
            by_session: Vec::new(),
            session,
        });
    };
    let session_ids: Vec<String> = match session_filter {
        Some(sid) => vec![sid.to_string()],
        None => ledger
            .sessions()
            .map_err(|e| internal(e.to_string()))?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| validate_session_id(id).is_ok())
            .collect(),
    };

    let today_day = utc_day_number(reference_now_ms);
    let week_start = today_day - 6;
    let mut totals = UsageTotals::default();
    let mut pm_map: BTreeMap<(String, String), UsageTotalsBucket> = BTreeMap::new();
    let mut day_map: BTreeMap<i64, UsageTotalsBucket> = BTreeMap::new();
    let mut by_session = Vec::new();
    let mut selected_session = None;

    for sid in session_ids {
        if session_filter.is_none() && state.session_restore_pending(&sid).map_err(internal)? {
            continue;
        }
        let meta = state.load_meta(&sid);
        if session_filter.is_none() && meta.as_ref().is_some_and(|m| m.deleted) {
            continue;
        }
        let proj = state
            .projections
            .usage
            .get_or_update(&ledger, &sid)
            .unwrap_or_else(|_| SessionUsageProjection::empty());
        let vrf_proj = state
            .projections
            .usage
            .get_or_update(&ledger, &verifier_audit_session(&sid))
            .unwrap_or_else(|_| SessionUsageProjection::empty());
        let mut sess_bucket = UsageTotalsBucket::default();
        let mut calls = proj.resolve_calls(meta.as_ref());
        calls.extend(verifier_review_calls(&vrf_proj));

        for call in &calls {
            let day_num = utc_day_number(call.ts_ms);
            totals.all_time.record(call);
            if day_num == today_day {
                totals.today.record(call);
            }
            if (week_start..=today_day).contains(&day_num) {
                totals.last_7_days.record(call);
            }
            pm_map
                .entry((call.provider.clone(), call.model.clone()))
                .or_default()
                .record(call);
            day_map.entry(day_num).or_default().record(call);
            sess_bucket.record(call);
        }

        let summary = build_session_summary(&sid, meta.as_ref(), &proj, sess_bucket);
        if session_filter.is_some() {
            selected_session = Some(summary.clone());
        }
        if summary.bucket.calls > 0 {
            by_session.push(summary);
        }
    }

    let mut by_provider_model: Vec<ProviderModelUsage> = pm_map
        .into_iter()
        .map(|((provider, model), bucket)| {
            let tokens_reported = bucket.tokens_reported();
            ProviderModelUsage {
                provider,
                model,
                bucket,
                tokens_reported,
            }
        })
        .collect();
    by_provider_model.sort_by(|a, b| {
        b.bucket
            .input_tokens
            .saturating_add(b.bucket.output_tokens)
            .cmp(&a.bucket.input_tokens.saturating_add(a.bucket.output_tokens))
            .then_with(|| b.bucket.calls.cmp(&a.bucket.calls))
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.model.cmp(&b.model))
    });

    let by_day = day_map
        .into_iter()
        .rev()
        .map(|(d, bucket)| DailyUsage {
            date: format_utc_date(d),
            bucket,
        })
        .collect();
    by_session.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    Ok(UsageReport {
        totals,
        by_provider_model,
        by_day,
        by_session,
        session: selected_session,
    })
}

pub(crate) fn utc_day_number(ts_ms: i64) -> i64 {
    ts_ms.div_euclid(MS_PER_DAY)
}

pub(crate) fn format_utc_date(day_num: i64) -> String {
    let z = day_num + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_date_conversion_handles_epoch_and_leap_years() {
        assert_eq!(format_utc_date(0), "1970-01-01");
        assert_eq!(format_utc_date(11_016), "2000-02-29");
        assert_eq!(format_utc_date(19_782), "2024-02-29");
        assert_eq!(format_utc_date(19_783), "2024-03-01");
        assert_eq!(format_utc_date(utc_day_number(1_795_824_000_000)), "2026-11-28");
    }
}
