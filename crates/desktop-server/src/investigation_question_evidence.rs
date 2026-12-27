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
            lines.iter().position(|line| line.trim_start().starts_with(r"\begin{document}"))
                .map_or(1, |index| index + 1)
        } else {
            1
        };
        let sections = match &self.resolution {
            ScopeResolution::Resolved { ranges, .. } => ranges.clone(),
            ScopeResolution::Unresolved { .. } => vec![[1, lines.len()]],
        };
        let mut spans = Vec::new();
        for [start, end] in sections {
            if pages == (None, None) {
                spans.push([start.max(body_start), end.min(lines.len())]);
                continue;
            }
            // No verified page map means no automatic excerpt for a page-limited question.
            for &(page, first, last) in &self.page_lines {
                if pages.0.is_some_and(|p| page < p as usize) || pages.1.is_some_and(|p| page > p as usize) {
                    continue;
                }
                let a = start.max(first).max(1);
                let b = end.min(last).min(lines.len());
                if a <= b {
                    spans.push([a, b]);
                }
            }
        }
        let mut quoted = String::new();
        let mut supplied = Vec::new();
        for [start, end] in spans.into_iter().filter(|[a, b]| a <= b) {
            let remaining = BUDGET.saturating_sub(quoted.chars().count());
            if remaining < 300 {
                break;
            }
            let start = passage_start(&lines, start, end, &self.question, remaining);
            let Some((block, delivered)) = render_quoted_block(
                "Paper excerpt", &self.source_id, path, &self.file_sha256,
                &lines, start, end, remaining,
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
        if !matches!(word.as_str(), "and" | "are" | "the" | "which" | "what" | "how" | "why" | "this"
            | "for" | "from" | "with" | "does" | "that" | "paper" | "explain") && !terms.contains(&word)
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
            outline_prompt: None,
            resolution: ScopeResolution::Unresolved { reason: String::new() },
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
