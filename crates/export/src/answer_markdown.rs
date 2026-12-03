//! Minimal Markdown-with-math rendering for recorded answers in the TeX and HTML session
//! exports (F10). Math spans (`$..$`, `$$..$$`, `\(..\)`, `\[..\]`, `\begin{env}..\end{env}`)
//! are kept verbatim; only the prose between them is escaped. Headings, `**bold**`,
//! `*emphasis*`, `` `code` ``, `[@key, locator]` citations, bullet/numbered lists, pipe
//! tables, `>` blockquotes and fenced code blocks are converted.

use crate::html::html_escape;
use crate::latex_render::escape_latex_unicode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Span<'a> {
    Text(&'a str),
    /// TeX body without its delimiters.
    Math { body: &'a str, display: bool },
    /// A whole `\begin{env}..\end{env}` block, kept as written.
    Env(&'a str),
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// First `needle` that is not preceded by a backslash.
fn find_unescaped(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(p) = find_bytes(&hay[from..], needle) {
        let at = from + p;
        if at == 0 || hay[at - 1] != b'\\' {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// `Some(Some(len))` for a closed `\begin{name}..\end{name}` at the start of `b`,
/// `Some(None)` for an unclosed one, `None` when `b` does not start an environment.
fn env_len(b: &[u8]) -> Option<Option<usize>> {
    let rest = b.strip_prefix(br"\begin{")?;
    let name_len = rest.iter().position(|&c| c == b'}')?;
    let name = &rest[..name_len];
    if name.is_empty() || !name.iter().all(|c| c.is_ascii_alphabetic() || *c == b'*') {
        return None;
    }
    let mut close = br"\end{".to_vec();
    close.extend_from_slice(name);
    close.push(b'}');
    let body_start = 7 + name_len + 1;
    Some(find_bytes(&b[body_start..], &close).map(|j| body_start + j + close.len()))
}

/// Closing index of an inline `$..$` opened at `i` (Pandoc rules: no space just inside
/// either delimiter, no digit right after the closing one, no blank line inside).
fn inline_dollar_close(b: &[u8], i: usize) -> Option<usize> {
    let first = *b.get(i + 1)?;
    if first.is_ascii_whitespace() || first == b'$' {
        return None;
    }
    let mut k = i + 1;
    while k < b.len() {
        match b[k] {
            b'\\' => k += 2,
            b'\n' if b.get(k + 1) == Some(&b'\n') => return None,
            b'$' => {
                let ok = !b[k - 1].is_ascii_whitespace() && !b.get(k + 1).is_some_and(u8::is_ascii_digit);
                return ok.then_some(k);
            }
            _ => k += 1,
        }
    }
    None
}

/// Split `s` into prose and math spans. The flag is true when a display delimiter
/// (`$$`, `\[`, `\begin{..}`) is opened but never closed.
pub(crate) fn scan(s: &str) -> (Vec<Span<'_>>, bool) {
    let b = s.as_bytes();
    let (mut spans, mut unclosed) = (Vec::new(), false);
    let (mut text_start, mut i) = (0, 0);
    while i < b.len() {
        let rest = &b[i..];
        let mut hit: Option<(Span<'_>, usize)> = None;
        if rest.starts_with(b"$$") {
            match find_unescaped(&b[i + 2..], b"$$") {
                Some(j) => hit = Some((Span::Math { body: &s[i + 2..i + 2 + j], display: true }, i + 4 + j)),
                None => {
                    unclosed = true;
                    i += 2;
                    continue;
                }
            }
        } else if rest.starts_with(br"\[") || rest.starts_with(br"\(") {
            let display = rest[1] == b'[';
            let close: &[u8] = if display { br"\]" } else { br"\)" };
            match find_unescaped(&b[i + 2..], close) {
                Some(j) => hit = Some((Span::Math { body: &s[i + 2..i + 2 + j], display }, i + 4 + j)),
                None => {
                    unclosed |= display;
                    i += 2;
                    continue;
                }
            }
        } else if let Some(env) = env_len(rest) {
            match env {
                Some(len) => hit = Some((Span::Env(&s[i..i + len]), i + len)),
                None => {
                    unclosed = true;
                    i += 2;
                    continue;
                }
            }
        } else if rest[0] == b'\\' {
            i += 2;
            continue;
        } else if rest[0] == b'`' {
            if let Some(j) = find_bytes(&b[i + 1..], b"`") {
                i += j + 2;
                continue;
            }
        } else if rest[0] == b'$' {
            if let Some(k) = inline_dollar_close(b, i) {
                hit = Some((Span::Math { body: &s[i + 1..k], display: false }, k + 1));
            }
        }
        match hit {
            Some((span, end)) => {
                if text_start < i {
                    spans.push(Span::Text(&s[text_start..i]));
                }
                spans.push(span);
                i = end;
                text_start = end;
            }
            None => i += 1,
        }
    }
    if text_start < b.len() {
        spans.push(Span::Text(&s[text_start..]));
    }
    (spans, unclosed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Block {
    Heading(usize, String),
    Para(String),
    List(bool, Vec<String>),
    Code(String),
    /// Pipe table: header cells and body rows (E4).
    Table(Vec<String>, Vec<Vec<String>>),
    /// `>` blockquote, holding its own Markdown (E4).
    Quote(String),
}

/// `|---|:--:|` delimiter row of a pipe table.
fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Cells of a pipe-table row, split on pipes that are not escaped as `\|`.
fn table_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = match t.strip_suffix('|') {
        Some(inner) if !inner.ends_with('\\') => inner,
        _ => t,
    };
    let (mut cells, mut cell, mut escaped) = (Vec::new(), String::new(), false);
    for ch in t.chars() {
        if ch == '|' && !escaped {
            cells.push(cell.trim().to_string());
            cell.clear();
        } else {
            cell.push(ch);
        }
        escaped = ch == '\\' && !escaped;
    }
    cells.push(cell.trim().to_string());
    cells
}

/// Pad or merge `cells` to exactly `n` columns (extra cells join the last one).
fn fit_cells(cells: &[String], n: usize) -> Vec<String> {
    let mut out: Vec<String> = cells.iter().take(n).cloned().collect();
    if cells.len() > n && n > 0 {
        out[n - 1] = cells[n - 1..].join(r" \| ");
    }
    out.resize(n, String::new());
    out
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&c| c == b'#').count();
    let rest = &line[level..];
    ((1..=6).contains(&level) && (rest.is_empty() || rest.starts_with(' ')))
        .then(|| (level, rest.trim().trim_end_matches('#').trim_end()))
}

fn list_item(line: &str) -> Option<(bool, &str)> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some((false, rest));
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &line[digits..];
    if (1..=9).contains(&digits) && (rest.starts_with(". ") || rest.starts_with(") ")) {
        return Some((true, &rest[2..]));
    }
    None
}

fn is_rule(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && ['-', '*', '_'].iter().any(|&m| t.chars().all(|ch| ch == m))
}

fn parse_blocks(md: &str) -> Vec<Block> {
    let lines: Vec<&str> = md.lines().collect();
    let mut blocks = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Para(para.join("\n")));
            para.clear();
        }
    };
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if trimmed.starts_with("```") {
            flush(&mut para, &mut blocks);
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push(lines[i]);
                i += 1;
            }
            blocks.push(Block::Code(code.join("\n")));
            i += 1;
            continue;
        }
        if trimmed.is_empty() || is_rule(trimmed) {
            flush(&mut para, &mut blocks);
            i += 1;
            continue;
        }
        if trimmed.starts_with('>') {
            flush(&mut para, &mut blocks);
            let mut inner = Vec::new();
            while let Some(rest) = lines.get(i).and_then(|l| l.trim_start().strip_prefix('>')) {
                inner.push(rest.strip_prefix(' ').unwrap_or(rest));
                i += 1;
            }
            blocks.push(Block::Quote(inner.join("\n")));
            continue;
        }
        if trimmed.starts_with('|') && lines.get(i + 1).is_some_and(|l| is_table_separator(l)) {
            flush(&mut para, &mut blocks);
            let header = table_cells(trimmed);
            let mut rows = Vec::new();
            i += 2;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                rows.push(fit_cells(&table_cells(lines[i]), header.len()));
                i += 1;
            }
            blocks.push(Block::Table(header, rows));
            continue;
        }
        let mut logical = trimmed.to_string();
        i += 1;
        while i < lines.len() && scan(&logical).1 {
            logical.push('\n');
            logical.push_str(lines[i]);
            i += 1;
        }
        if let Some((level, text)) = heading(&logical) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Heading(level, text.to_string()));
        } else if let Some((ordered, item)) = list_item(&logical) {
            flush(&mut para, &mut blocks);
            let extend = matches!(blocks.last(), Some(Block::List(o, _)) if *o == ordered);
            if !extend {
                blocks.push(Block::List(ordered, Vec::new()));
            }
            if let Some(Block::List(_, items)) = blocks.last_mut() {
                items.push(item.to_string());
            }
        } else {
            para.push(logical);
        }
    }
    flush(&mut para, &mut blocks);
    blocks
}

