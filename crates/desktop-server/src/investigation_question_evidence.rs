//! Give question turns a small starting passage even when a model doesn't call a reader tool.
use super::{PreparedScope, ScopeResolution};
use crate::investigation_task_context::render_quoted_block;
use research_tools::lines_sent::SuppliedRange;

const BUDGET: usize = 6_000;

impl PreparedScope {
    pub(crate) fn question_evidence(
        &self,
        path: &str,
        pages: (Option<u64>, Option<u64>),
    ) -> (String, Vec<SuppliedRange>) {
        let lines: Vec<_> = self.verified_text.lines().collect();
        // Keep the excerpt budget for the paper body. TeX packages and macros
        // remain available through the normal reader if specifically needed.
        let body_start = if path.to_ascii_lowercase().ends_with(".tex") {
            lines
                .iter()
                .position(|line| line.trim_start().starts_with(r"\begin{document}"))
                .map_or(1, |index| index + 1)
        } else {
            1
        };
        let sections = match &self.resolution {
            ScopeResolution::Resolved { ranges, .. } => ranges.clone(),
            ScopeResolution::Unresolved { .. } if self.explicit => {
                return (String::new(), Vec::new())
            }
            ScopeResolution::Unresolved { .. } => vec![[1, lines.len()]],
        };
        let mut spans = Vec::new();
        for (is_context, [start, end]) in sections
            .into_iter()
            .map(|range| (false, range))
            .chain(self.nearby.iter().copied().map(|range| (true, range)))
        {
            if pages == (None, None) {
                spans.push((
                    is_context,
                    [
                        start.max(if self.explicit && !is_context {
                            1
                        } else {
                            body_start
                        }),
                        end.min(lines.len()),
                    ],
                ));
                continue;
            }
            // No verified page map means no automatic excerpt for a page-limited question.
            for &(page, first, last) in &self.page_lines {
                if pages.0.is_some_and(|p| page < p as usize)
                    || pages.1.is_some_and(|p| page > p as usize)
                {
                    continue;
                }
                let a = start.max(first).max(1);
                let b = end.min(last).min(lines.len());
                if a <= b {
                    spans.push((is_context, [a, b]));
                }
            }
        }
        let mut quoted = String::new();
        let mut supplied = Vec::new();
        for (is_context, [start, end]) in spans.into_iter().filter(|(_, [a, b])| a <= b) {
            if is_context && supplied.is_empty() {
                break;
            }
            let remaining = BUDGET.saturating_sub(quoted.chars().count());
            if remaining < 300 {
                break;
            }
            let start = if self.explicit {
                start
            } else {
                passage_start(&lines, start, end, &self.question, remaining)
            };
            let heading = if is_context {
                "Related context"
            } else {
                "Paper excerpt"
            };
            let Some((block, delivered)) = render_quoted_block(
                heading,
                &self.source_id,
                path,
                &self.file_sha256,
                &lines,
                start,
                end,
                remaining,
            ) else {
                continue;
            };
            quoted.push_str(&block);
            supplied.push(SuppliedRange {
                source_id: self.source_id.clone(),
                path: path.into(),
                file_sha256: self.file_sha256.clone(),
                start_line: start,
                end_line: delivered,
            });
        }
        (quoted, supplied)
    }
}

