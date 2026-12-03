//! Sweep-2 regressions for session export and `writeup`: no empty write-up `.bib` sidecar (E1),
//! chat proof-entry labels as the desktop Proof DAG shows them (E2), pdflatex Unicode
//! declarations in the write-up TeX (E3), and no empty `references.bib` in a chat zip (E6).

#[allow(dead_code)]
mod common_writeup_solve;

use common_writeup_solve::{append_check, append_done, append_expr, append_setup, append_step};
use export::writeup::{ProseBasis, Writeup, WriteupBlock, WriteupMode, WriteupOptions, WriteupSection};
use export::writeup_tex::render_writeup_tex;
use export::{export_session_bytes, writeup_session_to_path, ExportFormat, WriteupFormat};
use ledger::Ledger;
use research_tools::solve_model::{
    compute_claim_sha256, Claim, ClaimForm, ClaimRelation, HandleRef, SolveDoneStatus, StepEntryType, StepOrigin,
};
use research_tools::solve_status::Tier;
use serde_json::json;
use std::io::Cursor;
use std::path::Path;
use tempfile::TempDir;

fn seed_verified_solve(data_dir: &Path, sid: &str) {
    let ledger = Ledger::open(data_dir).unwrap();
    let math_sha = append_setup(&ledger, sid, "Expand (x + 1)^2.", "Square identity");
    let lhs = "Pow(Add(Symbol('x'), Integer(1)), Integer(2))";
    let rhs = "Add(Pow(Symbol('x'), Integer(2)), Mul(Integer(2), Symbol('x')), Integer(1))";
    let lhs_sha = append_expr(&ledger, sid, "lhs", 1, "(x + 1)^2", lhs, Some("e-1"), true);
    let rhs_sha = append_expr(&ledger, sid, "rhs", 1, "x^2 + 2x + 1", rhs, Some("e-1"), true);
    let claim = Claim {
        form: ClaimForm::Equation, lhs: HandleRef::new("lhs", 1).unwrap(),
        rhs: HandleRef::new("rhs", 1).unwrap(), relation: ClaimRelation::Eq,
        order: None, domain: None, how: None,
    };
    let csha = compute_claim_sha256(std::slice::from_ref(&claim), |h| {
        Some(if h.name == "lhs" { lhs_sha.as_str() } else { rhs_sha.as_str() })
    })
    .unwrap();
    append_step(&ledger, sid, "e-1", StepEntryType::FinalAnswer, StepOrigin::Solver, "Square expands.", "", &[], &[claim], Some(&csha), None, None);
    append_check(&ledger, sid, "chk-1", &csha, &math_sha, "identity_symbolic", "pass", json!({ "residual": "0" }));
    append_done(&ledger, sid, "e-1", Tier::Verified, Tier::Verified, SolveDoneStatus::Finished);
}

#[test]
fn e1_tex_writeup_without_citations_writes_no_empty_sidecar_bib() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    seed_verified_solve(&data_dir, "s-e1");
    let out = tmp.path().join("out").join("z.tex");
    let opts = WriteupOptions { include_inline_badges: true, bib_stem: String::new() };
    let tex = writeup_session_to_path(&data_dir, "s-e1", WriteupFormat::Tex, &opts, &out).unwrap();
    let tex = String::from_utf8(tex).unwrap();
    assert!(out.is_file());
    assert!(!tex.contains(r"\bibliography{"), "{tex}");
    assert!(!out.with_extension("bib").exists(), "a write-up citing nothing must not leave a 0-byte z.bib");
}

/// Chat session in the shape of the sweep's `s-d7db02ad5ff7db3c`: three unreviewed entries and
/// a final one accepted by a full review.
fn seed_chat_session(data_dir: &Path, sid: &str) {
    let ledger = Ledger::open(data_dir).unwrap();
    let entry = |id: &str, ty: &str, deps: &[&str]| {
        json!({"entry_id": id, "entry_type": ty, "summary": format!("{id} summary"), "details": "", "depends_on": deps})
    };
    let events = [
        ("session.start", json!({"prompt": "Ground-state energy of the infinite well?"})),
        ("proof.entry", entry("e-1", "assumption", &[])),
        ("proof.entry", entry("e-2", "derivation", &["e-1"])),
        ("proof.entry", entry("e-3", "result", &["e-2"])),
        ("proof.entry", entry("e-4", "final_answer", &["e-1", "e-2", "e-3"])),
        ("proof.verification_attempt", json!({"kind": "full", "phase": "started", "target_entry_id": "e-4"})),
        ("proof.verification", json!({"kind": "full", "target_entry_id": "e-4", "verdict": "accepted", "issues": [], "counterexample": null, "summary": "ok"})),
        ("session.end", json!({"outcome": "completed"})),
    ];
    for (kind, payload) in events {
        ledger.append_with_hash(sid, kind, 1, &payload).unwrap();
    }
}

