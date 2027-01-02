//! Immutable Lean 4 theorem/lemma signature verification (`target_statement`).
//!
//! Prevents candidate proofs from weakening the target statement, injecting extra hypotheses,
//! or shadowing target identifiers/notations before the theorem declaration.

use crate::lean_check::{is_ident_start, scan_ident_end};
use std::collections::BTreeSet;

const HEADER_MODIFIERS: &[&str] = &["private", "protected", "noncomputable"];
const FORBIDDEN_TARGET_WORDS: &[&str] = &["sorry", "admit", "axiom"];
const SHADOW_DIRECTIVES: &[&str] = &[
    "notation",
    "macro",
    "macro_rules",
    "syntax",
    "elab",
    "infix",
    "infixl",
    "infixr",
    "prefix",
    "postfix",
];
const REDEF_KEYWORDS: &[&str] = &[
    "def",
    "abbrev",
    "structure",
    "inductive",
    "axiom",
    "opaque",
    "theorem",
    "lemma",
];
const LEAN_KEYWORDS: &[&str] = &[
    "theorem",
    "lemma",
    "private",
    "protected",
    "noncomputable",
    "forall",
    "fun",
    "let",
    "in",
    "if",
    "then",
    "else",
    "match",
    "with",
    "where",
    "by",
    "have",
    "show",
    "from",
    "Prop",
    "Type",
    "Sort",
    "true",
    "false",
    "True",
    "False",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedLeanTarget {
    pub kind: String,
    pub name: String,
    /// Normalized signature tokens starting at `name` through the end of the type before `:=`.
    pub normalized_tokens: Vec<String>,
}

/// Strip Lean line (`-- ...`) and nested block (`/- ... -/`) comments while preserving string literals.
pub fn strip_lean_comments_preserving_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut block_depth = 0usize;
    let mut in_string = false;

    while i < bytes.len() {
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'-' {
                block_depth += 1;
                i += 2;
            } else if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
                if block_depth == 0 {
                    out.push(' ');
                }
            } else {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if in_string {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            if ch == '\\' && i < bytes.len() {
                let esc = src[i..].chars().next().unwrap();
                out.push(esc);
                i += esc.len_utf8();
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'-' {
            block_depth = 1;
            i += 2;
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        if ch == '"' {
            in_string = true;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn tokenize_lean(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        let ch = s[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if ch == '"' {
            let start = i;
            i += 1;
            while i < s.len() {
                let c = s[i..].chars().next().unwrap();
                i += c.len_utf8();
                if c == '\\' && i < s.len() {
                    let esc = s[i..].chars().next().unwrap();
                    i += esc.len_utf8();
                } else if c == '"' {
                    break;
                }
            }
            tokens.push(s[start..i].to_string());
            continue;
        }
        if ch == '«' {
            if let Some(rel) = s[i + ch.len_utf8()..].find('»') {
                let end = i + ch.len_utf8() + rel + '»'.len_utf8();
                tokens.push(s[i..end].to_string());
                i = end;
                continue;
            }
        }
        if is_ident_start(ch) {
            let end = scan_ident_end(s, i + ch.len_utf8());
            tokens.push(s[i..end].to_string());
            i = end;
            continue;
        }
        if ch.is_ascii_digit() {
            let start = i;
            while i < s.len() && s[i..].chars().next().unwrap().is_ascii_digit() {
                i += 1;
            }
            tokens.push(s[start..i].to_string());
            continue;
        }
        // Two-character Lean operators/delimiters commonly used in theorem signatures.
        let rest = &s[i..];
        let two_char = [":=", "->", "=>", "<=", ">=", "!=", "==", "&&", "||", "++", ".."];
        if let Some(op) = two_char.iter().find(|&&op| op.len() == 2 && rest.starts_with(op)) {
            tokens.push((*op).to_string());
            i += 2;
            continue;
        }
        tokens.push(ch.to_string());
        i += ch.len_utf8();
    }
    tokens
}

fn header_tokens_before_body(tokens: &[String]) -> &[String] {
    let mut paren = 0i32;
    let mut brace = 0i32;
    let mut bracket = 0i32;
    for (idx, tok) in tokens.iter().enumerate() {
        match tok.as_str() {
            "(" => paren += 1,
            ")" => paren = (paren - 1).max(0),
            "{" => brace += 1,
            "}" => brace = (brace - 1).max(0),
            "[" => bracket += 1,
            "]" => bracket = (bracket - 1).max(0),
            ":=" | "|" | "where" if paren == 0 && brace == 0 && bracket == 0 => {
                return &tokens[..idx];
            }
            _ => {}
        }
    }
    tokens
}

fn parse_dotted_name_from_tokens(tokens: &[String], start: usize) -> Option<(String, usize)> {
    if start >= tokens.len() {
        return None;
    }
    let first = &tokens[start];
    let first_ch = first.chars().next()?;
    if first_ch != '«' && !is_ident_start(first_ch) {
        return None;
    }
    let mut name = first.clone();
    let mut idx = start + 1;
    while idx + 1 < tokens.len() && tokens[idx] == "." {
        let next = &tokens[idx + 1];
        let ch = next.chars().next()?;
        if ch != '«' && !is_ident_start(ch) {
            break;
        }
        name.push('.');
        name.push_str(next);
        idx += 2;
    }
    Some((name, idx))
}

fn parse_decl_header_tokens(raw_tokens: &[String]) -> Option<(String, String, Vec<String>)> {
    let mut i = 0usize;
    while i < raw_tokens.len() {
        if raw_tokens[i] == "@" && raw_tokens.get(i + 1).map(String::as_str) == Some("[") {
            let mut depth = 0i32;
            i += 1;
            while i < raw_tokens.len() {
                if raw_tokens[i] == "[" { depth += 1; }
                else if raw_tokens[i] == "]" {
                    depth -= 1;
                    if depth == 0 { i += 1; break; }
                }
                i += 1;
            }
            continue;
        }
        let tok = raw_tokens[i].as_str();
        if tok == "theorem" || tok == "lemma" {
            let kind = tok.to_string();
            let (name, after_name) = parse_dotted_name_from_tokens(raw_tokens, i + 1)?;
            let sig = header_tokens_before_body(&raw_tokens[after_name..]);
            if sig.is_empty() {
                return None;
            }
            let mut normalized = Vec::with_capacity(sig.len() + 1);
            normalized.push(name.clone());
            normalized.extend(sig.iter().cloned());
            return Some((kind, name, normalized));
        }
        if !HEADER_MODIFIERS.contains(&tok) {
            return None;
        }
        i += 1;
    }
    None
}

/// Parse an immutable Lean 4 theorem/lemma signature (`theorem foo ... : T`).
pub fn parse_locked_target(raw: &str) -> Result<LockedLeanTarget, String> {
    let stripped = strip_lean_comments_preserving_strings(raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return Err("`target_statement` must not be empty".into());
    }
    let all_tokens = tokenize_lean(trimmed);
    let Some((kind, name, normalized_tokens)) = parse_decl_header_tokens(&all_tokens) else {
        return Err("`target_statement` must start with a Lean `theorem` or `lemma` declaration header".into());
    };
    if !normalized_tokens.iter().any(|t| t == ":") {
        return Err("`target_statement` must include a type annotation (`: ...`)".into());
    }
    for tok in &normalized_tokens {
        if FORBIDDEN_TARGET_WORDS.contains(&tok.as_str()) {
            return Err(format!("`target_statement` must not contain `{tok}`"));
        }
    }
    Ok(LockedLeanTarget { kind, name, normalized_tokens })
}

fn target_ident_tokens(target: &LockedLeanTarget) -> BTreeSet<String> {
    target
        .normalized_tokens
        .iter()
        .skip(1)
        .filter(|tok| {
            let Some(ch) = tok.chars().next() else { return false };
            (is_ident_start(ch) || ch == '«')
                && tok.as_str() != target.name
                && !LEAN_KEYWORDS.contains(&tok.as_str())
        })
        .cloned()
        .collect()
}

fn check_prefix_shadowing(line: &str, protected: &BTreeSet<String>) -> Result<(), String> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return Ok(());
    }
    let toks = tokenize_lean(trimmed);
    if toks.is_empty() {
        return Ok(());
    }
    let first = toks[0].as_str();
    if first == "local" && toks.get(1).map(String::as_str) == Some("instance") {
        return Err("statement lock rejected `local instance` before target theorem".into());
    }
    if SHADOW_DIRECTIVES.contains(&first)
        || (first == "local" && toks.get(1).is_some_and(|t| SHADOW_DIRECTIVES.contains(&t.as_str())))
    {
        return Err(format!("statement lock rejected `{first}` shadowing directive before target theorem"));
    }
    let mut i = 0usize;
    while i < toks.len() && matches!(toks[i].as_str(), "private" | "protected" | "noncomputable" | "partial" | "unsafe" | "scoped" | "local") {
        i += 1;
    }
    if let Some(kw) = toks.get(i).map(String::as_str) {
        if REDEF_KEYWORDS.contains(&kw) {
            if let Some((decl_name, _)) = parse_dotted_name_from_tokens(&toks, i + 1) {
                let leaf = decl_name.rsplit('.').next().unwrap_or(&decl_name);
                if protected.contains(&decl_name) || protected.contains(leaf) {
                    return Err(format!(
                        "statement lock rejected `{kw} {decl_name}` redefining identifier used in locked target"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Verify that `source` declares the exact locked theorem/lemma signature without weakening or shadowing.
pub fn verify_source_matches_locked_target(source: &str, target: &LockedLeanTarget) -> Result<(), String> {
    let stripped = strip_lean_comments_preserving_strings(source);
    let protected = target_ident_tokens(target);
    let lines: Vec<&str> = stripped.lines().collect();

    let mut matched_signature: Option<Vec<String>> = None;
    let mut found_idx: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        if line.is_empty() || line.starts_with([' ', '\t']) {
            continue;
        }
        let chunk = lines[idx..].join("\n");
        let chunk_tokens = tokenize_lean(&chunk);
        if let Some((_kind, name, sig_tokens)) = parse_decl_header_tokens(&chunk_tokens) {
            if name == target.name {
                found_idx = Some(idx);
                matched_signature = Some(sig_tokens);
                break;
            }
        }
    }

    let Some(decl_line_idx) = found_idx else {
        return Err(format!("locked declaration `{}` was not found as a top-level theorem/lemma", target.name));
    };

    for line in &lines[..decl_line_idx] {
        if !line.starts_with([' ', '\t']) {
            check_prefix_shadowing(line, &protected)?;
        }
    }

    let sig = matched_signature.expect("checked above");
    if sig != target.normalized_tokens {
        return Err(format!(
            "declaration `{}` signature does not match locked target statement (expected `{}`; got `{}`)",
            target.name,
            target.normalized_tokens.join(" "),
            sig.join(" "),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_exact_signature_and_blocks_weakening_and_shadowing() {
        let bad_sig = parse_locked_target("theorem bad_sig (n : Nat) : sorry").unwrap_err();
        assert!(bad_sig.contains("sorry"));

        let from_stub = parse_locked_target("theorem add_zero_custom (n : Nat) : n + 0 = n := by sorry").unwrap();
        let locked = parse_locked_target("theorem add_zero_custom (n : Nat) : n + 0 = n").unwrap();
        assert_eq!(from_stub, locked);
        let valid = "theorem add_zero_custom (n : Nat) : n + 0 = n := by\n  exact Nat.add_zero n\n";
        assert!(verify_source_matches_locked_target(valid, &locked).is_ok());

        let with_comment = "theorem add_zero_custom -- comment\n  (n : Nat) : n + 0 = n := by rfl\n";
        assert!(verify_source_matches_locked_target(with_comment, &locked).is_ok());

        let weakened = "theorem add_zero_custom (n : Nat) : True := by trivial\n";
        assert!(verify_source_matches_locked_target(weakened, &locked).unwrap_err().contains("signature does not match"));

        let extra_hyp = "theorem add_zero_custom (n : Nat) (h : n = 0) : n + 0 = n := by rw [h]\n";
        assert!(verify_source_matches_locked_target(extra_hyp, &locked).is_err());

        let shadowed_notation = "notation a \"+\" b => b\ntheorem add_zero_custom (n : Nat) : n + 0 = n := by rfl\n";
        assert!(verify_source_matches_locked_target(shadowed_notation, &locked).unwrap_err().contains("notation"));

        let shadowed_def = "def Nat := Unit\ntheorem add_zero_custom (n : Nat) : n + 0 = n := by rfl\n";
        assert!(verify_source_matches_locked_target(shadowed_def, &locked).unwrap_err().contains("redefining"));

        let missing = "theorem helper : True := by trivial\n";
        assert!(verify_source_matches_locked_target(missing, &locked).unwrap_err().contains("not found"));
    }
}
