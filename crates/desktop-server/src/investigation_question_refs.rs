//! Resolve requested line and result locations against a single pinned paper.
use regex::Regex;
use research_tools::investigation_outline::{ScopeResolution, ScopeTarget};
use research_tools::skeleton::{parse_locator, NumberBasis, PaperSkeleton, SkEdgeKind, SkNodeKind};
use std::sync::OnceLock;

pub(super) fn line_scope(question: &str, total: usize) -> Option<ScopeResolution> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:lines?\s+L?(\d+)(?:\s*(?:[-–—]|\bto\b)\s*(?:lines?\s+)?L?(\d+))?|\[?L(\d+)\s*[-–—]\s*L?(\d+)\b)").unwrap()
    });
    let mut targets = Vec::new();
    let mut missing = Vec::new();
    for cap in re.captures_iter(question).take(16) {
        let start = cap.get(1).or_else(|| cap.get(3)).unwrap().as_str();
        let end = cap
            .get(2)
            .or_else(|| cap.get(4))
            .map_or(start, |m| m.as_str());
        let target = start
            .parse()
            .ok()
            .zip(end.parse().ok())
            .filter(|&(a, b)| a >= 1 && a <= b && b <= total);
        if let Some((a, b)) = target {
            targets.push(scope_target("lines", format!("Lines {a}–{b}"), a, b));
        } else {
            missing.push(format!("{start}–{end}"));
        }
    }
    resolution(targets, missing)
}

pub(super) fn statement_locators(question: &str) -> Vec<&str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:theorem|proposition|lemma|corollary|definition|assumption|equation|eq\.?)\s*~?\s*\(?[A-Z]?\d+(?:\.\d+)*[A-Z]?\b\)?").unwrap()
    });
    re.find_iter(question).take(8).map(|m| m.as_str()).collect()
}

fn scope_target(kind: &str, label: String, start_line: usize, end_line: usize) -> ScopeTarget {
    ScopeTarget {
        kind: kind.into(),
        label,
        title: None,
        start_line,
        end_line,
        page_start: None,
        page_end: None,
    }
}

pub(super) fn statement_scope(
    locators: &[&str],
    skeleton: Option<&PaperSkeleton>,
    path: &str,
) -> (Option<ScopeResolution>, Vec<[usize; 2]>) {
    let mut targets = Vec::new();
    let mut nearby = Vec::new();
    let mut missing = Vec::new();
    for &locator in locators {
        let parsed = parse_locator(locator);
        let mut matches = skeleton
            .into_iter()
            .flat_map(|skel| &skel.nodes)
            .filter(|node| {
                parsed.kind == Some(node.kind)
                    && parsed
                        .number
                        .as_ref()
                        .zip(node.number.as_ref())
                        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            });
        let Some(node) = matches.next().filter(|_| matches.next().is_none()) else {
            missing.push(locator.to_owned());
            continue;
        };
        let matching_spans: Vec<_> = node.spans.iter().filter(|span| span.path == path).collect();
        if matching_spans.len() != node.spans.len() || matching_spans.is_empty() {
            missing.push(locator.to_owned());
            continue;
        }
        let label = if node.number_basis == Some(NumberBasis::Computed) {
            format!("{locator} (number inferred from the TeX source)")
        } else {
            locator.to_owned()
        };
        for span in matching_spans {
            targets.push(scope_target(
                "statement",
                label.clone(),
                span.start_line,
                span.end_line,
            ));
            nearby.push([
                span.start_line.saturating_sub(10).max(1),
                span.start_line.saturating_sub(1),
            ]);
        }
        if let Some((skel, tag)) = skeleton.zip(node.tag.as_ref()) {
            let dependencies = skel.edges.iter().filter(|edge| {
                edge.to == *tag && matches!(edge.kind, SkEdgeKind::Uses | SkEdgeKind::Proves)
            });
            for dependency in dependencies.take(4).filter_map(|edge| {
                skel.nodes
                    .iter()
                    .find(|node| node.tag.as_ref() == Some(&edge.from))
            }) {
                for span in dependency
                    .spans
                    .iter()
                    .filter(|span| span.path == path)
                    .take(2)
                {
                    nearby.push([span.start_line, span.end_line]);
                }
            }
            // In PDF extraction there are often no explicit dependency edges.
            nearby.extend(
                skel.nodes
                    .iter()
                    .rev()
                    .filter(|dep| {
                        dep.order < node.order
                            && dep.parent == node.parent
                            && matches!(dep.kind, SkNodeKind::Definition | SkNodeKind::Assumption)
                    })
                    .flat_map(|dep| dep.spans.iter().filter(|s| s.path == path))
                    .take(2)
                    .map(|s| [s.start_line, s.end_line]),
            );
        }
    }
    (resolution(targets, missing), nearby)
}

