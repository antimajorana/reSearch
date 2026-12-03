use super::*;

#[test]
fn scan_keeps_math_spans_and_honours_escapes() {
    let (spans, unclosed) = scan(r"Cost \$5, so $x^2$ and $$\int_0^1 x\,dx$$ end");
    assert!(!unclosed);
    assert_eq!(
        spans,
        vec![
            Span::Text(r"Cost \$5, so "),
            Span::Math { body: "x^2", display: false },
            Span::Text(" and "),
            Span::Math { body: r"\int_0^1 x\,dx", display: true },
            Span::Text(" end"),
        ]
    );
    // A lone dollar amount is prose, not math.
    assert_eq!(scan("costs $5 and $ 6").0, vec![Span::Text("costs $5 and $ 6")]);
    assert!(scan("$$\\int").1, "an unclosed display opener must be reported");
    assert!(!scan(r"a \\[2pt] b").1, "a TeX line break is not a display opener");
}

#[test]
fn latex_answer_converts_markdown_and_keeps_math_verbatim() {
    let md = "### Result\n\n$$\\int_0^1 x^2\\,dx = \\frac13$$\n\n**Answer:** the value is $\\pi^2/6$ with 100% & more_x.\n\n- first\n- second $a_1$\n\n1. one\n2. two";
    let tex = markdown_to_latex(md);
    assert!(tex.contains(r"\subsubsection*{Result}"), "{tex}");
    assert!(tex.contains("\\[\n\\int_0^1 x^2\\,dx = \\frac13\n\\]"), "{tex}");
    assert!(tex.contains(r"\textbf{Answer:}"), "{tex}");
    assert!(tex.contains(r"$\pi^2/6$"), "{tex}");
    assert!(tex.contains(r"100\% \& more\_x."), "{tex}");
    assert!(tex.contains("\\begin{itemize}\n\\item first\n\\item second $a_1$\n\\end{itemize}"), "{tex}");
    assert!(tex.contains("\\begin{enumerate}\n\\item one\n\\item two\n\\end{enumerate}"), "{tex}");
    for bad in [r"\#\#\#", r"\$\$", r"\textbackslash{}int", r"\textbackslash{}frac"] {
        assert!(!tex.contains(bad), "`{bad}` leaked into {tex}");
    }
}

#[test]
fn latex_answer_keeps_multiline_display_and_environments() {
    let md = "Then\n$$\nE = mc^2\n$$\nand\n\\begin{align}\na &= b \\\\\nc &= d\n\\end{align}\n```\nx = $y$ # code\n```";
    let tex = markdown_to_latex(md);
    assert!(tex.contains("\\[\nE = mc^2\n\\]"), "{tex}");
    assert!(tex.contains("\\begin{align}\na &= b \\\\\nc &= d\n\\end{align}"), "{tex}");
    assert!(tex.contains("\\begin{verbatim}\nx = $y$ # code\n\\end{verbatim}"), "{tex}");
}

#[test]
fn html_answer_renders_markdown_and_marks_math() {
    let md = "### Result\n\n$$\\int_0^1 x^2\\,dx < 1$$\n\n**Bold** <b>raw</b> and `code`";
    let html = markdown_to_html(md);
    assert!(html.contains("<h3>Result</h3>"), "{html}");
    assert!(html.contains(r#"<span class="math display">\int_0^1 x^2\,dx &lt; 1</span>"#), "{html}");
    assert!(html.contains("<strong>Bold</strong> &lt;b&gt;raw&lt;/b&gt; and <code>code</code>"), "{html}");
    assert_eq!(html_display_math("$$x$$"), r#"<span class="math display">x</span>"#);
    assert_eq!(html_display_math(r"\[y\]"), r#"<span class="math display">y</span>"#);
}

/// Write-up Markdown shapes from the sweep's Investigate export `s-ef1ed6616bb0d2d7` (E4).
const SWEEP_WRITEUP_MD: &str = r#"Gist: The authors propose an area law. *(model)*

> "In this setup we propose the following `area law'"
>
> -- [@ryu2006_099bd9, lines 258-259]

## How each statement was checked

| Step / Claim | How checked | Rests on |
|---|---|---|
| outline | Found by code | paper-hep-th-0603001v2 (skeleton by code (tex-1, full)) |
| n-s6ylnjqyu2-gist | Model statement (model) | a \| b with $x_1$ |

## References

- [@ryu2006_099bd9] Shinsei Ryu, Tadashi Takayanagi (2006). Holographic Derivation. *Phys.Rev.Lett.96:181602,2006*. `arxiv:hep-th/0603001`
"#;

#[test]
fn latex_converts_writeup_tables_quotes_emphasis_and_citations() {
    let tex = markdown_to_latex(SWEEP_WRITEUP_MD);
    assert!(tex.contains(r"The authors propose an area law. \emph{(model)}"), "{tex}");
    assert!(tex.contains("\\begin{quote}\n\"In this setup we propose the following `area law'\"\n\n-- \\cite[lines 258-259]{ryu2006_099bd9}\n\\end{quote}"), "{tex}");
    assert!(tex.contains(r"\begin{longtable}{p{0.29\linewidth}p{0.29\linewidth}p{0.29\linewidth}}"), "{tex}");
    assert!(tex.contains(r"\textbf{Step / Claim} & \textbf{How checked} & \textbf{Rests on} \\"), "{tex}");
    assert!(tex.contains(r"n-s6ylnjqyu2-gist & Model statement (model) & a | b with $x_1$ \\"), "{tex}");
    assert!(tex.contains(r"\item \cite{ryu2006_099bd9} Shinsei Ryu"), "{tex}");
    assert!(tex.contains(r"\emph{Phys.Rev.Lett.96:181602,2006}"), "{tex}");
    for raw in ["| Step", "|---|", "> \"", "> --", "*(model)*", "[@ryu", "*Phys"] {
        assert!(!tex.contains(raw), "raw Markdown `{raw}` leaked into:\n{tex}");
    }
}

#[test]
fn html_converts_writeup_tables_quotes_emphasis_and_citations() {
    let html = markdown_to_html(SWEEP_WRITEUP_MD);
    assert!(html.contains("<p>Gist: The authors propose an area law. <em>(model)</em></p>"), "{html}");
    assert!(html.contains("<blockquote><p>&quot;In this setup") || html.contains("<blockquote><p>\"In this setup"), "{html}");
    assert!(html.contains("<p>-- [<cite>ryu2006_099bd9</cite>, lines 258-259]</p>\n</blockquote>"), "{html}");
    assert!(html.contains("<table><thead><tr><th>Step / Claim</th><th>How checked</th><th>Rests on</th></tr></thead><tbody>"), "{html}");
    assert!(html.contains(r#"<td>a | b with <span class="math">x_1</span></td>"#), "{html}");
    assert!(html.contains("<li>[<cite>ryu2006_099bd9</cite>] Shinsei Ryu"), "{html}");
    for raw in ["| Step", "|---|", "&gt; ", "*(model)*", "[@ryu"] {
        assert!(!html.contains(raw), "raw Markdown `{raw}` leaked into:\n{html}");
    }
}

#[test]
fn emphasis_needs_a_closing_star_and_lone_stars_stay_literal() {
    assert_eq!(markdown_to_html("a * b and 2*3"), "<p>a * b and 2*3</p>\n");
    assert_eq!(markdown_to_latex("**bold** and *it*"), r"\textbf{bold} and \emph{it}");
    // A `[` opening a list item must not become `\item`'s optional label.
    assert_eq!(markdown_to_latex("- [0 results] x"), "\\begin{itemize}\n\\item {}[0 results] x\n\\end{itemize}");
}
