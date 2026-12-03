//! Solve-facing TeX helpers for Investigate `derive_solve` hand-offs (audit F21): clean a display
//! equation body, expand the paper's own macros, and list the equation's free symbols.
//!
//! Zero model calls. Expansion uses only the paper's `skeleton.macros` (`\def`, `\newcommand`).

use research_tools::skeleton::MacroDef;
use research_tools::solve_model::{validate_expr_name, SymbolSpec};
use std::collections::{BTreeMap, BTreeSet};

/// Display-math environments whose wrapper is removed from an equation statement.
const OUTER_MATH_ENVS: &[&str] = &[
    "equation", "eqnarray", "align", "gather", "multline", "flalign", "alignat", "displaymath",
];
/// Paper redefinitions of these are not expanded: Solve and KaTeX already know the standard meaning.
const PROTECTED_MACROS: &[&str] = &[
    "frac", "dfrac", "tfrac", "sqrt", "left", "right", "sum", "int", "prod", "partial", "cdot",
    "times", "log", "ln", "exp", "sin", "cos", "tan", "sinh", "cosh", "tanh", "lim", "over",
    "begin", "end", "label", "mathrm", "text", "rm", "pi",
];
const MAX_EXPANSION_PASSES: usize = 8;
const MAX_EXPANDED_BYTES: usize = 8_000;
const GREEK: &[&str] = &[
    "alpha", "beta", "gamma", "delta", "epsilon", "varepsilon", "zeta", "eta", "theta", "vartheta",
    "iota", "kappa", "lambda", "mu", "nu", "xi", "rho", "varrho", "sigma", "tau", "upsilon", "phi",
    "varphi", "chi", "psi", "omega", "Gamma", "Delta", "Theta", "Lambda", "Xi", "Sigma", "Upsilon",
    "Phi", "Psi", "Omega",
];
/// Commands whose braced argument is a name or text, never a free symbol.
const SKIP_ARG_CMDS: &[&str] = &[
    "label", "tag", "text", "textrm", "textit", "textbf", "mbox", "hbox", "mathrm", "operatorname",
    "begin", "end", "eqref", "ref", "cite",
];
/// Font switches (`{\rm Re}`): the rest of the group is text.
const FONT_SWITCHES: &[&str] = &["rm", "bf", "it", "sf", "tt", "cal"];
const FUNCTION_WORDS: &[&str] = &[
    "sin", "cos", "tan", "log", "ln", "exp", "max", "min", "lim", "det", "tr", "sinh", "cosh",
    "tanh", "arg", "sup", "inf",
];

fn next_char_len(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(1, char::len_utf8)
}

/// Remove one outer display wrapper (`\begin{eqnarray}`, `$$`, `\[`) when the span carries it.
fn strip_outer_math_env(raw: &str) -> &str {
    let mut cur = raw.trim();
    loop {
        if let Some(inner) = cur.strip_prefix("$$").and_then(|r| r.strip_suffix("$$")) {
            cur = inner.trim();
            continue;
        }
        if let Some(inner) = cur.strip_prefix("\\[").and_then(|r| r.strip_suffix("\\]")) {
            cur = inner.trim();
            continue;
        }
        let Some(rest) = cur.strip_prefix("\\begin{") else { break };
        let Some(close) = rest.find('}') else { break };
        let env = &rest[..close];
        if !OUTER_MATH_ENVS.contains(&env.trim_end_matches('*')) {
            break;
        }
        let mut body = rest[close + 1..].trim_start();
        if env.starts_with("alignat") {
            if let Some(cols) = body.strip_prefix('{').and_then(|r| r.find('}').map(|c| &r[c + 1..])) {
                body = cols;
            }
        }
        let end_tag = format!("\\end{{{env}}}");
        cur = body.trim_end().strip_suffix(end_tag.as_str()).unwrap_or(body).trim();
    }
    cur
}

