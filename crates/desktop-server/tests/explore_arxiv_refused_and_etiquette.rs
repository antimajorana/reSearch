//! Integration tests for M8 (Explore HTTP 403 refusal wording in `scope_summary`) and
//! M9 (Explore per-batch 403 circuit breaker stopping repeated arXiv requests).

use desktop_server::idea::{run_first_search_with_gate_and_config, IdeaStatement};
use desktop_server::idea_view;
use ledger::Ledger;
use research_tools::idea_queries::{PlannedQuery, QueryOrigin, QueryService};
use research_tools::lit_providers::ProviderConfig;
use research_tools::net_rate::{FakeRateClock, NetRateGate, RateBucket, Service};
use research_tools::LiteratureEndpoints;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn m8_where_i_looked_scope_summary_reports_arxiv_http_403_refusal_not_no_answer() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-m8-403-scope";
    ledger.append_with_hash(sid, "idea.started", 1, &json!({})).unwrap();
    ledger
        .append_with_hash(
            sid,
            "idea.stated",
            1,
            &json!({
                "rev": 1,
                "text": "Ground-state degeneracy of the toric code on genus-g surfaces",
                "text_sha256": "a".repeat(64),
                "fields": ["quant-ph"],
                "seeds": [],
                "author": "user"
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "idea.search_planned",
            1,
            &json!({
                "round": 1,
                "offline": false,
                "queries": [
                    { "qid": "q-1", "provider": "arxiv", "q": "all:\"toric code\"" },
                    { "qid": "q-2", "provider": "inspire", "q": "\"toric code\"" },
                    { "qid": "q-3", "provider": "arxiv", "q": "all:\"ground state degeneracy\"" },
                    { "qid": "q-4", "provider": "inspire", "q": "\"ground state degeneracy\"" },
                    { "qid": "q-5", "provider": "arxiv", "q": "all:\"anyons\"" },
                    { "qid": "q-6", "provider": "inspire", "q": "\"anyons\"" }
                ]
            }),
        )
        .unwrap();
    ledger
        .append_with_hash(
            sid,
            "idea.search_finished",
            1,
            &json!({
                "round": 1,
                "offline": false,
                "queries": [
                    { "qid": "q-1", "provider": "arxiv", "q": "all:\"toric code\"", "status": "failed", "http_status": 403, "count": 0, "error": "HTTP 403 from `arxiv`: 403 Forbidden" },
                    { "qid": "q-2", "provider": "inspire", "q": "\"toric code\"", "status": "ok", "http_status": 200, "count": 4, "error": null },
                    { "qid": "q-3", "provider": "arxiv", "q": "all:\"ground state degeneracy\"", "status": "failed", "http_status": 403, "count": 0, "error": "HTTP 403 from `arxiv`: 403 Forbidden" },
                    { "qid": "q-4", "provider": "inspire", "q": "\"ground state degeneracy\"", "status": "ok", "http_status": 200, "count": 3, "error": null },
                    { "qid": "q-5", "provider": "arxiv", "q": "all:\"anyons\"", "status": "failed", "http_status": 403, "count": 0, "error": "HTTP 403 from `arxiv`: 403 Forbidden" },
                    { "qid": "q-6", "provider": "inspire", "q": "\"anyons\"", "status": "ok", "http_status": 200, "count": 5, "error": null }
                ]
            }),
        )
        .unwrap();

    let events = ledger.read_session(sid).unwrap();
    let view = idea_view::view(&events, false);
    let where_looked = &view["where_i_looked"];
    let scope = where_looked["scope_summary"].as_str().unwrap_or("");
    assert!(
        scope.contains("arXiv: refused (HTTP 403 on 3 queries)") && scope.contains("retry later"),
        "expected HTTP 403 refusal in scope_summary, got: {scope}"
    );
    assert!(!scope.contains("no answer"), "scope_summary must not say 'no answer': {scope}");
    let arxiv_prov = where_looked["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "arxiv")
        .expect("arxiv provider row");
    let prov_sum = arxiv_prov["summary"].as_str().unwrap_or("");
    assert!(prov_sum.contains("arXiv: refused (HTTP 403 on 3 queries)"), "{prov_sum}");
}

#[test]
fn m9_explore_search_circuit_breaker_stops_after_first_arxiv_403() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let arxiv_hits = Arc::new(AtomicUsize::new(0));
    let inspire_hits = Arc::new(AtomicUsize::new(0));
    let ax = Arc::clone(&arxiv_hits);
    let ins = Arc::clone(&inspire_hits);

    let server = std::thread::spawn(move || {
        // Expect at most 2 HTTP requests: 1 arXiv (403) + 1 INSPIRE (200).
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            if first.contains("/api/query") {
                ax.fetch_add(1, Ordering::SeqCst);
                let body = "403 Forbidden";
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            } else {
                ins.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"hits":{"total":1,"hits":[{"id":"123","metadata":{"titles":[{"title":"Toric code"}],"authors":[{"full_name":"Kitaev, A."}],"arxiv_eprints":[{"value":"quant-ph/9707021"}]}}]}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
            let _ = stream.flush();
        }
    });

    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    let sid = "s-m9-circuit";
    ledger.append_with_hash(sid, "idea.started", 1, &json!({})).unwrap();
    let stmt = IdeaStatement {
        rev: 1,
        text: "Toric code ground-state degeneracy".into(),
        text_sha256: "b".repeat(64),
        fields: vec!["quant-ph".into()],
        seeds: vec![],
        author: "user".into(),
    };
    let planned = vec![
        PlannedQuery { qid: "q-1".into(), provider: QueryService::Arxiv, q: "all:\"toric code\"".into(), label: "arXiv 1".into(), origin: QueryOrigin::Exact },
        PlannedQuery { qid: "q-2".into(), provider: QueryService::Inspire, q: "\"toric code\"".into(), label: "INSPIRE 1".into(), origin: QueryOrigin::Exact },
        PlannedQuery { qid: "q-3".into(), provider: QueryService::Arxiv, q: "all:\"ground state degeneracy\"".into(), label: "arXiv 2".into(), origin: QueryOrigin::OtherNames },
        PlannedQuery { qid: "q-5".into(), provider: QueryService::Arxiv, q: "all:\"anyons\"".into(), label: "arXiv 3".into(), origin: QueryOrigin::OtherNames },
    ];
    let endpoints = LiteratureEndpoints::loopback_mock(&format!("http://{addr}"));
    let gate = NetRateGate::new(Arc::new(FakeRateClock::new()));
    let mut progress: Vec<(String, Value)> = Vec::new();
    let cands = run_first_search_with_gate_and_config(
        tmp.path(),
        &endpoints,
        &ledger,
        sid,
        &stmt,
        &planned,
        false,
        &gate,
        &ProviderConfig::default(),
        None,
        |k, v| progress.push((k.to_string(), v)),
    )
    .unwrap();
    let _ = server.join();

    assert_eq!(arxiv_hits.load(Ordering::SeqCst), 1, "mock must receive exactly 1 arXiv request");
    assert_eq!(inspire_hits.load(Ordering::SeqCst), 1, "INSPIRE query must still run");
    assert_eq!(gate.acquired_count(&RateBucket::Service(Service::Arxiv)), 1);
    assert!(!cands.is_empty(), "INSPIRE candidate must still be returned");

    let events = ledger.read_session(sid).unwrap();
    let finished = events.iter().rev().find(|e| e.kind == "idea.search_finished").unwrap();
    let rows = finished.payload["queries"].as_array().unwrap();
    for skipped_qid in ["q-3", "q-5"] {
        let row = rows.iter().find(|r| r["qid"] == skipped_qid).expect("skipped query outcome");
        assert_eq!(row["status"], "failed");
        assert_eq!(row["http_status"], 403);
        assert_eq!(row["sent"], false);
        assert!(
            row["error"].as_str().unwrap_or("").starts_with("not sent:"),
            "expected 'not sent:' on {skipped_qid}, got: {row}"
        );
    }
}