// Keep short scopes intact. In a long scope, prefer the line matching the most
// distinct question terms, with a little preceding context for definitions.
fn passage_start(lines: &[&str], start: usize, end: usize, question: &str, budget: usize) -> usize {
    let slice = &lines[start - 1..end];
    if slice.iter().map(|line| line.len() + 8).sum::<usize>() + 350 <= budget {
        return start;
    }
    let mut terms = Vec::new();
    for word in question.split(|ch: char| !ch.is_alphanumeric()) {
        if word.len() > 80 || word.chars().count() < 3 {
            continue;
        }
        let word = word.to_lowercase();
        if !matches!(
            word.as_str(),
            "and"
                | "are"
                | "the"
                | "which"
                | "what"
                | "how"
                | "why"
                | "this"
                | "for"
                | "from"
                | "with"
                | "does"
                | "that"
                | "paper"
                | "explain"
        ) && !terms.contains(&word)
        {
            terms.push(word);
        }
        if terms.len() == 12 {
            break;
        }
    }
    let (mut best, mut score) = (0, 0);
    for (i, line) in slice.iter().enumerate() {
        if terms.is_empty() || score == terms.len() {
            break;
        }
        if line.len() > budget * 4 || line.chars().count() + 350 > budget {
            continue;
        }
        let lower = line.to_lowercase();
        let hits = terms.iter().filter(|t| lower.contains(t.as_str())).count();
        if hits > score {
            (best, score) = (i, hits);
        }
    }
    let mut before = (budget / 4).min(budget.saturating_sub(slice[best].len() + 350));
    for _ in 0..8 {
        if best == 0 || slice[best - 1].len() + 8 > before {
            break;
        }
        best -= 1;
        before -= slice[best].len() + 8;
    }
    start + best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> PreparedScope {
        PreparedScope {
            verified_text: "unselected\nallowed\nunselected".into(),
            file_sha256: "a".repeat(64),
            page_lines: vec![(1, 1, 1), (2, 2, 2), (3, 3, 3)],
            explicit: false,
            nearby: Vec::new(),
            outline_prompt: None,
            resolution: ScopeResolution::Unresolved {
                reason: String::new(),
            },
            outline_style: "weak".into(),
            outline_weak: true,
            section_count: 0,
            source_id: "paper".into(),
            question: "What is allowed?".into(),
        }
    }

    #[test]
    fn only_credits_delivered_lines_on_selected_pages() {
        let mut scope = paper();
        let pages = (Some(2), Some(2));
        let (text, ranges) = scope.question_evidence("test.txt", pages);
        assert!(text.contains("2\tallowed"));
        assert!(!text.contains("unselected"));
        assert_eq!(ranges.len(), 1);
        assert_eq!((ranges[0].start_line, ranges[0].end_line), (2, 2));
        scope.page_lines.clear();
        assert!(scope.question_evidence("test.txt", pages).1.is_empty());
    }

    #[test]
    fn exact_request_displaces_a_high_scoring_semantic_match() {
        let mut scope = paper();
        scope.verified_text = format!(
            "{}statement and assumptions\n{}",
            "spectral gap\n".repeat(371),
            "unrelated\n".repeat(300)
        );
        scope.question = "Explain spectral gap on lines 372–379".into();
        scope.resolution = super::super::question_refs::line_scope(&scope.question, 672).unwrap();
        scope.explicit = true;
        let (text, ranges) = scope.question_evidence("test.tex", (None, None));
        assert!(text.contains("372\tstatement and assumptions"));
        assert!(!text.contains("spectral gap"));
        assert_eq!((ranges[0].start_line, ranges[0].end_line), (372, 379));
        assert!(scope
            .question_evidence("test.tex", (Some(2), Some(2)))
            .1
            .is_empty());
    }

    #[test]
    fn resolves_numbered_theorem_from_real_pdf_bytes_and_limits_pages() {
        use research_tools::pdf_pages::{extract_pdf_pages, PdfExtractOptions};
        use research_tools::skeleton::{build_pdf_skeleton, PdfSkeletonInput};
        let raw = include_bytes!("../../../tests/fixtures/eval/p5/p5_08_pdf_multipage_text.pdf");
        let pdf = extract_pdf_pages(raw, &PdfExtractOptions::default()).unwrap();
        let path = "paper/paper.pdf.extracted.txt";
        let skeleton = build_pdf_skeleton(&PdfSkeletonInput {
            source_id: "paper".into(),
            source_seq: 1,
            paper_key: research_tools::paper_key::PaperKey::from_file_bytes(raw),
            version: None,
            primary_path: path.into(),
            text: pdf.text.clone(),
            page_map: pdf.page_map.clone(),
            extractor_id: Some(pdf.extractor_id),
            files_sha256: None,
            extra_quality_notes: Vec::new(),
        })
        .skeleton;
        let mut scope = paper();
        scope.verified_text = pdf.text;
        scope.page_lines = pdf.page_map.page_lines();
        scope.question = "What does Theorem 2.1 assert?".into();
        let locators = super::super::question_refs::statement_locators(&scope.question);
        let (resolved, context) =
            super::super::question_refs::statement_scope(&locators, Some(&skeleton), path);
        scope.resolution = resolved.unwrap();
        scope.nearby = context;
        scope.explicit = true;
        let (text, ranges) = scope.question_evidence(path, (Some(2), Some(2)));
        assert!(text.contains("Uniform coercive estimate"));
        assert!(!text.contains("Definition 1.1"));
        assert_eq!(pdf.page_map.page_of(ranges[0].start_line), Some(2));
        assert!(scope
            .question_evidence(path, (Some(1), Some(1)))
            .1
            .is_empty());
    }

    #[test]
    fn targets_a_late_passage_and_never_credits_truncated_lines() {
        let mut scope = paper();
        scope.verified_text = format!("{}spectral gap\n{}", "x\n".repeat(3500), "y\n".repeat(3500));
        scope.question = "What is the spectral gap?".into();
        let (text, ranges) = scope.question_evidence("test.txt", (None, None));
        assert!(text.contains("3501\tspectral gap"));
        assert!(text.chars().count() <= BUDGET);
        assert!(ranges[0].start_line > 1 && ranges[0].end_line < 7001);
        assert!(text.contains(&format!("{}\ty\n", ranges[0].end_line)));
        assert!(!text.contains(&format!("{}\ty\n", ranges[0].end_line + 1)));
    }
}
