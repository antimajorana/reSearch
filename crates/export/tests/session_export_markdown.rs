//! F10: session TeX/HTML export renders the recorded Markdown answer (math kept verbatim),
//! uses the Solve setup statement and the recorded model, and writes no empty `.bib`.

use export::{export_session_bytes, export_session_to_path, ExportFormat};
use ledger::Ledger;
use serde_json::json;
use tempfile::TempDir;

const SID: &str = "s-md-export";

fn seed_solve_session(dir: &std::path::Path) {
    let ledger = Ledger::open_readwrite(dir).unwrap();
    let events = [
        ("solve.setup", json!({"statement": "Compute I", "roles": {"solver": {"provider": "antigravity", "model": "m-1"}}})),
        ("session.start", json!({"prompt": "Continue Solve derivation.", "model_requested": "m-1"})),
        ("model.text", json!({"text": "### Result\n\n$$\\int_0^1 x^2\\,dx = \\frac13$$"})),
        ("session.end", json!({"outcome": "completed"})),
    ];
    for (kind, payload) in events {
        ledger.append_with_hash(SID, kind, 1, &payload).unwrap();
    }
}

#[test]
fn tex_export_renders_markdown_answer_with_solve_statement_and_model() {
    let tmp = TempDir::new().unwrap();
    seed_solve_session(tmp.path());
    let out = tmp.path().join("out").join("r.tex");
    let tex = String::from_utf8(export_session_to_path(tmp.path(), SID, ExportFormat::Tex, &out).unwrap()).unwrap();

    assert!(tex.contains("\\section{Problem Statement}\nCompute I"), "{tex}");
    assert!(tex.contains("Model: m-1"), "{tex}");
    assert!(tex.contains(r"\int_0^1 x^2\,dx = \frac13"), "{tex}");
    assert!(tex.contains(r"\subsubsection*{Result}"), "{tex}");
    for bad in [r"\textbackslash{}int", r"\$\$", r"\#\#\#", "Continue Solve derivation"] {
        assert!(!tex.contains(bad), "`{bad}` must not appear in {tex}");
    }
    assert!(!out.with_extension("bib").exists(), "no empty sidecar .bib without entries");
}

#[test]
fn html_export_renders_markdown_and_ships_offline_math_renderer() {
    let tmp = TempDir::new().unwrap();
    seed_solve_session(tmp.path());
    let (_, bytes) = export_session_bytes(tmp.path(), SID, ExportFormat::Html).unwrap();
    let html = String::from_utf8(bytes).unwrap();

    assert!(html.contains("<h3>Result</h3>"), "answer heading must be rendered");
    assert!(html.contains(r#"<span class="math display">\int_0^1 x^2\,dx = \frac13</span>"#));
    assert!(html.contains("katex.render("), "math must be typeset by the inlined KaTeX");
    assert!(html.contains("<p>Compute I</p>") && html.contains("m-1"));
    assert!(!html.contains("Continue Solve derivation"));
    assert!(!html.contains("https://cdn") && !html.contains("<script src="), "export must stay offline");
}
