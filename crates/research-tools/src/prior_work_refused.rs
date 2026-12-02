//! HTTP 403 refusal wording helpers for Explore prior-work coverage (`M8`).

use crate::lit_providers::LitProvider;
use crate::search_coverage::{ProviderCoverage, ProviderCoverageState, SearchCoverage};

/// Format a provider that returned HTTP 403 on every failed query (`M8`), never saying `"no answer"`.
pub fn format_refused_provider(p: &ProviderCoverage) -> String {
    let n = p.queries_failed.max(1);
    format!(
        "{}: refused (HTTP 403 on {n} {}); the service is refusing requests from this machine, retry later",
        super::provider_display_name(p.provider),
        super::plural(n, "query", "queries"),
    )
}

/// Format the full search-scope disclosure, reporting any provider in `refused` with
/// [`format_refused_provider`] instead of the generic `"failed (no answer, N failed)"` text (`M8`).
pub fn format_coverage_scope_with(coverage: &SearchCoverage, refused: &[LitProvider]) -> String {
    let services_text = if coverage.providers.is_empty() {
        "none".to_string()
    } else {
        coverage
            .providers
            .iter()
            .map(|p| {
                if p.state == ProviderCoverageState::Failed && refused.contains(&p.provider) {
                    format_refused_provider(p)
                } else {
                    super::format_provider_coverage(p)
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let answered_persp: Vec<String> = coverage
        .perspectives
        .iter()
        .filter(|p| p.answered())
        .map(super::format_perspective_brief)
        .collect();
    let persp_text = if answered_persp.is_empty() {
        "none answered".to_string()
    } else {
        answered_persp.join(", ")
    };
    let full_text_read =
        coverage.papers.read_full + coverage.papers.read_passages + coverage.papers.nothing_relevant;
    let zero_note = if coverage.zero_candidates_from_answered_search {
        " (answered search returned 0 candidates)"
    } else {
        ""
    };
    let not_searched = if coverage.not_searched.is_empty() {
        String::new()
    } else {
        format!(" Not searched: {}.", coverage.not_searched.join("; "))
    };
    format!(
        "Scope ({preset} preset) — external services: {services_text}. Perspectives answered: {persp_text}. Screened {screened} of {cands} {cand_word}{zero_note}; full text read for {full_text_read} {paper_word} ({rf} full, {rp} passages, {nr} nothing relevant). {lib}.{not_searched}",
        preset = coverage.preset.as_str(),
        screened = coverage.screened,
        cands = coverage.candidates_total,
        cand_word = super::plural(coverage.candidates_total, "candidate", "candidates"),
        paper_word = super::plural(full_text_read, "paper", "papers"),
        rf = coverage.papers.read_full,
        rp = coverage.papers.read_passages,
        nr = coverage.papers.nothing_relevant,
        lib = super::format_library_coverage(&coverage.library),
    )
}
