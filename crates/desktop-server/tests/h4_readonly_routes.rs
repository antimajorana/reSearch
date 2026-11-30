//! H4 regression suite: read-only server GET/startup paths must never create or mutate files,
//! while startup `reconcile_interrupted_solve_sessions` remains an explicit named write path.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::start_desktop_server;
use ledger::{sha256_hex, FulltextCache, Ledger};
use research_tools::library::{Library, LibraryIds, PaperRecord};
use research_tools::paper_key::PaperKey;
use research_tools::solve_artifacts::harvest_scratch_artifacts;
use research_tools::{ingest_bytes, IngestRequest, ResearchEnv};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

const SAMPLE_TEX: &[u8] = br#"\documentclass{article}
\newtheorem{theorem}{Theorem}
\begin{document}
\section{Main}\label{sec:main}
\begin{theorem}[Positivity]\label{thm:pos}
For every $x \ne 0$, $Q(x) > 0$.
\end{theorem}
\begin{proof}
Immediate by expansion of squares.
\end{proof}
\end{document}
"#;

fn snapshot_tree(root: &Path) -> BTreeMap<String, (u64, String)> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        return out;
    }
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, (u64, String)>) {
        let mut entries: Vec<_> = fs::read_dir(cur).unwrap().map(|e| e.unwrap()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let p = entry.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                out.insert(format!("{rel}/"), (0, "DIR".into()));
                walk(base, &p, out);
            } else {
                let bytes = fs::read(&p).unwrap();
                out.insert(rel, (bytes.len() as u64, sha256_hex(&bytes)));
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn get(port: u16, tok: &str, path: &str) -> (u16, Vec<u8>) {
    let (st, _, body) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    (st, body)
}

fn get_json(port: u16, tok: &str, path: &str, expected: u16) -> Value {
    let (st, body) = get(port, tok, path);
    assert_eq!(st, expected, "GET {path}: {}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn post_json(port: u16, tok: &str, path: &str, body: Value, expected: u16) -> Value {
    let bytes = serde_json::to_vec(&body).unwrap();
    let (st, _, raw) = raw_http(
        port,
        "POST",
        path,
        &[("X-ReSearch-Token", tok), ("Content-Type", "application/json")],
        &bytes,
    );
    assert_eq!(st, expected, "POST {path}: {}", String::from_utf8_lossy(&raw));
    serde_json::from_slice(&raw).unwrap_or(Value::Null)
}

fn hit_raw_allow_close(port: u16, tok: &str, path: &str) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-ReSearch-Token: {tok}\r\nConnection: close\r\n\r\n");
    let _ = s.write_all(req.as_bytes());
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
}

fn assert_all_empty_gets(port: u16, tok: &str) {
    assert_eq!(get(port, tok, "/").0, 200);
    assert_eq!(get(port, tok, "/api/health").0, 200);
    assert_eq!(get_json(port, tok, "/api/sessions", 200)["sessions"], json!([]));
    assert_eq!(get_json(port, tok, "/api/usage", 200)["totals"]["all_time"]["calls"], json!(0));
    assert_eq!(get(port, tok, "/api/usage?session_id=s-missing").0, 404);
    assert_eq!(get_json(port, tok, "/api/projects", 200)["projects"], json!([]));
    assert_eq!(get(port, tok, "/api/projects/p-missing").0, 404);
    assert_eq!(get(port, tok, "/api/projects/p-missing/export?format=bib").0, 404);
    assert_eq!(get(port, tok, "/api/projects/p-missing/export?format=backup").0, 404);
    assert_eq!(get(port, tok, "/api/projects/p-missing/validation-plans").0, 404);
    assert_eq!(get(port, tok, "/api/projects/p-missing/validation-plans/plan-1/candidates").0, 404);
    assert_eq!(get(port, tok, "/api/projects/p-missing/experiments").0, 404);
    assert_eq!(get(port, tok, "/api/projects/p-missing/experiments/exp-1/branches/s-1/diff").0, 404);
    assert_eq!(get_json(port, tok, "/api/session-folders", 200)["folders"], json!([]));

    assert_eq!(get_json(port, tok, "/api/lessons", 200)["term_aliases"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/aliases?expand=a,b&check_a=a&check_b=b", 200)["aliases"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/defaults?symbols=x", 200)["defaults"]["symbols"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/skeleton-overrides", 200)["overrides"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/ocr-overlays", 200)["overlays"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/backup?confirm=true", 200)["term_aliases"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/notes", 200)["lessons"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/notes/backup?confirm=true", 200)["backup"]["lessons"], json!([]));
    assert_eq!(get_json(port, tok, "/api/lessons/supplied/s-missing", 200)["count"], json!(0));

    assert_eq!(get_json(port, tok, "/api/library", 200)["count"], json!(0));
    assert_eq!(get(port, tok, "/api/library/arxiv:2402.00001").0, 404);
    assert_eq!(get_json(port, tok, "/api/library/marks/backup", 200)["marks"], json!([]));
    assert_eq!(get_json(port, tok, "/api/sources", 200)["count"], json!(0));
    assert_eq!(get_json(port, tok, "/api/sources/duplicates", 200)["duplicates"]["exact_groups"], json!([]));
    assert_eq!(get(port, tok, "/api/sources/src-missing").0, 404);
    assert_eq!(get(port, tok, "/api/sources/src-missing/items").0, 404);

    assert_eq!(get(port, tok, "/api/subagents").0, 200);
    assert_eq!(get(port, tok, "/api/settings/providers").0, 200);
    assert_eq!(get(port, tok, "/api/settings/investigate").0, 200);
    assert_eq!(get(port, tok, "/api/settings/literature").0, 200);
    assert_eq!(get(port, tok, "/api/settings/ocr").0, 200);
    assert_eq!(get(port, tok, "/api/connections").0, 200);
    assert_eq!(get(port, tok, "/api/connections/chatgpt/login").0, 200);
    assert_eq!(get(port, tok, "/api/models").0, 200);

    for path in [
        "/api/sessions/s-missing",
        "/api/sessions/s-missing/approvals",
        "/api/sessions/s-missing/workspace?root=sources",
        "/api/sessions/s-missing/workspace/file?root=sources&path=foo.tex",
        "/api/sessions/s-missing/manuscript-drafts",
        "/api/sessions/s-missing/dag",
        "/api/sessions/s-missing/evidence",
        "/api/sessions/s-missing/investigation/skeleton",
        "/api/sessions/s-missing/investigation/mapview",
        "/api/sessions/s-missing/investigation/node-text?tag=n-1",
        "/api/sessions/s-missing/investigation/open-status?job_id=open_1",
        "/api/sessions/s-missing/investigation/legacy",
        "/api/sessions/s-missing/investigation/export?format=rsmap",
        "/api/sessions/s-missing/handoffs",
        "/api/sessions/s-missing/solve/view",
        "/api/sessions/s-missing/solve/artifacts/art-1",
        "/api/sessions/s-missing/diff/s-other",
        "/api/sessions/s-missing/sidetalk",
        "/api/sessions/s-missing/export?format=tex",
        "/api/sessions/s-missing/writeup?format=tex",
        "/api/sessions/s-missing/idea/export?format=json",
        "/api/sessions/s-missing/sources/src-1/original-pdf",
        "/api/sessions/s-missing/sources/src-1/page-image?page=1",
        "/api/sessions/s-missing/ocr/jobs/job-1",
        "/api/sessions/s-missing/workers",
        "/api/sessions/s-missing/workers/job-1",
    ] {
        assert_eq!(get(port, tok, path).0, 404, "expected 404 on {path}");
    }
    hit_raw_allow_close(port, tok, "/api/sessions/s-missing/events");
}

#[test]
fn fresh_nonexistent_and_empty_data_dir_creates_zero_files_on_startup_and_every_get_route() {
    let parent = tempfile::tempdir().unwrap();
    let missing_dir = parent.path().join("never-created");
    let srv = start_desktop_server(test_cfg(&missing_dir, None, None, None)).unwrap();
    assert!(!missing_dir.exists(), "startup must not create missing data_dir");
    assert_all_empty_gets(srv.addr.port(), &srv.info.token);
    assert!(!missing_dir.exists(), "GET routes must not create missing data_dir");
    srv.shutdown();
    assert!(!missing_dir.exists(), "shutdown must not create missing data_dir");

    let empty_dir = tempfile::tempdir().unwrap();
    let srv2 = start_desktop_server(test_cfg(empty_dir.path(), None, None, None)).unwrap();
    assert!(snapshot_tree(empty_dir.path()).is_empty(), "startup left entries in empty data_dir");
    assert_all_empty_gets(srv2.addr.port(), &srv2.info.token);
    srv2.shutdown();
    assert!(
        snapshot_tree(empty_dir.path()).is_empty(),
        "GET routes created files in empty data_dir: {:?}",
        snapshot_tree(empty_dir.path())
    );
}

#[test]
fn populated_data_dir_get_routes_preserve_exact_bytes_and_create_no_sidecars() {
    let dir = tempfile::tempdir().unwrap();
    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let proj = post_json(port, &tok, "/api/projects", json!({"title":"H4 Project"}), 201);
    let pid = proj["id"].as_str().unwrap().to_string();
    let s_res = post_json(port, &tok, "/api/sessions", json!({"title":"Research","project_id":pid}), 200)["id"].as_str().unwrap().to_string();
    let s_inv = post_json(port, &tok, "/api/sessions", json!({"mode":"investigate","title":"Investigate"}), 200)["id"].as_str().unwrap().to_string();
    let s_exp = post_json(port, &tok, "/api/sessions", json!({"mode":"explore","title":"Explore","text":"Compare quadratic forms.","offline":true}), 200)["id"].as_str().unwrap().to_string();
    let s_slv = post_json(port, &tok, "/api/sessions", json!({"mode":"solve","title":"Solve"}), 200)["id"].as_str().unwrap().to_string();

    let scratch_dir = tempfile::tempdir().unwrap();
    let (inv_first_node_tag, inv_primary_path, slv_artifact_id) = {
        let ledger = Ledger::open_readwrite(dir.path()).unwrap();
        ledger.append_with_hash(&s_res, "session.start", 1, &json!({"provider":"anthropic","model":"claude-test","prompt":"Check Q(x)"})).unwrap();
        ledger.append_with_hash(&s_res, "model.response", 1, &json!({"provider":"anthropic","used_model":"claude-test","input_tokens":11,"output_tokens":7})).unwrap();
        ledger.append_with_hash(&s_res, "proof.entry", 1, &json!({"entry_id":"e1","entry_type":"result","summary":"Q > 0","details":"Expansion"})).unwrap();

        let env = ResearchEnv::new(dir.path().to_path_buf());
        let mutex = Mutex::new(Ledger::open_readwrite(dir.path()).unwrap());
        let ing = ingest_bytes(&env.sandbox(), &mutex, &IngestRequest {
            session_id: &s_inv, file_name: "paper.tex", origin: "https://arxiv.org/e-print/2402.00001v1",
            raw_bytes: SAMPLE_TEX, source_id_hint: None, section_filter: None, title: Some("Positivity"),
        }).unwrap();
        let path = ing.primary_path.unwrap();
        drop(mutex);
        let skel = post_json(port, &tok, &format!("/api/sessions/{s_inv}/investigation/skeleton"), json!({"source_id":ing.source_id,"pin":true}), 200);
        let tag = skel["skeleton"]["nodes"][0]["tag"].as_str().unwrap().to_string();

        ledger.append_with_hash(&s_exp, "idea.brief", 1, &json!({
            "statement_seq": 2,
            "restatement": "Compare quadratic forms.",
            "assumptions": [],
            "subclaims": [{ "id": "sc-1", "text": "Compare forms", "idea_quote": "Compare quadratic forms." }],
            "terms": [],
            "perspectives": [
                { "id": "p-1", "kind": "exact", "question": "Known?", "queries": [{ "provider": "arxiv", "q": "quadratic forms" }] },
                { "id": "p-2", "kind": "other_names", "question": "Aliases?", "queries": [{ "provider": "arxiv", "q": "bilinear form" }] }
            ],
            "questions": [],
            "exclusions": []
        })).unwrap();

        ledger.append_with_hash(&s_slv, "solve.setup", 1, &json!({
            "title":"Solve Q", "statement":"Show Q(x) > 0.", "task_kind":"prove",
            "target":{"kind":"proof","text":"Q(x) > 0"}, "conventions":"", "symbols":[]
        })).unwrap();
        ledger.append_with_hash(&s_slv, "proof.entry", 1, &json!({
            "entry_id":"e-final", "entry_type":"final_answer",
            "summary":"Q(x) > 0 holds for all nonzero x.", "details":"Expansion of squares."
        })).unwrap();
        let art_dir = scratch_dir.path().join("artifacts");
        fs::create_dir_all(&art_dir).unwrap();
        fs::write(art_dir.join("check.json"), br#"{"x":1}"#).unwrap();
        let harvested = harvest_scratch_artifacts(&ledger, &s_slv, scratch_dir.path(), "call-h4", Some("e-final")).unwrap();
        let art_id = harvested.harvested[0].artifact.artifact_id.clone();
        ledger.append_with_hash(&s_slv, "solve.done", 1, &json!({
            "final_entry_id":"e-final", "status":"done", "summary":"Q(x) > 0 holds."
        })).unwrap();
        (tag, path, art_id)
    };

    let plan = post_json(port, &tok, &format!("/api/projects/{pid}/validation-plans"), json!({
        "session_id": s_res, "claim": "Q(1) = 1", "candidate_method": "series", "reference_method": "exact",
        "axis": "resolution", "atol": "0.1", "rtol": "0", "reference": "1", "known_pass": "1.05", "planted_fail": "2"
    }), 201);
    let plan_id = plan["id"].as_str().unwrap().to_string();
    let exp = post_json(port, &tok, &format!("/api/projects/{pid}/experiments"), json!({
        "question":"Check baseline",
        "metric":{"name":"err","unit":"scalar","direction":"minimize"},
        "budget":{"limit":2.0,"unit":"runs"},
        "baseline":{"session_id": s_res, "at_seq": 3}
    }), 201);
    let exp_id = exp["id"].as_str().unwrap().to_string();
    let s_fork = post_json(port, &tok, &format!("/api/sessions/{s_res}/fork"), json!({"at_seq": 3}), 200)["new_session"].as_str().unwrap().to_string();
    post_json(port, &tok, &format!("/api/projects/{pid}/experiments/{exp_id}/branches"), json!({"session_id": s_fork, "label": "alt"}), 201);
    post_json(port, &tok, "/api/lessons/aliases", json!({"term_a":"positivity","term_b":"coercivity","decision":"confirmed"}), 200);
    post_json(port, &tok, "/api/lessons/notes", json!({"text":"Keep signs explicit.","scope":{"kind":"global"},"from":{"session":s_slv,"mode":"solve","id":"e1"}}), 200);
    let lib = Library::open_readwrite(dir.path()).unwrap();
    lib.upsert_paper(&PaperRecord {
        key: PaperKey::from_arxiv("2402.00001").unwrap(),
        ids: LibraryIds { arxiv: Some("2402.00001".into()), ..Default::default() },
        title: "Positivity Paper".into(), authors: vec!["Ada".into()], year: Some(2024),
        abstract_text: "Text.".into(), bibtex: "@article{k,title={Positivity}}".into(),
        flags: Default::default(), first_seen_ms: 1, last_seen_ms: 1,
    }).unwrap();
    drop(lib);
    post_json(port, &tok, "/api/library/arxiv:2402.00001/mark", json!({"status":"key","tags":["h4"],"note":"read"}), 200);
    post_json(port, &tok, "/api/session-folders", json!({"revision":0,"op":"create","name":"GroupA"}), 200);
    srv.shutdown();

    let before = snapshot_tree(dir.path());
    assert!(
        !before.keys().any(|k| k.ends_with("-wal") || k.ends_with("-shm")),
        "expected clean checkpointed fixture before read-only check, got {:?}",
        before.keys().collect::<Vec<_>>()
    );

    let ro = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (rp, rt) = (ro.addr.port(), ro.info.token.clone());
    assert_eq!(get_json(rp, &rt, "/api/sessions", 200)["sessions"].as_array().unwrap().len(), 5);
    assert!(get_json(rp, &rt, "/api/usage", 200)["totals"]["all_time"]["calls"].as_u64().unwrap() >= 1);
    assert_eq!(get(rp, &rt, &format!("/api/usage?session_id={s_res}")).0, 200);

    for sid in [&s_res, &s_inv, &s_exp, &s_slv] {
        for suffix in [
            "",
            "/dag",
            "/evidence",
            "/sidetalk",
            "/workers",
            "/handoffs",
            "/approvals",
            "/manuscript-drafts",
            "/workspace?root=sources",
            "/export?format=tex",
            "/export?format=html",
            "/export?format=explain_md",
        ] {
            let path = format!("/api/sessions/{sid}{suffix}");
            let (st, raw) = get(rp, &rt, &path);
            assert_eq!(st, 200, "GET {path}: {}", String::from_utf8_lossy(&raw));
        }
    }
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_slv}/export?format=ipynb")).0, 200);
    for sid in [&s_inv, &s_exp, &s_slv] {
        let path = format!("/api/sessions/{sid}/writeup?format=tex");
        let (st, raw) = get(rp, &rt, &path);
        assert_eq!(st, 200, "GET {path}: {}", String::from_utf8_lossy(&raw));
    }
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_res}/diff/{s_slv}")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/workspace/file?root=sources&path={inv_primary_path}")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/investigation/skeleton")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/investigation/mapview")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/investigation/node-text?tag={inv_first_node_tag}")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/investigation/legacy")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/investigation/export?format=rsmap")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_inv}/investigation/export?format=html")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_exp}/idea/export?format=json")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_exp}/idea/export?format=bib")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_slv}/solve/view")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_slv}/solve/artifacts/{slv_artifact_id}")).0, 200);

    assert_eq!(get(rp, &rt, "/api/projects").0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/projects/{pid}")).0, 200);
    let (bk_st, bk_bytes) = get(rp, &rt, &format!("/api/projects/{pid}/export?format=backup"));
    assert_eq!(bk_st, 200);
    assert!(bk_bytes.starts_with(b"PK"));
    assert_eq!(get(rp, &rt, &format!("/api/projects/{pid}/validation-plans")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/projects/{pid}/validation-plans/{plan_id}/candidates")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/projects/{pid}/experiments")).0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/projects/{pid}/experiments/{exp_id}/branches/{s_fork}/diff")).0, 200);
    assert_eq!(get(rp, &rt, "/api/session-folders").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/aliases?expand=positivity").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/defaults?symbols=x").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/skeleton-overrides").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/ocr-overlays").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/backup?confirm=true").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/notes").0, 200);
    assert_eq!(get(rp, &rt, "/api/lessons/notes/backup?confirm=true").0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/lessons/supplied/{s_slv}")).0, 200);
    assert_eq!(get(rp, &rt, "/api/library").0, 200);
    assert_eq!(get(rp, &rt, "/api/library/arxiv:2402.00001").0, 200);
    assert_eq!(get(rp, &rt, "/api/library/marks/backup").0, 200);
    assert_eq!(get(rp, &rt, "/api/sources").0, 200);
    assert_eq!(get(rp, &rt, "/api/sources/duplicates").0, 200);
    assert_eq!(get(rp, &rt, &format!("/api/sessions/{s_res}/export?format=zip")).0, 200);
    assert_eq!(get(rp, &rt, "/api/subagents").0, 200);
    assert_eq!(get(rp, &rt, "/api/settings/providers").0, 200);
    assert_eq!(get(rp, &rt, "/api/settings/investigate").0, 200);
    assert_eq!(get(rp, &rt, "/api/settings/literature").0, 200);
    assert_eq!(get(rp, &rt, "/api/settings/ocr").0, 200);
    assert_eq!(get(rp, &rt, "/api/connections").0, 200);
    assert_eq!(get(rp, &rt, "/api/models").0, 200);
    ro.shutdown();

    let after = snapshot_tree(dir.path());
    assert_eq!(after, before, "read-only GET pass mutated files or created sidecars");
    let inv_evs = Ledger::open_readonly(dir.path()).unwrap().unwrap().read_session(&s_inv).unwrap();
    assert!(!inv_evs.iter().any(|e| e.kind == "investigation.exported"));
}

