//! Standalone HTML export with embedded CSS (F15). Recorded answers are rendered from
//! Markdown and every math span sits in a `span.math` element that the inlined, vendored
//! KaTeX typesets on load, so the file needs no network (F10). Without JavaScript the raw
//! TeX stays readable. The KaTeX fonts the page needs are embedded as `woff2` data URIs (N6).

use crate::answer_markdown::{html_display_math, markdown_to_html};
use crate::latex::{recorded_reviews, SessionExportData};

const KATEX_JS: &str = include_str!("../../desktop-server/vendor/katex/katex.min.js");
const KATEX_RENDER: &str = "document.querySelectorAll('.math').forEach(function(n){try{katex.render(n.textContent,n,{displayMode:n.classList.contains('display'),throwOnError:false});}catch(e){}});";

pub(crate) fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// CSS class suffix for a step status (`Numerically checked` -> `numerically-checked`). A
/// Solve `Broken: rests on failed e-2` label has the failed tier, so it shares `failed`.
fn status_class(status: &str) -> String {
    if status.starts_with("Broken") {
        return "failed".to_string();
    }
    let slug: String = status
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    slug.trim_matches('-').to_string()
}

pub(crate) fn render_html_document(data: &SessionExportData) -> String {
    let mut body = String::new();
    body.push_str(&format!(
        "<header class=\"meta\">\n\
         <h1>re:Search Session Report: <code>{}</code></h1>\n\
         <p><strong>Model:</strong> {} &middot; <strong>Policy:</strong> {} &middot; \
         <strong>Chain Head:</strong> <code>{}</code></p>\n\
         </header>\n\
         <section class=\"prompt\"><h2>Problem Statement</h2>{}</section>\n",
        html_escape(&data.session),
        html_escape(&data.model),
        html_escape(&data.policy_version),
        html_escape(&data.head_hash),
        markdown_to_html(&data.prompt),
    ));

    for (question, answer, unverified) in &data.answers {
        body.push_str("<section><h2>Recorded Answer</h2>");
        if !question.is_empty() && question != &data.prompt {
            body.push_str(&format!("<p><strong>{}</strong></p>", html_escape(question)));
        }
        if *unverified { body.push_str("<p>The verifier reported unresolved issues.</p>"); }
        body.push_str(&format!("{}</section>\n", markdown_to_html(answer)));
    }
    if !data.summary.trim().is_empty() {
        body.push_str(&format!(
            "<section class=\"summary\"><h2>Session Write-up</h2>{}</section>\n",
            markdown_to_html(&data.summary)
        ));
    }
    for (heading, lines) in recorded_reviews(&data.events) {
        body.push_str(&format!("<section><h2>{}</h2>", html_escape(&heading)));
        for line in lines { body.push_str(&format!("<p>{}</p>", html_escape(&line))); }
        body.push_str("</section>\n");
    }
    body.push_str("<section class=\"steps\"><h2>Proof Graph Steps</h2>\n");
    let labels = crate::proof_labels::proof_status_labels(&data.events, &data.entries);
    for (e, label) in data.entries.iter().zip(&labels) {
        let deps = if e.depends_on.is_empty() {
            "none".to_string()
        } else {
            html_escape(&e.depends_on.join(", "))
        };
        let latex_block = e
            .latex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|l| format!("<div class=\"math-block\">{}</div>", html_display_math(l)))
            .unwrap_or_default();
        body.push_str(&format!(
            "<article class=\"step status-{}\">\n\
             <div class=\"step-hdr\"><span class=\"step-id\">{}</span> \
             <span class=\"badge\">{}</span> <span class=\"status\">{}</span> \
             <span class=\"deps\">deps: {}</span></div>\n\
             <h3>{}</h3>\n<p>{}</p>\n{}\n</article>\n",
            status_class(&e.status),
            html_escape(&e.entry_id),
            html_escape(&e.entry_type),
            html_escape(label),
            deps,
            html_escape(&e.summary),
            html_escape(&e.details),
            latex_block,
        ));
    }
    body.push_str("</section>\n");

    if !data.sympy_calls.is_empty() {
        body.push_str("<section class=\"code\"><h2>Symbolic Computations</h2>\n");
        for c in &data.sympy_calls {
            body.push_str(&format!(
                "<h3>Step {} (<code>{}</code>)</h3><pre><code>{}</code></pre>\n",
                c.seq,
                html_escape(&c.call_id),
                html_escape(&c.code)
            ));
        }
        body.push_str("</section>\n");
    }

    let katex_css = crate::katex_fonts::self_contained_katex_css(&body);
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>re:Search Report - {}</title>\n\
         <style>\n\
         body{{font-family:system-ui,-apple-system,sans-serif;max-width:920px;margin:2rem auto;padding:0 1.25rem;line-height:1.6;color:#1f2328;background:#fff;}}\n\
         code,pre{{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;background:#f6f8fa;padding:.15em .35em;border-radius:4px;}}\n\
         pre{{padding:.85rem;overflow-x:auto;border:1px solid #d0d7de;}}\n\
         .meta{{border-bottom:2px solid #d0d7de;padding-bottom:.75rem;margin-bottom:1.5rem;}}\n\
         .step{{border:1px solid #d0d7de;border-left:4px solid #0969da;border-radius:6px;padding:.9rem 1rem;margin:.85rem 0;}}\n\
         .status-accepted,.status-verified{{border-left-color:#1a7f37;}}.status-failed{{border-left-color:#cf222e;}}.status-rejected{{border-left-color:#cf222e;}}.status-superseded{{opacity:.7;}}\n\
         .step-hdr{{font-size:.85rem;color:#57606a;display:flex;gap:.5rem;flex-wrap:wrap;}}\n\
         .badge,.status{{background:#eaeef2;padding:0 .45rem;border-radius:999px;font-weight:600;}}\n\
         .math-block{{margin:.6rem 0;padding:.5rem .75rem;background:#f8fafc;border-radius:4px;font-family:serif;}}\n\
         .math.display{{display:block;margin:.6rem 0;overflow-x:auto;}}\n\
         table{{border-collapse:collapse;margin:.8rem 0;font-size:.9rem;}}th,td{{border:1px solid #d0d7de;padding:.3rem .5rem;text-align:left;vertical-align:top;}}\n\
         blockquote{{margin:.8rem 0;padding:.1rem 1rem;border-left:4px solid #d0d7de;color:#424a53;}}\n\
         {katex_css}\n</style>\n</head>\n<body>\n{body}\
         <script>{KATEX_JS}</script>\n<script>{KATEX_RENDER}</script>\n</body>\n</html>\n",
        html_escape(&data.session)
    )
}

#[cfg(test)]
mod tests {
    use super::status_class;

    #[test]
    fn broken_label_shares_the_failed_style() {
        assert_eq!(status_class("Broken: rests on failed e-2, e-3"), "failed");
        assert_eq!(status_class("Numerically checked"), "numerically-checked");
        assert_eq!(status_class("Verified"), "verified");
    }
}
