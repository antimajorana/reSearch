//! v0.3.1 audit regressions for session export (N1, N2, N4, N5, N6, N7): Solve step status from
//! the badge fold, pdflatex-safe Unicode, Explore/Investigate statement and body, self-contained
//! KaTeX fonts, and BibTeX sidecars without bare URL lines.

mod common_writeup_idea;
#[allow(dead_code)]
mod common_writeup_solve;
#[allow(dead_code)]
mod writeup_paper_support;

use common_writeup_solve::{append_check, append_done, append_expr, append_setup, append_step};
use export::{compute_branch_diff, export_session_bytes, export_session_to_path, ExportFormat};
use ledger::Ledger;
use research_tools::solve_model::{
    compute_claim_sha256, Claim, ClaimForm, ClaimRelation, HandleRef, SolveDoneStatus,
    StepEntryType, StepOrigin,
};
use research_tools::solve_status::Tier;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Text recorded by the Claude Basel session of the sweep (`s-f7f5b187d3786366`).
const CLAUDE_DETAILS: &str = "Euler's product sin(πx)/(πx)=∏(1-x²/n²); comparing x² coefficients gives Σ1/n² = π²/6. SymPy doit() gives pi**2/6; numeric 1.644934066848 matches.";
const CLAUDE_ANSWER: &str = "The sum of 1/n² from n = 1 to ∞ is π²/6, which is about 1.6449340668.\n\n- **Derivation:** Euler's product sin(πx)/(πx) = ∏(1 − x²/n²) gives this result when you compare the x² coefficients on both sides.";

fn export_text(data_dir: &Path, sid: &str, format: ExportFormat) -> String {
    String::from_utf8(export_session_bytes(data_dir, sid, format).unwrap().1).unwrap()
}

fn seed_verified_solve(data_dir: &Path, sid: &str) {
    let ledger = Ledger::open(data_dir).unwrap();
    let math_sha = append_setup(&ledger, sid, "Expand (x + 1)^2.", "Square identity");
    let lhs = "Pow(Add(Symbol('x'), Integer(1)), Integer(2))";
    let rhs = "Add(Pow(Symbol('x'), Integer(2)), Mul(Integer(2), Symbol('x')), Integer(1))";
    let lhs_sha = append_expr(&ledger, sid, "lhs", 1, "(x + 1)^2", lhs, Some("e-3"), true);
    let rhs_sha = append_expr(&ledger, sid, "rhs", 1, "x^2 + 2x + 1", rhs, Some("e-3"), true);
    let claim = Claim {
        form: ClaimForm::Equation, lhs: HandleRef::new("lhs", 1).unwrap(),
        rhs: HandleRef::new("rhs", 1).unwrap(), relation: ClaimRelation::Eq,
        order: None, domain: None, how: None,
    };
    let csha = compute_claim_sha256(std::slice::from_ref(&claim), |h| {
        Some(if h.name == "lhs" { lhs_sha.as_str() } else { rhs_sha.as_str() })
    })
    .unwrap();
    append_step(&ledger, sid, "e-3", StepEntryType::FinalAnswer, StepOrigin::Solver, "Square expands.", "", &[], &[claim], Some(&csha), None, None);
    append_check(&ledger, sid, "chk-1", &csha, &math_sha, "identity_symbolic", "pass", json!({ "residual": "0" }));
    append_done(&ledger, sid, "e-3", Tier::Verified, Tier::Verified, SolveDoneStatus::Finished);
}

#[test]
fn n1_verified_solve_final_entry_is_labelled_verified_in_tex_html_and_diff() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    seed_verified_solve(&data_dir, "s-n1");

    let tex = export_text(&data_dir, "s-n1", ExportFormat::Tex);
    assert!(tex.contains("e-3 [Verified] (seq"), "{tex}");
    assert!(!tex.contains("[pending]"), "{tex}");
    let html = export_text(&data_dir, "s-n1", ExportFormat::Html);
    assert!(html.contains("<article class=\"step status-verified\">"), "missing verified step class");
    assert!(html.contains("<span class=\"status\">Verified</span>"));

    let ledger = Ledger::open_existing(&data_dir).unwrap();
    let report = compute_branch_diff(&ledger, "s-n1", "s-n1").unwrap();
    assert_eq!(report.base_entries[0]["status"], "Verified", "{:?}", report.base_entries);
}