fn resolution(mut targets: Vec<ScopeTarget>, missing: Vec<String>) -> Option<ScopeResolution> {
    if targets.is_empty() {
        return (!missing.is_empty()).then(|| ScopeResolution::Unresolved {
            reason: format!(
                "Could not locate the requested reference(s) in the selected source: {}",
                missing.join(", ")
            ),
        });
    }
    targets.dedup_by_key(|target| (target.start_line, target.end_line));
    let mut label = targets
        .iter()
        .map(|t| t.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if !missing.is_empty() {
        label.push_str(&format!(" (references unresolved: {})", missing.join(", ")));
    }
    Some(ScopeResolution::Resolved {
        label,
        ranges: targets.iter().map(|t| [t.start_line, t.end_line]).collect(),
        targets,
        front_matter: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use research_tools::paper_key::PaperKey;
    use research_tools::skeleton::{build_tex_skeleton, TexSkeletonInput};

    #[test]
    fn exact_lines_take_both_unicode_and_plain_ranges() {
        let req = "Read lines 372–379, L420-L423, and line 441 to line 444";
        let Some(ScopeResolution::Resolved { ranges, .. }) = line_scope(req, 500) else {
            panic!()
        };
        assert_eq!(ranges, [[372, 379], [420, 423], [441, 444]]);
        assert!(matches!(
            line_scope("lines 380 to 370", 500),
            Some(ScopeResolution::Unresolved { .. })
        ));
        assert!(matches!(
            line_scope("lines 372–379", 378),
            Some(ScopeResolution::Unresolved { .. })
        ));
        assert!(line_scope("What is Theorem 2?", 500).is_none());
    }

    #[test]
    fn resolves_shared_tex_counters_and_keeps_source_boundaries() {
        let path = "source/paper.tex";
        let text = concat!(
            "\\documentclass{article}\n\\newtheorem{thm}{Theorem}\n",
            "\\newtheorem{lemm}[thm]{Lemma}\n\\begin{document}\n",
            "\\begin{thm}\nAn assumption and the first result.\n\\end{thm}\n",
            "\\begin{lemm}\nThe requested result.\n\\end{lemm}\n\\end{document}\n",
        );
        let skel = build_tex_skeleton(&TexSkeletonInput {
            source_id: "source".into(),
            source_seq: 1,
            paper_key: PaperKey::from_arxiv("quant-ph/9605038").unwrap(),
            version: None,
            files: [(path.into(), text.into())].into(),
            primary_path: Some(path.into()),
            files_sha256: None,
        })
        .skeleton;
        let locators = statement_locators("What is Lemma 2?");
        let (Some(ScopeResolution::Resolved { ranges, .. }), nearby) =
            statement_scope(&locators, Some(&skel), path)
        else {
            panic!()
        };
        assert_eq!(ranges, [[8, 10]]);
        assert!(!nearby.is_empty());
        assert!(matches!(
            statement_scope(&locators, Some(&skel), "other/paper.tex").0,
            Some(ScopeResolution::Unresolved { .. })
        ));
    }
}