#[test]
fn e2_chat_export_labels_entries_like_the_desktop_proof_dag() {
    let tmp = TempDir::new().unwrap();
    seed_chat_session(tmp.path(), "s-e2");
    let tex = String::from_utf8(export_session_bytes(tmp.path(), "s-e2", ExportFormat::Tex).unwrap().1).unwrap();
    assert!(tex.contains(r"\begin{assumption}[{e-1 [Not reviewed] (seq"), "{tex}");
    assert!(tex.contains(r"\begin{lemma}[{e-2 [Not reviewed] (seq"), "{tex}");
    assert!(tex.contains(r"\begin{proposition}[{e-4 [Full review $\cdot$ accepted] (seq"), "{tex}");
    assert!(!tex.contains("[pending]") && !tex.contains("[accepted]"), "{tex}");

    let html = String::from_utf8(export_session_bytes(tmp.path(), "s-e2", ExportFormat::Html).unwrap().1).unwrap();
    assert!(html.contains("<span class=\"status\">Not reviewed</span>"), "{html}");
    assert!(html.contains("<article class=\"step status-accepted\">"), "accepted keeps its green style");
    assert!(html.contains("<span class=\"status\">Full review · accepted</span>"));
    assert!(!html.contains("<span class=\"status\">pending</span>"));
}

#[test]
fn e6_chat_zip_without_citations_has_no_empty_references_bib() {
    let tmp = TempDir::new().unwrap();
    seed_chat_session(tmp.path(), "s-e6");
    let zip_bytes = export_session_bytes(tmp.path(), "s-e6", ExportFormat::Zip).unwrap().1;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    let names: Vec<String> = (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned()).collect();
    assert!(names.iter().any(|n| n.ends_with("report.tex")), "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with("references.bib")), "{names:?}");
    let reproduce = names.iter().find(|n| n.ends_with("REPRODUCE.md")).unwrap().clone();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut archive.by_name(&reproduce).unwrap(), &mut text).unwrap();
    assert!(!text.contains("references.bib"), "{text}");
}

#[test]
fn e3_writeup_tex_declares_unicode_beyond_latin1() {
    // Characters from the sweep's s-974f4bc50a7529dc, s-066f4f2ef8c45b74 and s-e821a2d46f78d294.
    let prose = "pi^2/6 ≈ 1.6449; −∫ ℓ₂ ₃ √ Δ π Γ → 10⁰; café";
    let doc = Writeup {
        mode: WriteupMode::Explore,
        title: "Unicode write-up".into(),
        status_line: "Done".into(),
        final_effective_tier: None,
        coverage_paragraph: None,
        prose_edited_by_model: false,
        sections: vec![WriteupSection {
            title: "Idea".into(),
            label: None,
            blocks: vec![WriteupBlock::Prose { text: prose.into(), basis: ProseBasis::User }],
        }],
        bibliography: Vec::new(),
        check_table: Vec::new(),
    };
    let tex = render_writeup_tex(&doc, &WriteupOptions { include_inline_badges: true, bib_stem: String::new() }).unwrap();
    let preamble = tex.split(r"\begin{document}").next().unwrap();
    assert!(preamble.contains(r"\usepackage[T1]{fontenc}"), "{preamble}");
    for ch in prose.chars().filter(|c| (*c as u32) > 0xFF) {
        let decl = format!(r"\DeclareUnicodeCharacter{{{:04X}}}{{", ch as u32);
        assert!(preamble.contains(&decl), "missing declaration for {ch:?} in:\n{preamble}");
    }
    assert!(!preamble.contains("<U+"), "{preamble}");
    assert!(!preamble.contains("{00E9}"), "é is native to utf8 + T1: {preamble}");
}
