//! QA Slice 3 backend route & regression tests (`QA-27`, `QA-28`, `QA-57/58`, `QA-42`).

mod common;

use common::{raw_http, test_cfg};
use desktop_server::auth::AuthGuard;
use desktop_server::chatgpt::ChatGptHub;
use desktop_server::investigation_open::{start_open_job_with_gate, wait_for_open_job, DEFAULT_FETCH_LIMIT};
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::DesktopState;
use ledger::Ledger;
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::library::{FulltextRecord, Library, LibraryIds, PaperFlags, PaperRecord};
use research_tools::map_defs::{
    MapReadingEventPayload, ReadingItemRecord, ReadingRejected, ReadingRole, VerifiedMapAnchor,
};
use research_tools::net_rate::{FakeRateClock, NetRateGate};
use research_tools::paper_fetch::fetched_sources;
use research_tools::paper_key::PaperKey;
use research_tools::quote_core::verify_quote;
use research_tools::skeleton::{PaperSkeleton, SkNodeKind};
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const TEX_DOC: &[u8] = br#"\documentclass{article}
\newtheorem{definition}{Definition}
\newtheorem{lemma}{Lemma}
\newtheorem{theorem}{Theorem}
\begin{document}
\section{Setup}\label{sec:setup}
\begin{definition}[Kernel Operator]\label{def:kernel}
For weight $w > 0$, define the Laplacian $\mathcal{L}(w)$ on finite graphs.
\end{definition}
\begin{lemma}[Positivity]\label{lem:pos}
For every $x \ne 0$, $Q(x) > 0$.
\end{lemma}
\begin{equation}\label{eq:gap}
\lambda_2 = \alpha / n^2.
\end{equation}
\begin{theorem}[Main Gap]\label{thm:gap}
Under Definition~\ref{def:kernel} and Lemma~\ref{lem:pos}, $\lambda_2 \ge \alpha / n^2$.
\end{theorem}
\end{document}
"#;

fn create_session(port: u16, tok: &str, mode: &str, title: &str) -> String {
    let body = serde_json::to_vec(&json!({ "mode": mode, "title": title })).unwrap();
    let (st, _, raw) = raw_http(port, "POST", "/api/sessions", &[("X-ReSearch-Token", tok), ("Content-Type", "application/json")], &body);
    assert_eq!(st, 200, "create session failed: {}", String::from_utf8_lossy(&raw));
    serde_json::from_slice::<Value>(&raw).unwrap()["id"].as_str().unwrap().to_string()
}

fn post_json(port: u16, tok: &str, path: &str, body: &[u8]) -> (u16, Value, Vec<u8>) {
    let (st, _, raw) = raw_http(port, "POST", path, &[("X-ReSearch-Token", tok), ("Content-Type", "application/json")], body);
    (st, serde_json::from_slice(&raw).unwrap_or(Value::Null), raw)
}

fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cur = Cursor::new(Vec::new());
    {
        let mut w = ZipWriter::new(&mut cur);
        let opts = SimpleFileOptions::default();
        for (name, bytes) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap();
    }
    cur.into_inner()
}