#[test]
fn startup_reconciles_interrupted_solve_session_explicitly() {
    let dir = tempfile::tempdir().unwrap();
    {
        let ledger = Ledger::open_readwrite(dir.path()).unwrap();
        ledger.append_with_hash("s-interrupted", "solve.started", 1, &json!({})).unwrap();
        ledger.append_with_hash("s-interrupted", "solve.setup", 1, &json!({
            "title":"Broken", "statement":"Show 1=1", "task_kind":"prove",
            "target":{"kind":"proof","text":"1=1"}, "conventions":"", "symbols":[]
        })).unwrap();
        ledger.append_with_hash("s-interrupted", "session.start", 1, &json!({"leg":1})).unwrap();

        ledger.append_with_hash("s-clean", "solve.started", 1, &json!({})).unwrap();
        ledger.append_with_hash("s-clean", "solve.setup", 1, &json!({
            "title":"Clean", "statement":"Show 2=2", "task_kind":"prove",
            "target":{"kind":"proof","text":"2=2"}, "conventions":"", "symbols":[]
        })).unwrap();
        ledger.append_with_hash("s-clean", "session.start", 1, &json!({"leg":1})).unwrap();
        ledger.append_with_hash("s-clean", "solve.done", 1, &json!({"summary":"Done"})).unwrap();
    }

    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    srv.shutdown();

    let ro = Ledger::open_readonly(dir.path()).unwrap().unwrap();
    let intr = ro.read_session("s-interrupted").unwrap();
    let paused = intr.iter().find(|e| e.kind == "solve.paused").expect("expected startup solve.paused");
    assert_eq!(paused.payload["reason"], json!("interrupted"));
    let clean = ro.read_session("s-clean").unwrap();
    assert!(!clean.iter().any(|e| e.kind == "solve.paused"));
}