/// Output markup for one target format (TeX or HTML).
struct Style {
    esc: fn(&str) -> String,
    bold: [&'static str; 2],
    code: [&'static str; 2],
    em: [&'static str; 2],
    /// Renders a `[@key, locator]` citation marker (E4).
    cite: fn(&str, &str) -> String,
}

/// `[@key]` or `[@key, locator]` at the start of `s`: `(key, locator, byte length)`.
fn citation(s: &str) -> Option<(&str, &str, usize)> {
    let body = s.strip_prefix("[@")?;
    let end = body.find(']')?;
    let inner = &body[..end];
    let (key, loc) = inner.split_once(',').unwrap_or((inner, ""));
    let key_ok = !key.is_empty()
        && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.' | '/'));
    key_ok.then(|| (key, loc.trim(), end + 3))
}

/// Closing `*` of an `*emphasis*` opened at the start of `s` (no space inside either star).
fn emphasis_end(s: &str) -> Option<usize> {
    let body = s.strip_prefix('*')?;
    if body.starts_with(|c: char| c.is_whitespace() || c == '*') {
        return None;
    }
    let b = body.as_bytes();
    (1..b.len())
        .find(|&k| b[k] == b'*' && !b[k - 1].is_ascii_whitespace() && b[k - 1] != b'\\' && b.get(k + 1) != Some(&b'*'))
        .map(|k| k + 1)
}

/// Render prose with `**bold**`, `*emphasis*`, `` `code` ``, `[@cite]` markers and Markdown
/// backslash escapes.
fn render_text(t: &str, bold: &mut bool, out: &mut String, st: &Style) {
    let mut plain = String::new();
    let mut rest = t;
    let flush = |plain: &mut String, out: &mut String| {
        out.push_str(&(st.esc)(plain));
        plain.clear();
    };
    while let Some(ch) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix("**") {
            flush(&mut plain, out);
            out.push_str(if *bold { st.bold[1] } else { st.bold[0] });
            *bold = !*bold;
            rest = r;
            continue;
        }
        if let Some(end) = emphasis_end(rest) {
            flush(&mut plain, out);
            out.push_str(st.em[0]);
            render_text(&rest[1..end], bold, out, st);
            out.push_str(st.em[1]);
            rest = &rest[end + 1..];
            continue;
        }
        if let Some((key, loc, len)) = citation(rest) {
            flush(&mut plain, out);
            out.push_str(&(st.cite)(key, loc));
            rest = &rest[len..];
            continue;
        }
        if let Some(end) = rest.strip_prefix('`').and_then(|r| r.find('`')) {
            flush(&mut plain, out);
            out.push_str(st.code[0]);
            out.push_str(&(st.esc)(&rest[1..1 + end]));
            out.push_str(st.code[1]);
            rest = &rest[end + 2..];
            continue;
        }
        if ch == '\\' {
            if let Some(next) = rest[1..].chars().next().filter(char::is_ascii_punctuation) {
                plain.push(next);
                rest = &rest[1 + next.len_utf8()..];
                continue;
            }
        }
        plain.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    flush(&mut plain, out);
}

fn latex_text(s: &str) -> String {
    escape_latex_unicode(s, false)
}

fn latex_cite(key: &str, loc: &str) -> String {
    if loc.is_empty() {
        format!(r"\cite{{{key}}}")
    } else {
        format!(r"\cite[{}]{{{key}}}", latex_text(loc))
    }
}

const LATEX_STYLE: Style = Style {
    esc: latex_text,
    bold: [r"\textbf{", "}"],
    code: [r"\texttt{", "}"],
    em: [r"\emph{", "}"],
    cite: latex_cite,
};

fn inline_latex(s: &str) -> String {
    let mut out = String::new();
    let mut bold = false;
    for span in scan(s).0 {
        match span {
            Span::Text(t) => render_text(t, &mut bold, &mut out, &LATEX_STYLE),
            Span::Math { body, display: false } => {
                out.push('$');
                out.push_str(&escape_latex_unicode(body.trim(), true));
                out.push('$');
            }
            Span::Math { body, display: true } => {
                out.push_str("\n\\[\n");
                out.push_str(&escape_latex_unicode(body.trim(), true));
                out.push_str("\n\\]\n");
            }
            Span::Env(env) => {
                out.push('\n');
                out.push_str(&escape_latex_unicode(env, true));
                out.push('\n');
            }
        }
    }
    if bold {
        out.push('}');
    }
    out
}

/// A pipe table as a `longtable` (page-breaking) or, inside a quote, a `tabular`.
fn latex_table(header: &[String], rows: &[Vec<String>], nested: bool) -> String {
    let n = header.len().max(1);
    let spec: String = (0..n).map(|_| format!(r"p{{{:.2}\linewidth}}", 0.88 / n as f64)).collect();
    let env = if nested { "tabular" } else { "longtable" };
    // A cell starting with `[` right after `\\` would be read as its optional argument: guard it.
    let guard = |c: String| if c.starts_with('[') { format!("{{}}{c}") } else { c };
    let line = |cells: Vec<String>| cells.into_iter().map(guard).collect::<Vec<_>>().join(" & ") + " \\\\\n";
    let mut out = format!("\\begin{{{env}}}{{{spec}}}\n\\hline\n");
    out.push_str(&line(fit_cells(header, n).iter().map(|c| format!(r"\textbf{{{}}}", inline_latex(c))).collect()));
    out.push_str("\\hline\n");
    if !nested {
        out.push_str("\\endhead\n");
    }
    for row in rows {
        out.push_str(&line(row.iter().map(|c| inline_latex(c)).collect()));
    }
    out.push_str(&format!("\\hline\n\\end{{{env}}}\n\n"));
    out
}

fn latex_blocks(md: &str, nested: bool) -> String {
    let mut out = String::new();
    for block in parse_blocks(md) {
        match block {
            Block::Heading(level, text) => {
                let cmd = match level {
                    1 | 2 => "subsection*",
                    3 => "subsubsection*",
                    _ => "paragraph",
                };
                out.push_str(&format!("\\{cmd}{{{}}}\n\n", inline_latex(&text)));
            }
            Block::Para(text) => {
                out.push_str(&inline_latex(&text));
                out.push_str("\n\n");
            }
            Block::List(ordered, items) => {
                let env = if ordered { "enumerate" } else { "itemize" };
                out.push_str(&format!("\\begin{{{env}}}\n"));
                for item in items {
                    let body = inline_latex(&item);
                    // A leading `[` would be read as `\item`'s optional label.
                    let guard = if body.starts_with('[') { "{}" } else { "" };
                    out.push_str(&format!("\\item {guard}{body}\n"));
                }
                out.push_str(&format!("\\end{{{env}}}\n\n"));
            }
            Block::Code(code) => out.push_str(&format!(
                "\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n\n",
                code.replace("\\end{verbatim}", "\\end{verbatim }")
            )),
            Block::Table(header, rows) => out.push_str(&latex_table(&header, &rows, nested)),
            Block::Quote(inner) => {
                out.push_str(&format!("\\begin{{quote}}\n{}\n\\end{{quote}}\n\n", latex_blocks(&inner, true)));
            }
        }
    }
    out.trim_end().to_string()
}

/// Render a recorded Markdown answer as LaTeX body text.
pub(crate) fn markdown_to_latex(md: &str) -> String {
    latex_blocks(md, false)
}

fn html_math(out: &mut String, tex: &str, display: bool) {
    out.push_str(if display { "<span class=\"math display\">" } else { "<span class=\"math\">" });
    out.push_str(&html_escape(tex.trim()));
    out.push_str("</span>");
}

/// A recorded display formula, with any `$$`/`\[`/`$`/`\(` delimiters stripped.
pub(crate) fn html_display_math(latex: &str) -> String {
    let inner = [("$$", "$$"), (r"\[", r"\]"), ("$", "$"), (r"\(", r"\)")]
        .into_iter()
        .find_map(|(open, close)| latex.strip_prefix(open)?.strip_suffix(close))
        .unwrap_or(latex);
    let mut out = String::new();
    html_math(&mut out, inner, true);
    out
}

fn html_cite(key: &str, loc: &str) -> String {
    let loc = if loc.is_empty() { String::new() } else { format!(", {}", html_escape(loc)) };
    format!("[<cite>{}</cite>{loc}]", html_escape(key))
}

const HTML_STYLE: Style = Style {
    esc: html_escape,
    bold: ["<strong>", "</strong>"],
    code: ["<code>", "</code>"],
    em: ["<em>", "</em>"],
    cite: html_cite,
};

fn inline_html(s: &str) -> String {
    let mut out = String::new();
    let mut bold = false;
    for span in scan(s).0 {
        match span {
            Span::Text(t) => render_text(t, &mut bold, &mut out, &HTML_STYLE),
            Span::Math { body, display } => html_math(&mut out, body, display),
            Span::Env(env) => html_math(&mut out, env, true),
        }
    }
    if bold {
        out.push_str("</strong>");
    }
    out
}

fn html_table(header: &[String], rows: &[Vec<String>]) -> String {
    let cells = |tag: &str, row: &[String]| -> String {
        row.iter().map(|c| format!("<{tag}>{}</{tag}>", inline_html(c))).collect()
    };
    let body: String = rows.iter().map(|r| format!("<tr>{}</tr>", cells("td", r))).collect();
    format!("<table><thead><tr>{}</tr></thead><tbody>{body}</tbody></table>\n", cells("th", header))
}

/// Render a recorded Markdown answer as HTML. Math stays as TeX inside `span.math`
/// elements, which the export's inlined KaTeX typesets on load.
pub(crate) fn markdown_to_html(md: &str) -> String {
    let mut out = String::new();
    for block in parse_blocks(md) {
        match block {
            Block::Heading(level, text) => out.push_str(&format!("<h{level}>{}</h{level}>\n", inline_html(&text))),
            Block::Para(text) => out.push_str(&format!("<p>{}</p>\n", inline_html(&text))),
            Block::List(ordered, items) => {
                let tag = if ordered { "ol" } else { "ul" };
                out.push_str(&format!("<{tag}>"));
                for item in items {
                    out.push_str(&format!("<li>{}</li>", inline_html(&item)));
                }
                out.push_str(&format!("</{tag}>\n"));
            }
            Block::Code(code) => out.push_str(&format!("<pre><code>{}</code></pre>\n", html_escape(&code))),
            Block::Table(header, rows) => out.push_str(&html_table(&header, &rows)),
            Block::Quote(inner) => out.push_str(&format!("<blockquote>{}</blockquote>\n", markdown_to_html(&inner))),
        }
    }
    out
}

#[cfg(test)]
#[path = "answer_markdown_tests.rs"]
mod tests;
