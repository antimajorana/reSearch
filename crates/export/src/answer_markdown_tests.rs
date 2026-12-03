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
