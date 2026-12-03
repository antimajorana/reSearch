//! Notation helpers for `scan_statement_symbols`: Leibniz differentials and summation indices.
//! Kept apart from `solve_setup_prefill.rs` so that file stays under the 600-line CI limit.

use std::collections::BTreeSet;

/// True when the single letter `d` at `start..end` is the differential operator of Leibniz
/// notation (`d/dx`, `d^2/dx^2`, `d/d\theta`, `\frac{d}{dx}`, `\frac{d^2}{dx^2}`), not a variable.
pub(super) fn is_differential_d(s: &str, start: usize, end: usize) -> bool {
    if &s[start..end] != "d" {
        return false;
    }
    let after = skip_power(s[end..].trim_start());
    if let Some(rest) = after.strip_prefix('/') {
        return starts_with_differential(rest.trim_start());
    }
    let before = s[..start].trim_end();
    if before.ends_with("\\frac{") || before.ends_with("\\dfrac{") || before.ends_with("\\tfrac{") {
        if let Some(rest) = after.trim_start().strip_prefix("}{") {
            return starts_with_differential(rest.trim_start());
        }
    }
    // Denominator of `d/d\theta` or `\frac{d}{d\theta}`: the numerator is itself a differential.
    let numerator = before.strip_suffix('/').or_else(|| before.strip_suffix("}{"));
    numerator.is_some_and(|num| ends_with_differential_numerator(num.trim_end()))
        && starts_with_differential(&s[start..])
}

/// `...d`, `...d^2`, `...d^{2}` or `...\partial` at the end of a fraction numerator.
fn ends_with_differential_numerator(num: &str) -> bool {
    let num = num.strip_prefix("\\frac{").unwrap_or(num);
    if num.ends_with("\\partial") {
        return true;
    }
    let Some(idx) = num.rfind('d') else {
        return false;
    };
    let tail = &num[idx + 1..];
    let power_ok = tail.is_empty()
        || (tail.starts_with('^') && tail.len() <= 5 && !tail.contains(char::is_whitespace));
    let standalone = num[..idx].chars().last().is_none_or(|c| !c.is_ascii_alphanumeric());
    power_ok && standalone
}

/// Skip an optional order exponent after `d`: `^2`, `^{2}`, `^n`, `^{n}`.
fn skip_power(after: &str) -> &str {
    let Some(rest) = after.strip_prefix('^') else {
        return after;
    };
    if let Some(inner) = rest.strip_prefix('{') {
        return match inner.find('}') {
            Some(close) if close <= 4 => inner[close + 1..].trim_start(),
            _ => after,
        };
    }
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => chars.as_str().trim_start(),
        _ => after,
    }
}

/// `dx`, `d x`, `d\theta`, `dt^2`, or a partial `\partial`.
fn starts_with_differential(rest: &str) -> bool {
    if rest.starts_with("\\partial") {
        return true;
    }
    let Some(tail) = rest.strip_prefix('d') else {
        return false;
    };
    let tail = tail.trim_start();
    tail.starts_with('\\') || tail.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

/// Single-letter (or Greek command) indices bound by a sum or product in the statement:
/// `\sum_{k=1}^n`, `\sum_k`, `\prod_{j}`, and the prose form `sum ... for k from 1 to n` or
/// `sum ... k = 1 to n`. Such indices run over integers.
pub(super) fn summation_indices(statement: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for cue in ["\\sum_", "\\prod_", "sum_", "prod_"] {
        let mut from = 0;
        while let Some(pos) = statement[from..].find(cue) {
            let after = &statement[from + pos + cue.len()..];
            let after = after.strip_prefix('{').unwrap_or(after);
            if let Some(name) = leading_index_token(after) {
                out.insert(name);
            }
            from += pos + cue.len();
        }
    }
    let lower = statement.to_ascii_lowercase();
    let has_sum_word = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .any(|w| matches!(w, "sum" | "sums" | "summation" | "product" | "series"));
    if !has_sum_word {
        return out;
    }
    let bytes = statement.as_bytes();
    for (idx, ch) in statement.char_indices() {
        if !ch.is_ascii_alphabetic() {
            continue;
        }
        let word_start = idx == 0 || !(bytes[idx - 1] as char).is_ascii_alphanumeric();
        let word_end = bytes.get(idx + 1).is_none_or(|b| !(*b as char).is_ascii_alphanumeric());
        if !(word_start && word_end) {
            continue;
        }
        let after = statement[idx + 1..].trim_start();
        let bound = if let Some(rest) = after.strip_prefix("from ") {
            Some(rest.trim_start())
        } else if let Some(rest) = after.strip_prefix('=') {
            let rest = rest.trim_start();
            rest.find(" to ").map(|p| &rest[..p]).filter(|lo| lo.len() <= 3)
        } else {
            None
        };
        if bound.is_some_and(|b| b.chars().next().is_some_and(|c| c.is_ascii_digit())) {
            out.insert(ch.to_string());
        }
    }
    out
}

/// The index name at the start of a `\sum_` subscript: a single letter or a Greek command.
fn leading_index_token(after: &str) -> Option<String> {
    if let Some(cmd) = after.strip_prefix('\\') {
        let len = cmd.chars().take_while(char::is_ascii_alphabetic).count();
        return (len > 0).then(|| cmd[..len].to_string());
    }
    let mut chars = after.chars();
    let first = chars.next().filter(char::is_ascii_alphabetic)?;
    let next = chars.next();
    next.is_none_or(|c| !c.is_ascii_alphanumeric()).then(|| first.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::scan_statement_symbols;
    use super::*;

    fn names(statement: &str) -> Vec<String> {
        scan_statement_symbols(statement, None).into_iter().map(|s| s.name).collect()
    }

    fn assumptions_of(statement: &str, name: &str) -> Vec<String> {
        scan_statement_symbols(statement, None)
            .into_iter()
            .find(|s| s.name == name)
            .map(|s| s.assumptions)
            .unwrap_or_default()
    }

    #[test]
    fn leibniz_d_is_not_a_symbol() {
        assert_eq!(names("Step 1: d/dx [x^2 sin x] = 2x sin x + x^2 cos x"), vec!["x"]);
        assert_eq!(names("Compute d^2/dx^2 (x^3)"), vec!["x"]);
        assert_eq!(names("Show d/d\\theta \\sin\\theta = \\cos\\theta"), vec!["theta"]);
        assert_eq!(names("Evaluate \\frac{d}{dt} (t^2)"), vec!["t"]);
    }

    #[test]
    fn real_d_variable_survives() {
        assert!(names("Let d = 3 and compute d^2 + 1").contains(&"d".to_string()));
        assert!(names("Compute d/2 + x^2").contains(&"d".to_string()));
        assert!(!is_differential_d("d/2", 0, 1));
        assert!(is_differential_d("d/\\partial x", 0, 1));
    }

    #[test]
    fn summation_index_is_integer() {
        assert_eq!(assumptions_of("Compute \\sum_{k=1}^n k^2", "k"), vec!["integer"]);
        assert_eq!(
            assumptions_of("Compute the sum of k^2 for k from 1 to n", "k"),
            vec!["integer"]
        );
        // A letter outside any sum keeps the real default.
        assert_eq!(assumptions_of("Compute x^2 + 1", "x"), vec!["real"]);
        assert!(summation_indices("Evaluate \\sum_j a_j").contains("j"));
        assert!(summation_indices("sum of k^2, k = 1 to n").contains("k"));
        assert!(summation_indices("Compute x^2 for x from 0 to 1").is_empty());
    }
}