/// Characters pdflatex typesets natively with `inputenc` utf8 + T1, independently of the code.
fn native(ch: char) -> bool {
    ch.is_ascii() || (matches!(ch, 'À'..='ÿ') && !matches!(ch, '×' | '÷')) || "–—‘’“”…".contains(ch)
}

/// A Claude-style session whose text and verbatim entry carry the sweep's Unicode and whose
/// recorded tool result carries one URL-only and one URL-prefixed `bibtex` value.
fn seed_claude_session(data_dir: &Path, sid: &str) {
    let ledger = Ledger::open(data_dir).unwrap();
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "prompt": "Compute the sum of 1/n^2.", "model": "sonnet", "policy_version": "v0.5" })).unwrap();
    ledger.append_with_hash(sid, "proof.entry", 1, &json!({
        "entry_id": "e-2", "entry_type": "symbolic_computation",
        "summary": "Σ_{n≥1} 1/n² = π²/6", "details": CLAUDE_DETAILS, "depends_on": [],
    })).unwrap();
    let bib_json = json!({ "papers": [
        { "bibtex": "https://inspirehep.net/api/literature/1866356?format=bibtex" },
        { "bibtex": "https://example.org/source?format=bibtex\n@article{ryu2006,\n  title = {Holographic},\n  year = {2006}\n}" },
    ]});
    ledger.append_with_hash(sid, "tool.result", 1, &json!({ "call_id": "c-1", "ok": true, "result": { "inline": bib_json.to_string() } })).unwrap();
    ledger.append_with_hash(sid, "model.text", 1, &json!({ "text": CLAUDE_ANSWER })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({ "outcome": "completed" })).unwrap();
}

#[test]
fn n2_tex_declares_every_unicode_character_pdflatex_cannot_typeset() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    seed_claude_session(&data_dir, "s-n2");
    let out = tmp.path().join("out").join("report.tex");
    let tex = String::from_utf8(export_session_to_path(&data_dir, "s-n2", ExportFormat::Tex, &out).unwrap()).unwrap();
    assert!(tex.contains("\\begin{verbatim}\nEuler's product sin(πx)"), "fixture must reach verbatim: {tex}");
    let needed: BTreeSet<char> = tex.chars().filter(|c| !native(*c)).collect();
    assert!(needed.contains(&'π') && needed.contains(&'−') && needed.contains(&'²'));
    for ch in needed {
        let decl = format!("\\DeclareUnicodeCharacter{{{:04X}}}{{", ch as u32);
        assert!(tex.contains(&decl), "U+{:04X} ({ch}) has no declaration:\n{tex}", ch as u32);
    }
    let preamble = &tex[..tex.find("\\begin{document}").unwrap()];
    assert!(preamble.contains("\\DeclareUnicodeCharacter{03C0}{\\ensuremath{\\pi}}"));
}

#[test]
fn n7_tex_sidecar_bib_has_no_bare_url_lines() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    seed_claude_session(&data_dir, "s-n7");
    let out = tmp.path().join("out").join("report.tex");
    export_session_to_path(&data_dir, "s-n7", ExportFormat::Tex, &out).unwrap();
    let bib = fs::read_to_string(out.with_extension("bib")).unwrap();
    assert!(bib.contains("@article{ryu2006,"), "{bib}");
    for line in bib.lines() {
        assert!(!line.starts_with("http"), "bare URL line in .bib: {line}\n{bib}");
    }
    assert!(!bib.contains("1866356"), "URL-only chunk must be dropped: {bib}");
}

#[test]
fn n6_html_embeds_katex_fonts_instead_of_relative_urls() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    seed_verified_solve(&data_dir, "s-n6");
    let html = export_text(&data_dir, "s-n6", ExportFormat::Html);
    assert!(!html.contains("url(fonts/"), "KaTeX CSS still points at unshipped fonts/");
    assert!(html.contains("font-family:KaTeX_Main;font-style:normal;font-weight:400;src:url(data:font/woff2;base64,"));
    assert!(html.contains("font-family:KaTeX_Math;font-style:italic;font-weight:400;src:url(data:font/woff2;base64,"));
    assert!(html.len() < 700_000, "HTML grew to {} bytes", html.len());
}

