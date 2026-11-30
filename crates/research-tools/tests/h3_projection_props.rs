use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ledger::{Ledger, ProjectionCache};
use research_tools::investigation_markers::{
    EVENT_INVESTIGATION_CONTEXT, EVENT_INVESTIGATION_NOTE, EVENT_INVESTIGATION_READING,
    EVENT_INVESTIGATION_SKELETON, MARKER_TASK_FINISHED, MARKER_TASK_REQUESTED,
};
use research_tools::investigation_projection::{fold_map_from_projection, InvestigationProjection};
use research_tools::map_defs::RECORD_MAP_READING;
use research_tools::map_fold::fold_map;
use research_tools::paper_key::PaperKey;
use research_tools::run_budget::{count_model_calls_breakdown, RunScope};
use research_tools::run_budget_fold::ModelCallCounter;
use research_tools::skeleton::{build_tex_skeleton, PaperSkeleton, TexSkeletonInput};
use research_tools::solve_state::SolveState;
use research_tools::tool_profile::{MARKER_INVESTIGATION_STARTED, MARKER_SOLVE_STARTED};
use serde_json::{json, Value};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "re-search-h3-rt-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn make_skeleton() -> PaperSkeleton {
    const TEX: &str = r#"\documentclass{article}
\newtheorem{theorem}{Theorem}
\newtheorem{lemma}{Lemma}
\begin{document}
\section{Main}
\begin{lemma}\label{lem:a}
Every finite sum of bounded operators is bounded.
\end{lemma}
\begin{theorem}\label{thm:b}
By Lemma~\ref{lem:a}, the iterated flow converges uniformly.
\end{theorem}
\end{document}
"#;
    let mut files = BTreeMap::new();
    files.insert("src1/paper.tex".to_string(), TEX.to_string());
    build_tex_skeleton(&TexSkeletonInput {
        source_id: "src1".into(),
        source_seq: 1,
        paper_key: PaperKey::parse("arxiv:2501.00002").unwrap(),
        version: Some("v1".into()),
        files,
        primary_path: Some("src1/paper.tex".into()),
        files_sha256: None,
    })
    .skeleton
}

fn synthetic_solve_stream() -> Vec<(&'static str, Value)> {
    vec![
        (MARKER_SOLVE_STARTED, json!({})),
        (
            "solve.setup",
            json!({
                "statement": "Prove x^2 >= 0 for real x",
                "target": "scalar inequality",
                "ask_before_running": false,
            }),
        ),
        (
            "solve.plan",
            json!({
                "steps": [
                    { "id": "p-1", "text": "Verify base identity" },
                    { "id": "p-2", "text": "Conclude inequality" }
                ]
            }),
        ),
        ("session.start", json!({ "mode": "solve" })),
        ("model.request", json!({ "turn": 1 })),
        (
            "proof.entry",
            json!({
                "entry_id": "e-7",
                "entry_type": "lemma",
                "summary": "Square identity",
                "details": "For real x, x*x >= 0",
                "depends_on": []
            }),
        ),
        (
            "solve.expr",
            json!({
                "handle": "@h1",
                "name": "sq",
                "version": 1,
                "latex": "x^2 \\ge 0",
                "str_preview": "x**2 >= 0",
                "srepr_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "free_symbols": ["x"],
                "produced_by": "call-1",
                "owner_entry": "e-7",
                "portable": true
            }),
        ),
        (
            "solve.check",
            json!({
                "check_id": "chk-1",
                "entry_id": "e-7",
                "tool": "sympy_eval",
                "passed": true,
                "kind": "algebraic",
                "summary": "x**2 >= 0 holds"
            }),
        ),
        (
            "proof.verification",
            json!({
                "target_entry_id": "e-7",
                "verdict": "accepted",
                "independence": "fresh_verifier",
                "verifier_model": "mock-v"
            }),
        ),
        (
            "proof.entry",
            json!({
                "entry_id": "e-8",
                "entry_type": "conclusion",
                "summary": "Final conclusion",
                "details": "Hence x^2 >= 0.",
                "depends_on": ["e-7"]
            }),
        ),
        (
            "proof.verification",
            json!({
                "target_entry_id": "e-8",
                "verdict": "accepted",
                "independence": "fresh_verifier",
                "verifier_model": "mock-v"
            }),
        ),
        (
            "solve.done",
            json!({
                "final_entry_id": "e-8",
                "own_tier": "A",
                "effective_tier": "A",
                "status": "completed",
                "criteria": [
                    { "id": "c1", "label": "All steps current", "met": true }
                ],
                "rests_on": { "verified": ["e-7", "e-8"], "unverified": [] },
                "summary_markdown": "First finish"
            }),
        ),
        // Now supersede e-7 with e-9, making e-8 stale / invalidating first solve.done!
        ("model.request", json!({ "turn": 2 })),
        (
            "proof.entry",
            json!({
                "entry_id": "e-9",
                "entry_type": "lemma",
                "summary": "Corrected lemma",
                "details": "For real x != NaN, x^2 >= 0",
                "depends_on": []
            }),
        ),
        (
            "proof.supersede",
            json!({
                "entry_id": "e-7",
                "replaced_by": "e-9",
                "reason": "clarify domain assumption"
            }),
        ),
        ("solve.paused", json!({ "reason": "stale_needs_reroot" })),
        ("session.resume", json!({ "turn": 3 })),
        (
            "proof.entry",
            json!({
                "entry_id": "e-10",
                "entry_type": "conclusion",
                "summary": "Rerooted conclusion",
                "details": "Follows from e-9",
                "depends_on": ["e-9"]
            }),
        ),
        (
            "proof.supersede",
            json!({ "entry_id": "e-8", "replaced_by": "e-10", "reason": "reroot" }),
        ),
        (
            "solve.done",
            json!({
                "final_entry_id": "e-10",
                "own_tier": "B",
                "effective_tier": "B",
                "status": "finished_open_items",
                "criteria": [
                    { "id": "c1", "label": "e-10 verified", "met": false }
                ],
                "open_items": ["verify e-10"],
                "summary_markdown": "Second finish"
            }),
        ),
        ("session.end", json!({ "stop_reason": "end_turn" })),
    ]
}