#[test]
fn qa27_synthetic_skeleton_node_text_and_skeleton_seq_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (port, tok) = (srv.info.port, srv.info.token.clone());
    let tok_hdr = ("X-ReSearch-Token", tok.as_str());
    let sid = create_session(port, &tok, "investigate", "QA-27");

    let env = ResearchEnv::new(dir.path().to_path_buf());
    let ledger = Mutex::new(Ledger::open(dir.path()).unwrap());
    let ing = ingest_bytes(&env.sandbox(), &ledger, &IngestRequest {
        session_id: &sid, file_name: "paper.tex", origin: "upload:paper.tex",
        raw_bytes: TEX_DOC, source_id_hint: None, section_filter: None, title: Some("QA27"),
    }).unwrap();
    ledger.lock().unwrap().append(&sid, "investigation.paper", 1, &json!({ "source_id": ing.source_id })).unwrap();
    drop(ledger);

    let (mv_st, _, mv_raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/investigation/mapview"), &[tok_hdr], b"");
    assert_eq!(mv_st, 200);
    let mv: Value = serde_json::from_slice(&mv_raw).unwrap();
    assert_eq!(mv["skeleton_seq"].as_u64(), Some(ing.event_seq));
    let thm_tag = mv["nodes"].as_array().unwrap().iter().find(|n| n["kind"] == "theorem").and_then(|n| n["id"].as_str()).unwrap();

    let (nt_st, _, nt_raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/investigation/node-text?tag={thm_tag}&seq={}", ing.event_seq), &[tok_hdr], b"");
    assert_eq!(nt_st, 200, "QA-27 node-text failed: {}", String::from_utf8_lossy(&nt_raw));
    assert!(serde_json::from_slice::<Value>(&nt_raw).unwrap()["text"].as_str().unwrap().contains("\\lambda_2 \\ge \\alpha / n^2"));

    let (sk_st, _, sk_raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/investigation/skeleton?seq={}", ing.event_seq), &[tok_hdr], b"");
    assert_eq!(sk_st, 200, "QA-27 skeleton failed: {}", String::from_utf8_lossy(&sk_raw));
    let (miss_st, _, _) = raw_http(port, "GET", &format!("/api/sessions/{sid}/investigation/node-text?tag={thm_tag}&seq=9999"), &[tok_hdr], b"");
    assert_eq!(miss_st, 404);
    assert!(!Ledger::open_readonly(dir.path()).unwrap().unwrap().read_session(&sid).unwrap().iter().any(|e| e.kind == "investigation.skeleton"));
    srv.shutdown();
}

#[test]
fn qa28_zip_rsmap_same_machine_reimport_succeeds_without_nul_500() {
    let dir = tempfile::tempdir().unwrap();
    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (port, tok) = (srv.info.port, srv.info.token.clone());
    let tok_hdr = ("X-ReSearch-Token", tok.as_str());
    let src_sid = create_session(port, &tok, "investigate", "QA-28 Zip Src");

    let zip_bytes = build_zip_bytes(&[("main.tex", TEX_DOC), ("notes.txt", b"aux")]);
    assert!(zip_bytes.starts_with(b"PK\x03\x04"));
    let env = ResearchEnv::new(dir.path().to_path_buf());
    let ledger_mu = Mutex::new(Ledger::open(dir.path()).unwrap());
    let ing = ingest_bytes(&env.sandbox(), &ledger_mu, &IngestRequest {
        session_id: &src_sid, file_name: "bundle.zip", origin: "upload:bundle.zip",
        raw_bytes: &zip_bytes, source_id_hint: None, section_filter: None, title: Some("Zip Paper"),
    }).unwrap();
    drop(ledger_mu);

    let (pin_st, pin_val, _) = post_json(port, &tok, &format!("/api/sessions/{src_sid}/investigation/skeleton"),
        &serde_json::to_vec(&json!({ "source_id": ing.source_id, "pin": true })).unwrap());
    assert_eq!(pin_st, 200);
    let skel_seq = pin_val["seq"].as_u64().unwrap();
    let skel: PaperSkeleton = serde_json::from_value(pin_val["skeleton"].clone()).unwrap();
    let lem = skel.nodes.iter().find(|n| n.kind == SkNodeKind::Lemma).unwrap();
    let path = ing.primary_path.as_deref().unwrap();
    let lem_quote = "For every $x \\ne 0$, $Q(x) > 0$.";
    let lem_line = lem.spans[0].start_line + 1;
    let ledger = Ledger::open_existing(dir.path()).unwrap();
    let events = ledger.read_session(&src_sid).unwrap();
    let vq = verify_quote(&env.sandbox(), &src_sid, &events, &ing.source_id, path, lem_line, lem_line, lem_quote).unwrap();
    let anchor = VerifiedMapAnchor {
        source_id: vq.quote_ref.source_id, path: vq.quote_ref.path,
        start_line: vq.quote_ref.start_line, end_line: vq.quote_ref.end_line,
        file_sha256: vq.quote_ref.file_sha256, quote_sha256: vq.quote_ref.quote_sha256,
        quote: lem_quote.into(), excerpt: vq.excerpt, source_seq: vq.source_seq,
        cited_range: vq.cited_range, range_basis: vq.range_basis, excerpt_window: vq.excerpt_window,
    };
    let reading = MapReadingEventPayload {
        schema_version: 1, request_seq: skel_seq, source_id: skel.source_id.clone(), skeleton_seq: skel_seq,
        done: true, items: vec![ReadingItemRecord {
            tag: lem.tag.clone().unwrap(), node_fp: lem.fp.clone(), attach_to: None, model_kind: None,
            role: Some(ReadingRole::Supporting), gist: Some("Positivity lemma".into()),
            purpose: None, hypotheses: vec![], anchors: vec![anchor], authors_claim: None,
        }],
        edges: vec![], limitations: vec![], rejected: ReadingRejected::default(),
        anchor_report: json!({ "dropped": [], "corrected": [] }),
    };
    ledger.append(&src_sid, "investigation.reading", 1, &serde_json::to_value(reading).unwrap()).unwrap();

    let (exp_st, _, rs_bytes) = raw_http(port, "GET", &format!("/api/sessions/{src_sid}/investigation/export?format=rsmap&include_statements=1"), &[tok_hdr], b"");
    assert_eq!(exp_st, 200);
    let dst_sid = create_session(port, &tok, "investigate", "QA-28 Zip Dst");
    let (imp_st, imp, imp_raw) = post_json(port, &tok, &format!("/api/sessions/{dst_sid}/investigation/import"), &rs_bytes);
    assert_eq!(imp_st, 200, "QA-28 zip import crashed: {}", String::from_utf8_lossy(&imp_raw));
    assert_eq!(imp["source_match"], true, "imp={imp}");
    assert_eq!(imp["items_dropped"], 0, "imp={imp}");
    assert!(imp["items_matched"].as_u64().unwrap() >= 1, "imp={imp}");
    let verify_ledger = Ledger::open_existing(dir.path()).unwrap();
    verify_ledger.verify_session(&src_sid).unwrap();
    verify_ledger.verify_session(&dst_sid).unwrap();
    assert!(verify_ledger.verify_all().unwrap().blobs_verified >= 1);
    let (mv_st, _, _) = raw_http(port, "GET", &format!("/api/sessions/{dst_sid}/investigation/mapview"), &[tok_hdr], b"");
    assert_eq!(mv_st, 200);
    srv.shutdown();
}

#[test]
fn qa57_qa58_handoff_packets_strip_outer_latex_wrappers_but_preserve_math_envs() {
    let dir = tempfile::tempdir().unwrap();
    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (port, tok) = (srv.info.port, srv.info.token.clone());
    let sid = create_session(port, &tok, "investigate", "QA-57/58");

    let env = ResearchEnv::new(dir.path().to_path_buf());
    let ledger = Mutex::new(Ledger::open(dir.path()).unwrap());
    let ing = ingest_bytes(&env.sandbox(), &ledger, &IngestRequest {
        session_id: &sid, file_name: "paper.tex", origin: "https://arxiv.org/e-print/2402.00077v1",
        raw_bytes: TEX_DOC, source_id_hint: None, section_filter: None, title: Some("Gap Paper"),
    }).unwrap();
    drop(ledger);

    let (pin_st, pin_val, _) = post_json(port, &tok, &format!("/api/sessions/{sid}/investigation/skeleton"),
        &serde_json::to_vec(&json!({ "source_id": ing.source_id, "pin": true })).unwrap());
    assert_eq!(pin_st, 200);
    let skel: PaperSkeleton = serde_json::from_value(pin_val["skeleton"].clone()).unwrap();
    let thm_tag = skel.nodes.iter().find(|n| n.kind == SkNodeKind::Theorem).unwrap_or_else(|| panic!("nodes={:?}", skel.nodes)).tag.clone().unwrap();
    let eq_tag = skel.nodes.iter().find(|n| n.kind == SkNodeKind::Equation).unwrap_or_else(|| panic!("nodes={:?}", skel.nodes)).tag.clone().unwrap();

    for (action, expected_mode) in [("derive_solve", "solve"), ("extend_explore", "explore"), ("prior_work_explore", "explore")] {
        let (st, pkt, raw) = post_json(port, &tok, &format!("/api/sessions/{sid}/investigation/handoff-packet"),
            &serde_json::to_vec(&json!({ "action": action, "tag": thm_tag })).unwrap());
        assert_eq!(st, 200, "{action} failed: {}", String::from_utf8_lossy(&raw));
        assert_eq!(pkt["packet"]["target_mode"], expected_mode);
        let stmt = pkt["packet"]["statement"]["text"].as_str().unwrap();
        assert!(!stmt.contains("\\begin{theorem}") && !stmt.contains("\\end{theorem}") && !stmt.contains("\\label{thm:gap}"), "{stmt}");
        assert!(stmt.contains("\\lambda_2 \\ge \\alpha / n^2"), "{stmt}");
        assert_eq!(pkt["packet"]["ask"]["kind"], expected_mode);
        if expected_mode == "solve" {
            let desc = pkt["packet"]["ask"]["fields"]["target"]["description"].as_str().unwrap();
            assert!(!desc.contains("\\begin{theorem}") && !desc.contains("\\label{thm:gap}"), "{desc}");
            let (ho_st, ho_val, _) = post_json(port, &tok, &format!("/api/sessions/{sid}/handoff"), &raw);
            assert_eq!(ho_st, 201);
            assert_eq!(ho_val["receipt"]["quotes_dropped"], 0);
        } else {
            let idea = pkt["packet"]["ask"]["fields"]["idea_text"].as_str().unwrap();
            assert!(!idea.contains("\\begin{theorem}") && !idea.contains("\\label{thm:gap}") && !idea.contains("\\end{theorem}"), "{idea}");
        }
    }

    let (eq_st, eq_pkt, _) = post_json(port, &tok, &format!("/api/sessions/{sid}/investigation/handoff-packet"),
        &serde_json::to_vec(&json!({ "action": "derive_solve", "tag": eq_tag })).unwrap());
    assert_eq!(eq_st, 200);
    let eq_stmt = eq_pkt["packet"]["statement"]["text"].as_str().unwrap();
    // QA-58 + audit F21: an equation stays display math, now as a cleaned `$$ ... $$` block
    // (no `\label`, no alignment `&`) instead of the raw environment.
    assert!(eq_stmt.starts_with("$$") && eq_stmt.ends_with("$$"), "{eq_stmt}");
    assert!(eq_stmt.contains("\\lambda_2 = \\alpha / n^2") && !eq_stmt.contains("\\label"), "{eq_stmt}");
    srv.shutdown();
}

#[test]
fn qa42_sidetalk_stop_cancels_in_flight_and_open_checks_budget_and_concurrency() {
    let dir = tempfile::tempdir().unwrap();
    let srv = start_desktop_server(test_cfg(dir.path(), None, None, None)).unwrap();
    let (port, tok) = (srv.info.port, srv.info.token.clone());
    let tok_hdr = ("X-ReSearch-Token", tok.as_str());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_base = format!("http://{}", listener.local_addr().unwrap());
    let (hit_tx, hit_rx) = mpsc::channel();
    let release = Arc::new(AtomicBool::new(false));
    let rel_srv = Arc::clone(&release);
    let mock_handle = std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let mut cl = 0usize;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() { break; }
                if let Some((k, v)) = h.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") { cl = v.trim().parse().unwrap_or(0); }
                }
            }
            let mut body = vec![0u8; cl];
            let _ = reader.read_exact(&mut body);
            let _ = hit_tx.send(());
            for _ in 0..100 {
                if rel_srv.load(Ordering::Acquire) { break; }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    });

    assert_eq!(raw_http(port, "PUT", "/api/settings/providers", &[tok_hdr, ("Content-Type", "application/json")],
        &serde_json::to_vec(&json!({ "keys": { "openai": "sk-test-qa42-0001" }, "base_urls": { "openai": mock_base } })).unwrap()).0, 200);
    let sid = create_session(port, &tok, "research", "QA-42 Sidetalk");
    Ledger::open(dir.path()).unwrap().append(&sid, "session.start", 1, &json!({ "prompt": "P" })).unwrap();

    let (tok_bg, sid_bg) = (tok.clone(), sid.clone());
    let st_handle = std::thread::spawn(move || post_json(port, &tok_bg, &format!("/api/sessions/{sid_bg}/sidetalk"),
        br#"{"question":"Explain","provider":"openai","model":"gpt-4.1-mini"}"#));
    hit_rx.recv_timeout(Duration::from_secs(5)).expect("sidetalk hit mock");
    let (stop_st, _, stop_raw) = post_json(port, &tok, &format!("/api/sessions/{sid}/stop"), b"");
    assert_eq!(stop_st, 200, "stop returned {}: {}", stop_st, String::from_utf8_lossy(&stop_raw));
    let (side_st, _, _) = st_handle.join().unwrap();
    assert_ne!(side_st, 200);
    release.store(true, Ordering::Release);
    let _ = mock_handle.join();
    assert_eq!(post_json(port, &tok, &format!("/api/sessions/{sid}/stop"), b"").0, 409);

    let lib_sid = create_session(port, &tok, "investigate", "QA-42 Budget");
    let ledger = Ledger::open(dir.path()).unwrap();
    for i in 1..=DEFAULT_FETCH_LIMIT {
        ledger.append(&lib_sid, "source.ingested", 1, &json!({
            "source_id": format!("ext-{i}"), "origin": format!("https://arxiv.org/e-print/2601.000{i:02}"), "raw_blob": format!("{i:064x}"),
        })).unwrap();
    }
    let key = PaperKey::parse("arxiv:2601.00088").unwrap();
    let blob_sha = ledger.put_blob(TEX_DOC).unwrap();
    let lib = Library::open(dir.path()).unwrap();
    lib.upsert_paper(&PaperRecord {
        key: key.clone(), ids: LibraryIds { arxiv: Some("2601.00088".into()), ..Default::default() },
        title: "Cached".into(), authors: vec![], year: Some(2026), abstract_text: String::new(),
        bibtex: String::new(), flags: PaperFlags::default(), first_seen_ms: 1, last_seen_ms: 1,
    }).unwrap();
    lib.upsert_fulltext(&FulltextRecord {
        key, version: Some("v1".into()), raw_blob: Some(blob_sha), format: "tex".into(),
        bytes: TEX_DOC.len() as u64, origin: "library".into(), fetched_ms: 1,
        file_path: None, file_size: None, file_mtime_ms: None, file_sha256: None,
    }).unwrap();
    let (lib_st, _, lib_raw) = post_json(port, &tok, &format!("/api/sessions/{lib_sid}/investigation/open"), br#"{"library_key":"arxiv:2601.00088"}"#);
    assert_eq!(lib_st, 429, "expected 429 budget refusal: {}", String::from_utf8_lossy(&lib_raw));
    assert_eq!(fetched_sources(&ledger.read_session(&lib_sid).unwrap()), DEFAULT_FETCH_LIMIT);
    srv.shutdown();

    let d2 = tempfile::tempdir().unwrap();
    let race_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let race_port = race_l.local_addr().unwrap().port();
    let (r_hit_tx, r_hit_rx) = mpsc::channel();
    let r_rel = Arc::new(AtomicBool::new(false));
    let r_rel_srv = Arc::clone(&r_rel);
    let r_srv = std::thread::spawn(move || {
        if let Ok((mut s, _)) = race_l.accept() {
            let _ = s.read(&mut [0u8; 1024]);
            let _ = r_hit_tx.send(());
            for _ in 0..100 {
                if r_rel_srv.load(Ordering::Acquire) { break; }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let cfg = test_cfg(d2.path(), None, None, Some(&format!("http://127.0.0.1:{race_port}")));
    let chatgpt = ChatGptHub::new(&cfg).unwrap();
    let st = DesktopState::new(cfg, AuthGuard::new(0).unwrap(), Arc::new(SseHub::new()), chatgpt);
    st.open_ledger().unwrap().append("s-race", "investigation.started", 1, &json!({})).unwrap();
    let gate = Arc::new(NetRateGate::new(Arc::new(FakeRateClock::new())));
    let first = start_open_job_with_gate(&st, "s-race", &json!({ "arxiv_id": "2601.00099" }), Some(Arc::clone(&gate))).unwrap();
    r_hit_rx.recv_timeout(Duration::from_secs(5)).expect("open hit mock");
    let second_err = start_open_job_with_gate(&st, "s-race", &json!({ "arxiv_id": "2601.00099" }), Some(Arc::clone(&gate))).unwrap_err();
    assert_eq!(second_err.0, 409, "concurrent open must fail with 409: {second_err:?}");
    r_rel.store(true, Ordering::Release);
    let _ = wait_for_open_job("s-race", &first.job_id, Duration::from_secs(5));
    let _ = r_srv.join();
    let third = start_open_job_with_gate(&st, "s-race", &json!({ "arxiv_id": "2601.00099" }), Some(gate));
    assert!(third.is_ok(), "in-flight guard must release after job finishes: {third:?}");
    if let Ok(job) = third { let _ = wait_for_open_job("s-race", &job.job_id, Duration::from_secs(5)); }
}