#[test]
fn n4_explore_export_reads_model_policy_statement_and_writeup_body() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let sid = "s-n4";
    let ledger = Ledger::open(&data_dir).unwrap();
    let idea = "Holographic mutual information of two disjoint intervals in AdS3/CFT2.";
    common_writeup_idea::append_explore_start_and_brief(
        &ledger, sid, "standard", idea, "Mutual information and its phase transition.",
        &[("sc-1", "Compute the two competing geodesic configurations.", "mutual information")], None,
    );
    ledger.append_with_hash(sid, "idea.exchange", 1, &json!({ "exchange": "sharpen", "model": "gpt-test", "ok": true })).unwrap();
    ledger.append_with_hash(sid, "policy.decision", 1, &json!({ "call_id": "c", "decision": "ask", "policy_version": "v0.4-research" })).unwrap();

    let tex = export_text(&data_dir, sid, ExportFormat::Tex);
    assert!(tex.contains("(Model: gpt-test)"), "{tex}");
    assert!(tex.contains("Policy: v0.4-research"), "{tex}");
    assert!(!tex.contains("(no prompt recorded)"), "{tex}");
    assert!(tex.contains("Holographic mutual information of two disjoint intervals"), "{tex}");
    assert!(tex.contains("\\section{Session Write-up}"), "{tex}");
    assert!(tex.contains("Compute the two competing geodesic configurations"), "{tex}");
    let html = export_text(&data_dir, sid, ExportFormat::Html);
    assert!(html.contains("<h2>Session Write-up</h2>") && html.contains("gpt-test"));
}

#[test]
fn n5_investigate_export_uses_paper_title_and_writeup_body_not_task_prompt() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let sid = "s-n5";
    let seeded = writeup_paper_support::seed_tex_session(&data_dir, &writeup_paper_support::TexSeedConfig {
        session_id: sid, ledger_licence: None, use_us_spelling: false, library_licence: None, user_citekey: None,
    });
    let ledger = Ledger::open_existing(&data_dir).unwrap();
    ledger.append_with_hash(sid, "session.start", 1, &json!({
        "prompt": "Orient this paper: identify its main results, write one-sentence gists.",
        "model": "gpt-test", "policy_version": "v0.4-research",
    })).unwrap();
    ledger.append_with_hash(sid, "session.abort", 1, &json!({ "reason": "done" })).unwrap();
    let title = export::writeup_paper::build_writeup(&data_dir, &seeded.session_id).unwrap().title;

    let tex = export_text(&data_dir, sid, ExportFormat::Tex);
    let after = &tex[tex.find("Problem Statement}").unwrap() + 18..];
    let statement = &after[..after.find("section").unwrap_or(after.len())];
    assert!(!statement.contains("Orient this paper"), "{tex}");
    assert!(statement.contains(title.split_whitespace().next().unwrap()), "title `{title}` missing:\n{tex}");
    assert!(tex.contains("\\section{Session Write-up}"), "{tex}");
    assert!(tex.contains("Outline"), "write-up body missing:\n{tex}");
}

#[test]
fn n4_explore_chat_question_survives_in_recorded_answer() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let sid = "s-n4-chat";
    let ledger = Ledger::open(&data_dir).unwrap();
    common_writeup_idea::append_explore_start_and_brief(
        &ledger, sid, "standard", "Holographic mutual information in AdS3/CFT2.", "Phase transition.",
        &[("sc-1", "Compute the two geodesic configurations.", "mutual information")], None,
    );
    let question = "Where does the mutual information phase transition happen?";
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "prompt": question, "model": "gpt-test" })).unwrap();
    ledger.append_with_hash(sid, "model.text", 1, &json!({ "text": "At cross-ratio one half." })).unwrap();
    ledger.append_with_hash(sid, "session.end", 1, &json!({ "outcome": "completed" })).unwrap();

    let tex = export_text(&data_dir, sid, ExportFormat::Tex);
    assert!(tex.contains(&format!(r"\paragraph{{Question}} {question}")), "{tex}");
    assert!(tex.contains("At cross-ratio one half."), "{tex}");
    let html = export_text(&data_dir, sid, ExportFormat::Html);
    assert!(html.contains(&format!("<p><strong>{question}</strong></p>")), "{html}");
}