#[test]
fn solve_state_projection_cache_prefix_equivalence_and_superseded_reroot() {
    let dir = TempDirGuard::new("solve-props");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    let cache: ProjectionCache<SolveState> = ProjectionCache::new();
    let stream = synthetic_solve_stream();

    for (idx, (kind, payload)) in stream.iter().enumerate() {
        ledger.append("s-solve", kind, 1, payload).unwrap();
        let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
        let cached = cache.get_or_update(&ro, "s-solve").unwrap();
        let all = ro.read_session("s-solve").unwrap();
        let expected = SolveState::from_events(&all);
        assert_eq!(
            cached,
            expected,
            "SolveState cache mismatch at prefix {}",
            idx + 1
        );

        // Specifically inspect post-supersede pre-second-done window:
        // e-7 is superseded, e-8 must be marked stale (`e-8` depends on superseded `e-7`).
        if idx == 14 {
            assert_eq!(
                cached.entry("e-7").and_then(|e| e.superseded_by.as_deref()),
                Some("e-9")
            );
            assert!(
                cached.tier("e-8").is_some_and(|t| t.stale),
                "e-8 must be stale immediately after e-7 is superseded"
            );
        }
    }
    let final_cached = cache.get_or_update(&ledger, "s-solve").unwrap();
    assert_eq!(
        final_cached.entry("e-7").and_then(|e| e.superseded_by.as_deref()),
        Some("e-9")
    );
    assert_eq!(
        final_cached.entry("e-8").and_then(|e| e.superseded_by.as_deref()),
        Some("e-10")
    );
    assert_eq!(
        final_cached.done.as_ref().map(|d| d.final_entry_id.as_str()),
        Some("e-10")
    );
    assert_eq!(cache.stats().rebuilds, 1);
    assert_eq!(cache.stats().incremental_updates, stream.len() as u64 - 1);
}

#[test]
fn solve_fixture_reroot_prefix_equivalence() {
    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/toy_self_compare_reroot.solve.jsonl");
    let raw = std::fs::read_to_string(&fixture_path).expect("read fixture");
    let dir = TempDirGuard::new("solve-fixture");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    let cache: ProjectionCache<SolveState> = ProjectionCache::new();

    for (idx, line) in raw.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        let row: Value = serde_json::from_str(line).expect("parse fixture line");
        let kind = row["kind"].as_str().unwrap_or("note");
        let payload = &row["payload"];
        ledger.append("s-fix", kind, 1, payload).unwrap();
        let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
        let cached = cache.get_or_update(&ro, "s-fix").unwrap();
        let expected = SolveState::from_events(&ro.read_session("s-fix").unwrap());
        assert_eq!(
            cached,
            expected,
            "fixture mismatch at event {}",
            idx + 1
        );
    }
}

#[test]
fn model_call_counter_projection_prefix_equivalence() {
    let dir = TempDirGuard::new("calls-props");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    let cache: ProjectionCache<ModelCallCounter> = ProjectionCache::new();
    let stream = vec![
        ("model.request", json!({})),
        ("verifier.request", json!({})),
        ("delegate.turn", json!({ "call_id": "d1" })),
        ("delegate.turn", json!({ "call_id": "d1" })),
        ("delegate.end", json!({ "call_id": "d1", "turns": 3 })),
        ("delegate.turn", json!({ "call_id": "d2" })),
        ("delegate.end", json!({ "call_id": "d2", "turns": 1 })),
        ("delegate.turn", json!({})), // unkeyed
        ("explore.branch", json!({ "call_id": "e1", "turns": 2 })),
        ("explore.end", json!({ "call_id": "e1", "turns": 5 })),
        ("strategist.request", json!({})),
        ("narrator.request", json!({})),
        ("idea.exchange", json!({})),
        ("model.response", json!({})),
    ];
    for (idx, (kind, payload)) in stream.iter().enumerate() {
        ledger.append("s-calls", kind, 1, payload).unwrap();
        let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
        let cached = cache.get_or_update(&ro, "s-calls").unwrap();
        let all = ro.read_session("s-calls").unwrap();
        assert_eq!(
            cached.breakdown(),
            count_model_calls_breakdown(&all, RunScope::All),
            "call counter mismatch at prefix {}",
            idx + 1
        );
    }
}

