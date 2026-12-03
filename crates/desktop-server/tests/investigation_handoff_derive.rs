//! Audit F21: "Derive in Solve" from an eqnarray row of hep-th/0603001 sends a clean equation
//! (no `\label`, no alignment `&`), a task sentence with the paper's `\def` macros expanded,
//! and the equation's own free symbols, while statement quotes still verify against the source.

mod common;

use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::handoff::handle_create_handoff;
use desktop_server::investigation_handoff::{build_derive_in_solve_request, parse_skeleton_from_event};
use desktop_server::investigation_skeleton::pin_source_and_build_skeleton;
use desktop_server::sse::SseHub;
use desktop_server::state::{DesktopState, SessionMeta};
use export::handoff::{prefill_solve_setup, HandoffAsk};
use research_tools::ingest_bytes;
use research_tools::paper_key::PaperKey;
use research_tools::skeleton::SkNodeKind;
use research_tools::solve_model::validate_expr_name;
use research_tools::{IngestRequest, WorkspaceSandbox};
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

const EE_TEX: &str = r#"\documentclass{article}
\def\f {\frac}
\begin{document}
\section{Entanglement entropy in two dimensions}\label{sec:cft2}
For an interval $A$ of length $l$ in a finite system the entropy reads
\begin{eqnarray}
S_A&=&\frac{c}{3}\cdot\log\left(\f{L}{\pi a}\sin\left(\f{\pi l}{L}\right)\right), \label{eq: EE for CFT_2}
\end{eqnarray}
where $l$ and $L$ are the lengths of $A$ and of the total system; $a$ is a cutoff and
$c$ is the central charge.
\end{document}
"#;

fn test_state(dir: &Path) -> DesktopState {
    let cfg = common::test_cfg(dir, None, None, None);
    let chatgpt = ChatGptHub::new(&cfg).expect("chatgpt hub");
    let state = DesktopState::new(cfg, AuthGuard::new(0).unwrap(), Arc::new(SseHub::new()), chatgpt);
    let _ = state.open_ledger().expect("init ledger schema");
    state
}

fn create_session(state: &DesktopState, session_id: &str) {
    let sandbox = WorkspaceSandbox::new(&state.cfg.data_dir, None);
    let ledger = Mutex::new(state.open_ledger().expect("open ledger"));
    ledger.lock().unwrap().append(session_id, "investigation.started", 1, &json!({})).unwrap();
    state
        .save_meta(&SessionMeta { id: session_id.into(), title: "EE paper".into(), ..Default::default() })
        .unwrap();
    let ing = ingest_bytes(
        &sandbox,
        &ledger,
        &IngestRequest {
            session_id,
            file_name: "paper.tex",
            origin: "upload:paper.tex",
            raw_bytes: EE_TEX.as_bytes(),
            source_id_hint: Some("src-paper"),
            section_filter: None,
            title: Some("EE paper"),
        },
    )
    .expect("ingest paper");
    drop(ledger);
    let key = PaperKey::parse("arxiv:hep-th/0603001").expect("paper key");
    pin_source_and_build_skeleton(state, session_id, &ing.source_id, Some(key), Some("v1".into()), None)
        .expect("pin & build skeleton");
}

#[test]
fn derive_in_solve_sends_clean_equation_task_sentence_and_free_symbols() {
    let tmp = TempDir::new().unwrap();
    let state = test_state(tmp.path());
    let sid = "inv-f21-ee";
    create_session(&state, sid);

    let ledger = state.open_ledger().unwrap();
    let evs = ledger.read_session(sid).unwrap();
    let sk_ev = evs.iter().rfind(|e| e.kind == "investigation.skeleton").unwrap();
    let sk = parse_skeleton_from_event(&ledger, sk_ev).unwrap();
    drop(ledger);
    assert!(
        sk.macros.iter().any(|m| m.name == "\\f" && m.body == "\\frac"),
        "skeleton must collect `\\def\\f {{\\frac}}`: {:?}",
        sk.macros
    );
    let eq_tag = sk
        .nodes
        .iter()
        .find(|n| n.kind == SkNodeKind::Equation)
        .and_then(|n| n.tag.clone())
        .expect("equation node");

    let req = build_derive_in_solve_request(&state, sid, &eq_tag).expect("derive request");
    let stmt = &req.packet.statement.text;
    assert!(!stmt.contains("\\label"), "statement keeps \\label: {stmt}");
    assert!(!stmt.contains('&'), "statement keeps alignment &: {stmt}");
    assert!(stmt.starts_with("$$") && stmt.contains("S_A = \\frac{c}{3}"), "statement: {stmt}");
    assert!(!req.packet.statement.quotes.is_empty(), "statement keeps its source quotes");

    let HandoffAsk::Solve(ref ask) = req.packet.ask else { panic!("expected solve ask") };
    let desc = &ask.target.description;
    assert!(desc.starts_with("Derive the following equation from the paper"), "description: {desc}");
    assert!(desc.contains("\\frac{L}{\\pi a}") && !desc.contains("\\f{"), "macros not expanded: {desc}");
    let names: Vec<&str> = ask.symbols.iter().map(|s| s.name.as_str()).collect();
    for want in ["S_A", "c", "L", "a", "l"] {
        assert!(names.contains(&want), "symbol `{want}` missing: {names:?}");
    }
    assert!(!names.contains(&"f") && !names.contains(&"\\f"), "macro name leaked as a symbol: {names:?}");
    for name in &names {
        assert!(validate_expr_name(name).is_ok(), "Solve setup would reject symbol `{name}`: {names:?}");
    }

    // The Solve setup statement (not only the target line) carries the task verb, the expanded
    // macros, and no `\label` / alignment `&`; `statement.text` stays the quoted equation.
    let prefill = prefill_solve_setup(&req.packet, 0).expect("solve prefill");
    let solve_stmt = &prefill.statement;
    assert!(solve_stmt.starts_with("Derive the following equation"), "solve statement: {solve_stmt}");
    assert!(solve_stmt.contains("\\frac{L}{\\pi a}") && !solve_stmt.contains("\\f{"), "solve statement: {solve_stmt}");
    assert!(!solve_stmt.contains("\\label") && !solve_stmt.contains('&'), "solve statement: {solve_stmt}");
    assert!(stmt.contains("\\f{L}{\\pi a}"), "statement.text must stay the quoted source: {stmt}");

    let (status, created) = handle_create_handoff(&state, sid, &serde_json::to_vec(&req).unwrap()).unwrap();
    assert_eq!(status, 201);
    assert_eq!(created["receipt"]["quotes_dropped"], json!(0), "cleaned statement must keep quotes verifiable");
}