/// Byte index just past the `}` closing the group that `t` opens with `{`; `None` when unclosed.
fn braced_group_end(t: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in t.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Skip one braced argument (after optional whitespace); returns the remainder (empty if unclosed).
fn skip_braced_arg(s: &str) -> &str {
    let t = s.trim_start();
    if !t.starts_with('{') {
        return s;
    }
    braced_group_end(t).map_or("", |end| &t[end..])
}

/// Clean a display-equation body for Solve: drop the outer environment, `\label`, `\tag`,
/// `\nonumber`/`\notag`, alignment `&` and comments, turn `\\` into a newline, and trim the
/// trailing sentence punctuation the paper puts after the equation. Only the outer alignment is
/// removed: `&` and `\\` inside a nested environment (`pmatrix`, `cases`, `array`, ...) or a brace
/// group (`\substack{..}`) are matrix/case structure and are copied verbatim.
pub(super) fn clean_display_math(raw: &str) -> String {
    let body = strip_outer_math_env(raw);
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    let (mut env_depth, mut brace_depth) = (0usize, 0usize);
    while let Some(ch) = rest.chars().next() {
        let nested = env_depth > 0 || brace_depth > 0;
        if let Some(after) = rest.strip_prefix("\\\\") {
            if nested {
                out.push_str("\\\\");
                rest = after;
                continue;
            }
            out.push('\n');
            rest = match after.strip_prefix('[').and_then(|r| r.find(']').filter(|&c| c < 16).map(|c| &r[c + 1..])) {
                Some(r) => r,
                None => after,
            };
            continue;
        }
        if ch == '\\' {
            let name_len = rest[1..].bytes().take_while(u8::is_ascii_alphabetic).count();
            let name = &rest[1..1 + name_len];
            if matches!(name, "label" | "tag") {
                rest = skip_braced_arg(&rest[1 + name_len..]);
            } else if matches!(name, "nonumber" | "notag") {
                rest = &rest[1 + name_len..];
            } else {
                match name {
                    "begin" => env_depth += 1,
                    "end" => env_depth = env_depth.saturating_sub(1),
                    _ => {}
                }
                let len = if name_len > 0 {
                    1 + name_len
                } else if rest.len() > 1 {
                    1 + next_char_len(rest, 1)
                } else {
                    1
                };
                out.push_str(&rest[..len]);
                rest = &rest[len..];
            }
            continue;
        }
        match ch {
            '&' if !nested => out.push(' '),
            '{' => {
                brace_depth += 1;
                out.push(ch);
            }
            '}' => {
                brace_depth = brace_depth.saturating_sub(1);
                out.push(ch);
            }
            '%' => {
                rest = rest.find('\n').map_or("", |i| &rest[i..]);
                continue;
            }
            _ => out.push(ch),
        }
        rest = &rest[ch.len_utf8()..];
    }
    let lines: Vec<String> = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n").trim_end_matches([',', '.', ';', ' ']).trim().to_string()
}

/// Read one macro argument at `pos`: a braced group (without braces), a control word, or a char.
fn read_macro_arg(tex: &str, pos: usize) -> Option<(String, usize)> {
    let start = pos + (tex[pos..].len() - tex[pos..].trim_start().len());
    let rest = &tex[start..];
    let first = rest.chars().next()?;
    if first == '{' {
        let end = braced_group_end(rest)?;
        return Some((rest[1..end - 1].to_string(), start + end));
    }
    if first == '\\' {
        let word = rest[1..].bytes().take_while(u8::is_ascii_alphabetic).count();
        let len = if word == 0 { 1 + rest[1..].chars().next().map_or(0, char::len_utf8) } else { 1 + word };
        return Some((rest[..len].to_string(), start + len));
    }
    if first == '}' {
        return None;
    }
    Some((first.to_string(), start + first.len_utf8()))
}

fn expand_once(tex: &str, table: &BTreeMap<&str, &MacroDef>) -> (String, bool) {
    let mut out = String::with_capacity(tex.len());
    let mut changed = false;
    let mut i = 0;
    while i < tex.len() {
        if tex.as_bytes()[i] != b'\\' {
            let len = next_char_len(tex, i);
            out.push_str(&tex[i..i + len]);
            i += len;
            continue;
        }
        let word_end = i + 1 + tex[i + 1..].bytes().take_while(u8::is_ascii_alphabetic).count();
        if word_end == i + 1 {
            let len = if i + 1 < tex.len() { 1 + next_char_len(tex, i + 1) } else { 1 };
            out.push_str(&tex[i..i + len]);
            i += len;
            continue;
        }
        let name = &tex[i..word_end];
        let Some(def) = table.get(name) else {
            out.push_str(name);
            i = word_end;
            continue;
        };
        let mut pos = word_end;
        let mut args = Vec::new();
        for _ in 0..def.arity {
            let Some((arg, next)) = read_macro_arg(tex, pos) else { break };
            args.push(arg);
            pos = next;
        }
        if args.len() < usize::from(def.arity) {
            out.push_str(name);
            i = word_end;
            continue;
        }
        let mut body = def.body.clone();
        for (k, arg) in args.iter().enumerate().rev() {
            body = body.replace(&format!("#{}", k + 1), arg);
        }
        out.push_str(&body);
        changed = true;
        i = pos;
    }
    (out, changed)
}

/// Expand the paper's own macros (e.g. `\def\f{\frac}`) so Solve sees standard TeX. Bounded:
/// at most `MAX_EXPANSION_PASSES` passes, and a pass that grows past `MAX_EXPANDED_BYTES` is dropped.
pub(super) fn expand_paper_macros(tex: &str, macros: &[MacroDef]) -> String {
    let table: BTreeMap<&str, &MacroDef> = macros
        .iter()
        .filter(|m| !PROTECTED_MACROS.contains(&m.name.trim_start_matches('\\')))
        .map(|m| (m.name.as_str(), m))
        .collect();
    let mut cur = tex.to_string();
    if table.is_empty() {
        return cur;
    }
    for _ in 0..MAX_EXPANSION_PASSES {
        let (next, changed) = expand_once(&cur, &table);
        if !changed || next.len() > MAX_EXPANDED_BYTES {
            break;
        }
        cur = next;
    }
    cur
}

/// Subscript after a symbol: `_A`, `_{A}` (as `_A`), `_{AB}` or `_{\rm eff}` (kept braced).
fn read_subscript(tex: &str, pos: usize) -> (String, usize) {
    let Some(rest) = tex[pos..].strip_prefix('_') else { return (String::new(), pos) };
    if let Some(inner) = rest.strip_prefix('{') {
        let Some(close) = inner.find('}') else { return (String::new(), pos) };
        let content = inner[..close].trim();
        if content.is_empty() || content.contains('{') || content.chars().count() > 12 {
            return (String::new(), pos);
        }
        let sub = if content.chars().count() == 1 { format!("_{content}") } else { format!("_{{{content}}}") };
        return (sub, pos + 3 + close);
    }
    match rest.chars().next() {
        Some(ch) if ch.is_ascii_alphanumeric() => (format!("_{ch}"), pos + 1 + ch.len_utf8()),
        _ => (String::new(), pos),
    }
}

/// Index just before the `}` that closes the group containing `pos`; `None` at top level.
fn skip_to_group_end(tex: &str, pos: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (k, c) in tex[pos..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 0 => return Some(pos + k),
            '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// End of the one token an unbraced top-level font switch (`\cal L`, `\rm d`) applies to: the
/// next letter run, braced group or control word.
fn skip_font_switch_token(tex: &str, pos: usize) -> usize {
    let start = pos + (tex[pos..].len() - tex[pos..].trim_start().len());
    let rest = &tex[start..];
    match rest.as_bytes().first() {
        Some(b'{') => start + braced_group_end(rest).unwrap_or(rest.len()),
        Some(b'\\') => start + 1 + rest[1..].bytes().take_while(u8::is_ascii_alphabetic).count().max(1),
        Some(c) if c.is_ascii_alphabetic() => start + rest.bytes().take_while(u8::is_ascii_alphabetic).count(),
        _ => start,
    }
}

/// Is the one-letter run `d` at `i..i + 1` a differential or Leibniz operator rather than a
/// symbol: `d^4x`, `d x`, `d\theta`, `\,d\tau`, or the numerator of `\frac{d}{dt}` / `\frac{d^2}{dx^2}`?
fn is_differential_d(tex: &str, i: usize) -> bool {
    let mut after = &tex[i + 1..];
    if let Some(sup) = after.strip_prefix('^') {
        let sup = sup.trim_start();
        after = if sup.starts_with('{') {
            braced_group_end(sup).map_or("", |e| &sup[e..])
        } else {
            sup.trim_start_matches(|c: char| c.is_ascii_digit())
        };
    }
    let mut next = after.trim_start();
    while let Some(r) = ["\\,", "\\;", "\\!", "\\ ", "~"].iter().find_map(|p| next.strip_prefix(p)) {
        next = r.trim_start();
    }
    let starts_variable = next.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || next.strip_prefix('\\').is_some_and(|r| {
            let word = r.bytes().take_while(u8::is_ascii_alphabetic).count();
            GREEK.contains(&&r[..word])
        });
    if starts_variable {
        return true;
    }
    // `\frac{d}{d..}`: a numerator that is just `d` (or `d^n`) over a denominator starting with `d`.
    let before = tex[..i].trim_end();
    let Some(open) = before.strip_suffix('{').filter(|b| b.trim_end().ends_with("\\frac")) else {
        return false;
    };
    let num = &tex[open.len()..];
    braced_group_end(num).is_some_and(|e| num[e..].trim_start().starts_with("{d"))
}

/// Solve's identifier form of a TeX symbol name, mirroring Solve setup's prefill
/// (`normalize_symbol_token`): drop the backslash (`\gamma_A` -> `gamma_A`), map `\varepsilon` ->
/// `eps` etc., flatten a subscript to its letters and digits (`L_{a,b}` -> `L_ab`,
/// `T_{\rm eff}` -> `T_eff`), and drop the name when Solve setup's validator would still reject it.
pub(super) fn solve_symbol_name(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (base, sub) = raw.split_once('_').unwrap_or((raw, ""));
    let base = match base.trim().trim_start_matches('\\') {
        "varepsilon" => "eps",
        "varphi" => "phi",
        "vartheta" => "theta",
        "varrho" => "rho",
        other => other,
    };
    let mut flat = String::new();
    let mut rest = sub;
    while let Some(c) = rest.chars().next() {
        if c == '\\' {
            let word = rest[1..].bytes().take_while(u8::is_ascii_alphabetic).count();
            let name = &rest[1..1 + word];
            if !FONT_SWITCHES.contains(&name) && !SKIP_ARG_CMDS.contains(&name) {
                flat.push_str(name);
            }
            let len = if word > 0 || rest.len() == 1 { 1 + word } else { 1 + next_char_len(rest, 1) };
            rest = &rest[len..];
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            flat.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    let flat = flat.trim_matches('_');
    if flat.is_empty() && !sub.trim().is_empty() {
        return None; // `z_*`: a decoration Solve cannot name; never conflate it with `z`.
    }
    let name = if flat.is_empty() { base.to_string() } else { format!("{base}_{flat}") };
    validate_expr_name(&name).ok()?;
    Some(name)
}

/// Record a symbol under Solve's identifier form (see [`solve_symbol_name`]), once.
fn push_symbol(out: &mut Vec<String>, raw: &str) {
    if let Some(name) = solve_symbol_name(raw) {
        if !out.contains(&name) {
            out.push(name);
        }
    }
}

/// Free symbols of a (cleaned, macro-expanded) equation, in order of first appearance and in
/// Solve's identifier form: single letters with an optional subscript (`S_A`, `L_ab`) and Greek
/// letters (`sigma`, `gamma_A`). Skips control words, function names, `\pi`, the differential
/// `d` (`dx`, `d^4x`, `d\theta`, `\frac{d}{dt}`), and the arguments of `\label`, `\text`,
/// `\mathrm`, `\mbox` and font switches.
pub(super) fn equation_free_symbols(tex: &str) -> Vec<String> {
    let b = tex.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            let end = i + 1 + tex[i + 1..].bytes().take_while(u8::is_ascii_alphabetic).count();
            if end == i + 1 {
                i += 1 + if i + 1 < b.len() { next_char_len(tex, i + 1) } else { 0 };
                continue;
            }
            let name = &tex[i + 1..end];
            i = if SKIP_ARG_CMDS.contains(&name) {
                tex.len() - skip_braced_arg(&tex[end..]).len()
            } else if FONT_SWITCHES.contains(&name) {
                // `{\rm Re}`: rest of the group is text; a top-level `\cal L` covers one token only.
                skip_to_group_end(tex, end).unwrap_or_else(|| skip_font_switch_token(tex, end))
            } else if GREEK.contains(&name) {
                let (sub, next) = read_subscript(tex, end);
                push_symbol(&mut out, &format!("\\{name}{sub}"));
                next
            } else {
                end
            };
            continue;
        }
        if b[i].is_ascii_alphabetic() {
            let run_end = i + tex[i..].bytes().take_while(u8::is_ascii_alphabetic).count();
            let run = &tex[i..run_end];
            let after_caret = i > 0 && b[i - 1] == b'^';
            if after_caret {
                // `^x` superscripts only the first letter.
                push_symbol(&mut out, &run[..1]);
                i += 1;
                continue;
            }
            let mut next_i = run_end;
            if run == "d" && is_differential_d(tex, i) {
                i = run_end;
                continue;
            }
            if !(run.len() > 1 && FUNCTION_WORDS.contains(&run)) {
                for (k, ch) in run.char_indices() {
                    let last = i + k + 1 == run_end;
                    if ch == 'd' && !last {
                        continue;
                    }
                    if last {
                        let (sub, next) = read_subscript(tex, run_end);
                        push_symbol(&mut out, &format!("{ch}{sub}"));
                        next_i = next;
                    } else {
                        push_symbol(&mut out, &ch.to_string());
                    }
                }
            }
            i = next_i;
            continue;
        }
        i += next_char_len(tex, i);
    }
    out
}

/// Equation free symbols first (they are what the statement uses), then the skeleton-table symbols
/// not already present; capped at `cap`. Every name is put in Solve's identifier form (the table
/// holds raw TeX such as `\gamma_{A}`), and names Solve setup would reject are dropped.
pub(super) fn merge_symbols(free: Vec<String>, table: Vec<SymbolSpec>, cap: usize) -> Vec<SymbolSpec> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let free_specs = free.into_iter().map(|name| SymbolSpec { name, assumptions: Vec::new() });
    for mut spec in free_specs.chain(table) {
        let Some(name) = solve_symbol_name(&spec.name) else { continue };
        if seen.insert(name.clone()) {
            spec.name = name;
            out.push(spec);
        }
    }
    out.truncate(cap);
    out
}

#[cfg(test)]
#[path = "investigation_handoff_tex_tests.rs"]
mod tests;
