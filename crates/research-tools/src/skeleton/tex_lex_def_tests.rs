//! Audit F9/F21: plain-TeX `\def` macros reach `skeleton.macros` so the renderer can expand them.

use super::try_parse_macro_cmd;
use crate::paper_key::PaperKey;
use crate::skeleton::model::MacroDef;
use crate::skeleton::{build_tex_skeleton, TexSkeletonInput};
use std::collections::BTreeMap;

fn parse_all(text: &str) -> Vec<MacroDef> {
    let mut macros = Vec::new();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find('\\') {
        let start = pos + rel + 1;
        let end = start + text[start..].bytes().take_while(u8::is_ascii_alphabetic).count();
        let cmd = &text[start..end];
        pos = match try_parse_macro_cmd(cmd, text, end, &mut macros) {
            Some((next, _)) => next.max(end),
            None => end.max(start),
        };
    }
    macros
}

fn mac(name: &str, arity: u8, body: &str) -> MacroDef {
    MacroDef { name: name.into(), arity, body: body.into() }
}

#[test]
fn def_with_space_before_body_and_parameters() {
    let got = parse_all("\\def\\f {\\frac}\n\\def\\half{{1\\over 2}}\n\\def\\frac#1#2{{#1\\over #2}}\n");
    assert_eq!(
        got,
        vec![mac("\\f", 0, "\\frac"), mac("\\half", 0, "{1\\over 2}"), mac("\\frac", 2, "{#1\\over #2}")]
    );
}

#[test]
fn gdef_redefines_and_delimited_def_is_skipped() {
    let got = parse_all("\\def\\a{x}\\gdef\\a{y}\\def\\dot#1.{#1}\\newcommand{\\b}{z}");
    assert_eq!(got, vec![mac("\\a", 0, "y"), mac("\\b", 0, "z")]);
}

#[test]
fn skeleton_collects_def_macros_from_the_preamble() {
    let tex = "\\documentclass{article}\n\\def\\f {\\frac}\n\\begin{document}\n\\section{A}\n\
               \\begin{eqnarray}\nx&=&\\f{a}{b}\\label{e}\n\\end{eqnarray}\n\\end{document}\n";
    let mut files = BTreeMap::new();
    files.insert("main.tex".to_string(), tex.to_string());
    let out = build_tex_skeleton(&TexSkeletonInput {
        source_id: "def".into(),
        source_seq: 1,
        paper_key: PaperKey::from_file_bytes(tex.as_bytes()),
        version: None,
        files,
        primary_path: Some("main.tex".into()),
        files_sha256: None,
    });
    assert!(
        out.skeleton.macros.contains(&mac("\\f", 0, "\\frac")),
        "macros: {:?}",
        out.skeleton.macros
    );
}
