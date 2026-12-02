//! Integration tests for M9: arXiv paper lookup by ID falls back to `/abs/<id>` (and then INSPIRE)
//! when `/api/query` returns HTTP 403.

use ledger::Ledger;
use research_tools::arxiv::{run_arxiv_search_with_gate, ArxivSearchRequest};
use research_tools::net_rate::{FakeRateClock, NetRateGate};
use research_tools::paper_fetch::{fetch_with_gate, parse_paper_input, FetchOutcome, FetchWant};
use research_tools::{LiteratureEndpoints, ResearchEnv};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use tempfile::TempDir;

fn spawn_mock_server(abs_status: u16, count: usize) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        for _ in 0..count {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            let resp = if first.contains("/api/query") {
                "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: 13\r\nConnection: close\r\n\r\n403 Forbidden".to_string()
            } else if first.contains("/abs/") {
                if abs_status == 200 {
                    let html = r#"<!doctype html><html><head>
<meta name="citation_title" content="Fault-tolerant quantum computation by anyons" />
<meta name="citation_author" content="Kitaev, A. Yu." />
<meta name="citation_doi" content="10.1016/S0003-4916(02)00018-0" />
<meta name="citation_date" content="1997/07/09" />
<meta name="citation_arxiv_id" content="quant-ph/9707021" />
<meta name="citation_abstract" content="A two-dimensional quantum system with anyonic excitations." />
</head><body>[v1]</body></html>"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len())
                } else {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nContent-Length: 11\r\nConnection: close\r\n\r\nunavailable".to_string()
                }
            } else {
                let body = r#"{"hits":{"total":1,"hits":[{"id":"445643","metadata":{"titles":[{"title":"Fault-tolerant quantum computation by anyons (INSPIRE)"}],"authors":[{"full_name":"Kitaev, A. Yu."}],"arxiv_eprints":[{"value":"quant-ph/9707021"}],"abstracts":[{"value":"Anyonic excitations on a torus."}],"earliest_date":"1997-07-09"}}]}}"#;
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            };
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://{addr}"), handle)
}

#[test]
fn arxiv_id_lookup_falls_back_to_abs_page_when_api_query_returns_403() {
    let (base, server) = spawn_mock_server(200, 4);
    let tmp = TempDir::new().unwrap();
    let mut env = ResearchEnv::new(tmp.path());
    env.network_endpoints = LiteratureEndpoints::loopback_mock(&base).unwrap();
    let gate = NetRateGate::new(Arc::new(FakeRateClock::new()));

    // 1. paper_fetch Metadata lookup by arXiv ID
    let paper = parse_paper_input("quant-ph/9707021").unwrap();
    let outcome = fetch_with_gate(&env, &paper, FetchWant::Metadata, &gate).unwrap();
    match outcome {
        FetchOutcome::Metadata(meta) => {
            assert_eq!(meta.title, "Fault-tolerant quantum computation by anyons");
            assert_eq!(meta.authors, vec!["Kitaev, A. Yu."]);
            assert!(meta.abstract_text.contains("anyonic excitations"));
        }
        other => panic!("expected Metadata via /abs/ fallback, got {other:?}"),
    }

    // 2. arxiv_search tool lookup by arXiv ID
    let ledger = Ledger::open(tmp.path()).unwrap();
    let papers = run_arxiv_search_with_gate(
        &env,
        &ledger,
        "s-ax-fb",
        &ArxivSearchRequest {
            query: "quant-ph/9707021".into(),
            field: Some("id".into()),
            max_results: Some(1),
            include_source: Some(false),
            section_filter: None,
        },
        &gate,
    )
    .unwrap();
    assert_eq!(papers.len(), 1);
    assert_eq!(papers[0].title, "Fault-tolerant quantum computation by anyons");
    let _ = server.join();
}

#[test]
fn arxiv_id_lookup_falls_back_to_inspire_when_both_api_query_and_abs_fail() {
    let (base, server) = spawn_mock_server(503, 3);
    let tmp = TempDir::new().unwrap();
    let mut env = ResearchEnv::new(tmp.path());
    env.network_endpoints = LiteratureEndpoints::loopback_mock(&base).unwrap();
    let gate = NetRateGate::new(Arc::new(FakeRateClock::new()));

    let paper = parse_paper_input("quant-ph/9707021").unwrap();
    let outcome = fetch_with_gate(&env, &paper, FetchWant::Metadata, &gate).unwrap();
    match outcome {
        FetchOutcome::Metadata(meta) => {
            assert!(meta.title.contains("INSPIRE"), "got: {}", meta.title);
        }
        other => panic!("expected Metadata via INSPIRE fallback, got {other:?}"),
    }
    let _ = server.join();
}