#[test]
fn investigation_unpinned_skeleton_corrupt_blob_f3_library_and_fresh_session_gets_do_not_write() {
    // 1. Pinned Investigation without skeleton event + Investigation with corrupt skeleton blob:
    let dir = tempfile::tempdir().unwrap();
    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let (s_pinned, s_corrupt) = (
        post_json(port, &tok, "/api/sessions", json!({"mode":"investigate","title":"PinnedNoSkel"}), 200)["id"].as_str().unwrap().to_string(),
        post_json(port, &tok, "/api/sessions", json!({"mode":"investigate","title":"CorruptBlob"}), 200)["id"].as_str().unwrap().to_string(),
    );
    {
        let env = ResearchEnv::new(dir.path().to_path_buf());
        let mutex = Mutex::new(Ledger::open_readwrite(dir.path()).unwrap());
        let ing1 = ingest_bytes(&env.sandbox(), &mutex, &IngestRequest {
            session_id: &s_pinned, file_name: "paper.tex", origin: "https://arxiv.org/e-print/2402.00002v1",
            raw_bytes: SAMPLE_TEX, source_id_hint: None, section_filter: None, title: Some("Pinned"),
        }).unwrap();
        mutex.lock().unwrap().append_with_hash(&s_pinned, "investigation.paper", 1, &json!({"source_id": ing1.source_id})).unwrap();

        let ing2 = ingest_bytes(&env.sandbox(), &mutex, &IngestRequest {
            session_id: &s_corrupt, file_name: "paper.tex", origin: "https://arxiv.org/e-print/2402.00003v1",
            raw_bytes: SAMPLE_TEX, source_id_hint: None, section_filter: None, title: Some("Corrupt"),
        }).unwrap();
        drop(mutex);
        let skel2 = post_json(port, &tok, &format!("/api/sessions/{s_corrupt}/investigation/skeleton"), json!({"source_id": ing2.source_id, "pin": true}), 200);
        let blob_hash = skel2["blob"].as_str().unwrap();
        let blob_path = dir.path().join("blobs").join(&blob_hash[..2]).join(blob_hash);
        fs::write(&blob_path, b"corrupted-skeleton-bytes").unwrap();
    }
    srv.shutdown();

    let before = snapshot_tree(dir.path());
    let ro = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (rp, rt) = (ro.addr.port(), ro.info.token.clone());
    for sid in [&s_pinned, &s_corrupt] {
        let sk = get_json(rp, &rt, &format!("/api/sessions/{sid}/investigation/skeleton"), 200);
        let tag = sk["skeleton"]["nodes"][0]["tag"].as_str().unwrap();
        let mv = get_json(rp, &rt, &format!("/api/sessions/{sid}/investigation/mapview"), 200);
        assert!(!mv["nodes"].as_array().unwrap().is_empty());
        assert_eq!(get(rp, &rt, &format!("/api/sessions/{sid}/investigation/node-text?tag={tag}")).0, 200);
        assert_eq!(get(rp, &rt, &format!("/api/sessions/{sid}/investigation/legacy")).0, 200);
    }
    ro.shutdown();
    assert_eq!(snapshot_tree(dir.path()), before, "investigation GET repaired or wrote files to disk");

    // 2. FulltextCache-only (F3) library.db without source_item table:
    let f3_dir = tempfile::tempdir().unwrap();
    FulltextCache::open_readwrite(f3_dir.path()).unwrap();
    let f3_before = snapshot_tree(f3_dir.path());
    let f3_srv = start_desktop_server(test_cfg(f3_dir.path(), None, None, None)).unwrap();
    let (fp, ft) = (f3_srv.addr.port(), f3_srv.info.token.clone());
    assert_eq!(get_json(fp, &ft, "/api/sources/duplicates", 200)["duplicates"]["exact_groups"], json!([]));
    assert_eq!(get_json(fp, &ft, "/api/sources", 200)["sources"], json!([]));
    assert_eq!(get_json(fp, &ft, "/api/library", 200)["papers"], json!([]));
    f3_srv.shutdown();
    assert_eq!(snapshot_tree(f3_dir.path()), f3_before);

    // 3. Fresh Research session (meta.json exists, ledger.db absent) returns 200 empty usage & explain export:
    let no_ledger_dir = tempfile::tempdir().unwrap();
    let nl_srv = start_desktop_server(test_cfg(no_ledger_dir.path(), None, None, None)).unwrap();
    let (np, nt) = (nl_srv.addr.port(), nl_srv.info.token.clone());
    let fresh_sid = post_json(np, &nt, "/api/sessions", json!({"title":"NoLedgerYet"}), 200)["id"].as_str().unwrap().to_string();
    assert!(!no_ledger_dir.path().join("ledger.db").exists());
    let nl_before = snapshot_tree(no_ledger_dir.path());
    let u = get_json(np, &nt, &format!("/api/usage?session_id={fresh_sid}"), 200);
    assert_eq!(u["session"]["session_id"], json!(fresh_sid));
    assert_eq!(u["totals"]["all_time"]["calls"], json!(0));
    assert_eq!(get(np, &nt, &format!("/api/sessions/{fresh_sid}/export?format=explain_md")).0, 200);
    assert_eq!(get(np, &nt, &format!("/api/sessions/{fresh_sid}/export?format=explain_html")).0, 200);
    assert_eq!(get(np, &nt, &format!("/api/sessions/{fresh_sid}/evidence")).0, 200);
    assert_eq!(get(np, &nt, &format!("/api/sessions/{fresh_sid}/dag")).0, 200);
    nl_srv.shutdown();
    assert_eq!(snapshot_tree(no_ledger_dir.path()), nl_before);
}
