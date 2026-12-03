//! LaTeX document rendering and Unicode escaping helpers extracted from `latex.rs`.

use crate::answer_markdown::markdown_to_latex;
use crate::latex::{recorded_reviews, SessionExportData};

pub(crate) fn escape_latex_unicode(input: &str, math_mode: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if let Some(cmd) = unicode_math_macro(ch) {
            if math_mode {
                out.push_str(cmd);
                out.push(' ');
            } else {
                out.push('$');
                out.push_str(cmd);
                out.push('$');
            }
            continue;
        }
        if !math_mode {
            match ch {
                '\\' => out.push_str(r"\textbackslash{}"),
                '&' => out.push_str(r"\&"),
                '%' => out.push_str(r"\%"),
                '$' => out.push_str(r"\$"),
                '#' => out.push_str(r"\#"),
                '_' => out.push_str(r"\_"),
                '{' => out.push_str(r"\{"),
                '}' => out.push_str(r"\}"),
                '~' => out.push_str(r"\textasciitilde{}"),
                '^' => out.push_str(r"\textasciicircum{}"),
                _ => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn unicode_math_macro(ch: char) -> Option<&'static str> {
    Some(match ch {
        'α' => r"\alpha",
        'β' => r"\beta",
        'γ' => r"\gamma",
        'δ' => r"\delta",
        'ε' | 'ϵ' => r"\epsilon",
        'ζ' => r"\zeta",
        'η' => r"\eta",
        'θ' => r"\theta",
        'ι' => r"\iota",
        'κ' => r"\kappa",
        'λ' => r"\lambda",
        'μ' => r"\mu",
        'ν' => r"\nu",
        'ξ' => r"\xi",
        'π' => r"\pi",
        'ρ' => r"\rho",
        'σ' => r"\sigma",
        'τ' => r"\tau",
        'φ' | 'ϕ' => r"\phi",
        'χ' => r"\chi",
        'ψ' => r"\psi",
        'ω' => r"\omega",
        'Γ' => r"\Gamma",
        'Δ' => r"\Delta",
        'Θ' => r"\Theta",
        'Λ' => r"\Lambda",
        'Σ' => r"\Sigma",
        'Φ' => r"\Phi",
        'Ψ' => r"\Psi",
        'Ω' => r"\Omega",
        'ℏ' => r"\hbar",
        '⊗' => r"\otimes",
        '⊕' => r"\oplus",
        '±' => r"\pm",
        '∓' => r"\mp",
        '×' => r"\times",
        '·' => r"\cdot",
        '≤' => r"\le",
        '≥' => r"\ge",
        '≠' => r"\neq",
        '≈' => r"\approx",
        '≡' => r"\equiv",
        '∞' => r"\infty",
        '∂' => r"\partial",
        '∇' => r"\nabla",
        '∑' => r"\sum",
        '∏' => r"\prod",
        '∫' => r"\int",
        '√' => r"\sqrt{}",
        '→' => r"\to",
        '⇒' => r"\Rightarrow",
        '⇔' => r"\Leftrightarrow",
        '∈' => r"\in",
        '∉' => r"\notin",
        '∀' => r"\forall",
        '∃' => r"\exists",
        '†' => r"\dagger",
        _ => return None,
    })
}

fn write_display_math(out: &mut String, latex: &str) {
    let environment = latex
        .strip_prefix(r"\begin")
        .and_then(|rest| rest.trim_start().strip_prefix('{'))
        .and_then(|rest| rest.split_once('}'))
        .map(|(name, _)| name.trim_end_matches('*'));
    if latex.starts_with(r"\[")
        || matches!(
            environment,
            Some("align" | "alignat" | "displaymath" | "eqnarray" | "equation" | "flalign" | "gather" | "multline" | "subequations")
        )
    {
        out.push_str(&escape_latex_unicode(latex, true));
        out.push('\n');
        return;
    }

    let inner = [("$$", "$$"), ("$", "$"), (r"\(", r"\)")]
        .into_iter()
        .find_map(|(open, close)| latex.strip_prefix(open)?.strip_suffix(close))
        .unwrap_or(latex)
        .trim();
    out.push_str("\\[\n");
    out.push_str(&escape_latex_unicode(inner, true));
    out.push_str("\n\\]\n");
}

pub(crate) fn render_latex_document(data: &SessionExportData, bib_stem: &str) -> String {
    let mut out = String::from(
        "\\documentclass[11pt]{article}\n\
         \\usepackage[utf8]{inputenc}\n\
         \\usepackage[T1]{fontenc}\n\
         \\usepackage{amsmath,amssymb,amsthm,longtable}\n\
         \\usepackage{hyperref}\n\n\
         \\newtheorem{assumption}{Assumption}\n\
         \\newtheorem{lemma}{Lemma}\n\
         \\newtheorem{proposition}{Proposition}\n\n",
    );
    out.push_str(&format!(
        "\\title{{re:Search Derivation Report: {}}}\n\
         \\author{{re:Search Verified Ledger (Model: {})}}\n\
         \\date{{Policy: {}, Chain Head: \\texttt{{{}}}}}\n\n\
         \\begin{{document}}\n\\maketitle\n\n\
         \\section{{Problem Statement}}\n{}\n\n",
        escape_latex_unicode(&data.session, false),
        escape_latex_unicode(&data.model, false),
        escape_latex_unicode(&data.policy_version, false),
        escape_latex_unicode(&data.head_hash, false),
        markdown_to_latex(&data.prompt),
    ));

    for (question, answer, unverified) in &data.answers {
        out.push_str("\\section*{Recorded Answer}\n");
        if !question.is_empty() && question != &data.prompt {
            out.push_str(&format!("\\paragraph{{Question}} {}\n\n", escape_latex_unicode(question, false)));
        }
        if *unverified { out.push_str("\\emph{The verifier reported unresolved issues.}\n\n"); }
        out.push_str(&markdown_to_latex(answer));
        out.push_str("\n\n");
    }
    if !data.summary.trim().is_empty() {
        out.push_str("\\section{Session Write-up}\n");
        out.push_str(&markdown_to_latex(&data.summary));
        out.push_str("\n\n");
    }
    for (heading, lines) in recorded_reviews(&data.events) {
        out.push_str(&format!("\\subsection*{{{}}}\n", escape_latex_unicode(&heading, false)));
        for line in lines { out.push_str(&format!("{}\n\n", escape_latex_unicode(&line, false))); }
    }
    if !data.entries.is_empty() {
        out.push_str("\\section{Derivation Steps}\n");
        let labels = crate::proof_labels::proof_status_labels(&data.events, &data.entries);
        for (e, label) in data.entries.iter().zip(&labels) {
            let env = match e.entry_type.as_str() {
                "assumption" => Some("assumption"),
                "derivation" => Some("lemma"),
                "result" | "final_answer" => Some("proposition"),
                _ => None,
            };
            let title = format!(
                "{} [{}]",
                escape_latex_unicode(&e.entry_id, false),
                escape_latex_unicode(label, false)
            );
            if let Some(env_name) = env {
                out.push_str(&format!("\\begin{{{env_name}}}[{{{title} (seq {})}}]\n", e.seq));
                out.push_str(&format!(
                    "\\textbf{{{}}}\\\\[4pt]\n{}\n",
                    escape_latex_unicode(&e.summary, false),
                    escape_latex_unicode(&e.details, false)
                ));
            } else {
                out.push_str(&format!(
                    "\\paragraph{{{} ({}, seq {})}}\n{}\n\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n\n",
                    escape_latex_unicode(&e.entry_id, false),
                    escape_latex_unicode(&e.entry_type, false),
                    e.seq,
                    escape_latex_unicode(&e.summary, false),
                    e.details.replace("\\end{verbatim}", "\\end{verbatim }")
                ));
            }
            if let Some(ltx) = e.latex.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                write_display_math(&mut out, ltx);
            }
            if !e.depends_on.is_empty() {
                let deps = e.depends_on.iter().map(|d| escape_latex_unicode(d, false)).collect::<Vec<_>>().join(", ");
                out.push_str(&format!("\\emph{{Depends on:}} {deps}\n"));
            }
            if let Some(env_name) = env {
                out.push_str(&format!("\\end{{{env_name}}}\n\n"));
            }
        }
    }

    if !data.sympy_calls.is_empty() {
        out.push_str("\\section{Recorded Symbolic Computations}\n");
        for c in &data.sympy_calls {
            out.push_str(&format!(
                "\\subsection*{{Step {} (\\texttt{{{}}})}}\n\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n",
                c.seq,
                escape_latex_unicode(&c.call_id, false),
                c.code.replace("\\end{verbatim}", "\\end{verbatim }")
            ));
            if !c.output.trim().is_empty() {
                out.push_str(&format!(
                    "\\paragraph{{Output}}\n\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n",
                    c.output.replace("\\end{verbatim}", "\\end{verbatim }")
                ));
            }
        }
    }

    if !data.bibtex.trim().is_empty() {
        out.push_str(&format!(
            "\\nocite{{*}}\n\\bibliographystyle{{unsrt}}\n\\bibliography{{{}}}\n",
            bib_stem
        ));
    }
    out.push_str("\\end{document}\n");
    // N2: declare every character pdflatex cannot typeset natively (text and verbatim alike).
    let declarations = crate::latex_unicode::unicode_declarations(&out);
    if !declarations.is_empty() {
        out = out.replacen("\\newtheorem{assumption}", &format!("{declarations}\n\\newtheorem{{assumption}}"), 1);
    }
    out
}