#[test]
fn investigation_projection_prefix_equivalence_with_fold_map() {
    let skeleton = make_skeleton();
    let tag_a = skeleton.nodes[0].tag.clone().unwrap();
    let fp_a = skeleton.nodes[0].fp.clone();
    let tag_b = skeleton.nodes[1].tag.clone().unwrap();
    let fp_b = skeleton.nodes[1].fp.clone();

    let dir = TempDirGuard::new("inv-props");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    let cache: ProjectionCache<InvestigationProjection> = ProjectionCache::new();

    let stream: Vec<(&str, Value)> = vec![
        (MARKER_INVESTIGATION_STARTED, json!({ "source_id": "src1" })),
        (
            EVENT_INVESTIGATION_SKELETON,
            json!({ "source_id": "src1", "skeleton_seq": 2 }),
        ),
        (
            MARKER_TASK_REQUESTED,
            json!({ "task": "read_section", "source_id": "src1", "tags": [&tag_a], "cap": 6 }),
        ),
        ("model.request", json!({})),
        ("delegate.turn", json!({ "call_id": "w1" })),
        ("delegate.end", json!({ "call_id": "w1", "turns": 2 })),
        (
            "tool.request",
            json!({
                "tool": RECORD_MAP_READING,
                "args": {
                    "request_seq": 3,
                    "source_id": "src1",
                    "items": [{ "tag": &tag_a }, { "tag": &tag_b }]
                }
            }),
        ),
        (
            EVENT_INVESTIGATION_READING,
            json!({
                "source_id": "src1",
                "request_seq": 3,
                "skeleton_seq": 2,
                "items": [{
                    "tag": &tag_a,
                    "node_fp": &fp_a,
                    "role": "supporting",
                    "gist": "bounded sums"
                }],
                "edges": [],
                "rejected": {
                    "items": [{ "index": 1, "message": "needs evidence" }],
                    "edges": []
                },
                "limitations": ["short scope"]
            }),
        ),
        (
            EVENT_INVESTIGATION_CONTEXT,
            json!({
                "source_id": "src1",
                "request_seq": 3,
                "skeleton_seq": 2,
                "tag": &tag_a,
                "cards": [{ "kind": "remark", "node_fp": &fp_a, "text": "ctx" }],
                "rejected": []
            }),
        ),
        (
            EVENT_INVESTIGATION_NOTE,
            json!({
                "source_id": "src1",
                "tag": &tag_a,
                "node_fp": &fp_a,
                "text": "reader note",
                "pin": "main_result"
            }),
        ),
        (
            MARKER_TASK_FINISHED,
            json!({ "request_seq": 3, "status": "done" }),
        ),
        // Second open task + subsequent skeleton changing skeleton_seq (stale check!)
        (
            MARKER_TASK_REQUESTED,
            json!({ "task": "read_section", "source_id": "src1", "tags": [&tag_b] }),
        ),
        ("model.request", json!({})),
        (
            EVENT_INVESTIGATION_READING,
            json!({
                "source_id": "src1",
                "request_seq": 12,
                "skeleton_seq": 2,
                "items": [{
                    "tag": "m-child",
                    "attach_to": &tag_b,
                    "model_kind": "corollary",
                    "node_fp": &fp_b,
                    "role": "main_result",
                    "gist": "uniform convergence"
                }],
                "edges": [{
                    "from": &tag_a,
                    "to": &tag_b,
                    "role": "uses",
                    "basis": "text_ref",
                    "note": "by lemma"
                }],
                "rejected": { "items": [], "edges": [] },
                "limitations": []
            }),
        ),
        (
            EVENT_INVESTIGATION_SKELETON,
            json!({ "source_id": "src1" }),
        ),
        // Second investigation.started resets active slice completely!
        (MARKER_INVESTIGATION_STARTED, json!({ "source_id": "src1" })),
        (
            MARKER_TASK_REQUESTED,
            json!({ "task": "read_section", "source_id": "src1", "tags": [&tag_a] }),
        ),
    ];

    for (idx, (kind, payload)) in stream.iter().enumerate() {
        ledger.append("s-inv", kind, 1, payload).unwrap();
        let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
        let proj = cache.get_or_update(&ro, "s-inv").unwrap();
        let all = ro.read_session("s-inv").unwrap();
        for running in [false, true] {
            let from_proj = fold_map_from_projection(&skeleton, &proj, running);
            let from_slice = fold_map(&skeleton, &all, running);
            assert_eq!(
                from_proj,
                from_slice,
                "InvestigationProjection mismatch at prefix {} (running={running})",
                idx + 1
            );
        }
    }
}
