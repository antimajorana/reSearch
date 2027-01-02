//! End-to-end integration tests for Research tool parity (`explore_approaches`,
//! `lean_verify`, `external_cas_eval`, `mcp_ext__*`), clean turn resume, and
//! automatic cross-session project memory consolidation + `H4`-safe injection.

mod common;

use common::{raw_http, read_http_request, test_cfg};
use desktop_server::{start_desktop_server, RunningDesktopServer};
use ledger::Ledger;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct CapturingServer {
    base_url: String,
    captured: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CapturingServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (cap_bg, stop_bg) = (Arc::clone(&captured), Arc::clone(&stop));
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        if let Ok(req) = read_http_request(&mut stream) {
                            if let Ok(v) = serde_json::from_slice::<Value>(&req.body) {
                                cap_bg.lock().unwrap().push(v);
                            }
                            let resp_json = json!({
                                "id": "msg_parity",
                                "type": "message",
                                "role": "assistant",
                                "model": "claude-sonnet-4-6",
                                "content": [{ "type": "text", "text": "ok" }],
                                "stop_reason": "end_turn",
                                "usage": { "input_tokens": 12, "output_tokens": 4 }
                            })
                            .to_string();
                            let raw = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                resp_json.len(),
                                resp_json
                            );
                            let _ = stream.write_all(raw.as_bytes());
                            let _ = stream.flush();
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            captured,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for CapturingServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct Client {
    port: u16,
    tok: String,
}

impl Client {
    fn new(srv: &RunningDesktopServer) -> Self {
        Self { port: srv.addr.port(), tok: srv.info.token.clone() }
    }

    fn req(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value, String) {
        let hdr = [("X-ReSearch-Token", self.tok.as_str()), ("Content-Type", "application/json")];
        let bytes = body.map(|v| serde_json::to_vec(v).unwrap()).unwrap_or_default();
        let (st, _, raw) = raw_http(self.port, method, path, &hdr, &bytes);
        (st, serde_json::from_slice(&raw).unwrap_or(Value::Null), String::from_utf8_lossy(&raw).into_owned())
    }

    fn send_and_wait(&self, sid: &str, prompt: &str, min_msgs: usize) {
        let body = json!({
            "prompt": prompt,
            "provider": "anthropic",
            "model": "claude-sonnet-4-6",
            "verification_mode": false,
            "calculation_mode": false
        });
        let (st, _, raw) = self.req("POST", &format!("/api/sessions/{sid}/messages"), Some(&body));
        assert_eq!(st, 202, "{raw}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (gs, sv, graw) = self.req("GET", &format!("/api/sessions/{sid}"), None);
            assert_eq!(gs, 200, "GET session failed: {graw}");
            if let Some(abort) = sv["events"]
                .as_array()
                .and_then(|evs| evs.iter().rev().find(|e| e["kind"] == "session.abort"))
            {
                panic!("turn aborted unexpectedly: {abort}");
            }
            if sv["running"] == json!(false)
                && sv["messages"].as_array().is_some_and(|m| m.len() >= min_msgs)
            {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for turn: {sv}");
            thread::sleep(Duration::from_millis(25));
        }
    }
}

fn tree_entries(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let p = entry.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                out.push(format!("{rel}/"));
                walk(base, &p, out);
            } else {
                let len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                out.push(format!("{rel}:{len}"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn test_server(data_dir: &Path, api_base: &str) -> RunningDesktopServer {
    let mut cfg = test_cfg(data_dir, None, Some(api_base.to_string()), None);
    let mut env = BTreeMap::new();
    env.insert("ANTHROPIC_API_KEY".into(), "sk-test-parity".into());
    cfg.connection_env = Some(env);
    let srv = start_desktop_server(cfg).unwrap();
    let c = Client::new(&srv);
    let (st, _, raw) = c.req(
        "PUT",
        "/api/settings/providers",
        Some(&json!({ "keys": { "anthropic": "sk-test-parity" } })),
    );
    assert_eq!(st, 200, "failed to save test provider key: {raw}");
    srv
}

#[test]
fn research_turn_exposes_extended_and_mcp_tools_and_resumes_cleanly() {
    let tmp = TempDir::new().unwrap();
    let mock = CapturingServer::start();
    let srv = test_server(&tmp.path().join("data"), &mock.base_url);
    let c = Client::new(&srv);

    #[cfg(unix)]
    let has_mcp = {
        let mcp_py = tmp.path().join("mock_mcp.py");
        fs::write(
            &mcp_py,
            r#"import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    rid, m = req.get("id"), req.get("method", "")
    if m == "initialize":
        res = {"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"mock","version":"1"}}
    elif m == "tools/list":
        res = {"tools":[{"name":"ping_math","description":"test tool","inputSchema":{"type":"object","properties":{}}}]}
    elif m == "tools/call":
        res = {"content":[{"type":"text","text":"pong"}]}
    else:
        continue
    if rid is not None:
        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rid,"result":res}) + "\n")
        sys.stdout.flush()
"#,
        )
        .unwrap();
        let (st, saved, raw) = c.req(
            "POST",
            "/api/settings/mcp",
            Some(&json!({
                "servers": [{
                    "id": "mock",
                    "command": "python3",
                    "args": ["-u", mcp_py.to_string_lossy()],
                    "env_allowlist": []
                }]
            })),
        );
        assert_eq!(st, 200, "save mcp failed: {raw} {saved}");
        true
    };
    #[cfg(not(unix))]
    let has_mcp = false;

    let (st_s, s, raw) = c.req("POST", "/api/sessions", Some(&json!({})));
    assert_eq!(st_s, 200, "{raw}");
    let sid = s["id"].as_str().unwrap().to_string();

    c.send_and_wait(&sid, "First research turn.", 2);
    c.send_and_wait(&sid, "Second research turn resume.", 4);

    let reqs = mock.captured.lock().unwrap();
    assert!(reqs.len() >= 2, "expected at least 2 model calls, got {}", reqs.len());
    let tools: Vec<String> = reqs[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    for expected in ["explore_approaches", "lean_verify", "external_cas_eval"] {
        assert!(tools.iter().any(|t| t == expected), "missing `{expected}` in {tools:?}");
    }
    if has_mcp {
        assert!(
            tools.iter().any(|t| t == "mcp_ext__mock__ping_math"),
            "missing mcp_ext__mock__ping_math in {tools:?}"
        );
    }
    for forbidden in ["review_steps", "compute_blind"] {
        assert!(!tools.iter().any(|t| t == forbidden), "Solve-only `{forbidden}` leaked into Research: {tools:?}");
    }
}

#[test]
fn project_memory_auto_consolidates_and_injects_readonly_into_context() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let mock = CapturingServer::start();
    let srv = test_server(&data_dir, &mock.base_url);
    let c = Client::new(&srv);

    let (st_p, proj, raw_p) = c.req("POST", "/api/projects", Some(&json!({ "title": "Parity Project" })));
    assert_eq!(st_p, 201, "{raw_p}");
    let pid = proj["id"].as_str().unwrap().to_string();

    let (_, s1_v, _) = c.req("POST", "/api/sessions", Some(&json!({})));
    let s1 = s1_v["id"].as_str().unwrap().to_string();
    let (_, s2_v, _) = c.req("POST", "/api/sessions", Some(&json!({})));
    let s2 = s2_v["id"].as_str().unwrap().to_string();

    {
        let ledger = Ledger::open(&data_dir).unwrap();
        ledger
            .append_with_hash(
                &s1,
                "proof.entry",
                1,
                &json!({ "entry_id": "e1", "entry_type": "lemma", "summary": "Topological gap protects zero modes", "details": "d" }),
            )
            .unwrap();
        ledger
            .append_with_hash(&s1, "proof.verification", 1, &json!({ "entry_id": "e1", "verdict": "verified" }))
            .unwrap();
    }

    let (st_attach, _, raw_a) = c.req("PUT", &format!("/api/projects/{pid}/sessions/{s1}"), None);
    assert_eq!(st_attach, 200, "{raw_a}");

    let before_get = tree_entries(&data_dir);
    let (st_m1, m1, _) = c.req("GET", &format!("/api/projects/{pid}/memory"), None);
    assert_eq!((st_m1, m1["consolidated"].as_bool()), (200, Some(true)));
    assert_eq!(m1["memory_snapshot"]["accepted_claims"][0]["summary"].as_str(), Some("Topological gap protects zero modes"));
    assert_eq!(tree_entries(&data_dir), before_get, "H4: GET /api/projects/{{id}}/memory must be read-only");

    let (st_attach2, _, raw_a2) = c.req("PUT", &format!("/api/projects/{pid}/sessions/{s2}"), None);
    assert_eq!(st_attach2, 200, "{raw_a2}");

    {
        let ledger = Ledger::open(&data_dir).unwrap();
        ledger
            .append_with_hash(
                &s2,
                "solve.notebook",
                1,
                &json!({ "op": "save", "branch": 0, "id": 0, "entry": { "kind": "result", "text": "Edge spectrum confirmed in turn" } }),
            )
            .unwrap();
    }

    c.send_and_wait(&s2, "Continue project work.", 2);

    let captured_str = mock.captured.lock().unwrap()[0].to_string();
    assert!(captured_str.contains("consolidated_memory"), "expected consolidated_memory in project turn payload");
    assert!(captured_str.contains("Topological gap protects zero modes"), "expected prior session claim injected into turn");

    let (st_m2, m2, _) = c.req("GET", &format!("/api/projects/{pid}/memory"), None);
    assert_eq!((st_m2, m2["consolidated"].as_bool()), (200, Some(true)));
    let results = m2["memory_snapshot"]["notebook_results"].as_array().unwrap();
    assert!(
        results.iter().any(|n| n["text"].as_str() == Some("Edge spectrum confirmed in turn")),
        "expected turn completion auto-consolidation to include s2 notebook result: {results:?}"
    );
}

fn minimal_raster_pdf() -> Vec<u8> {
    let img = vec![0xFFu8, 0x00, 0x00, 0xFF];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offs = vec![0usize];
    let mut push_obj = |id: usize, body: &[u8]| {
        offs.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };
    push_obj(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    push_obj(3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 2 2] /Resources << /XObject << /Im1 4 0 R >> >> >>");
    let mut xobj = format!("<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n", img.len()).into_bytes();
    xobj.extend_from_slice(&img);
    xobj.extend_from_slice(b"\nendstream");
    push_obj(4, &xobj);
    let xref_off = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len()).as_bytes());
    for o in offs.iter().skip(1) {
        pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_off}\n%%EOF\n", offs.len()).as_bytes());
    pdf
}

#[test]
fn pdf_vision_renders_stored_raster_pdf_via_default_crop_provider() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let mock = CapturingServer::start();
    let mut cfg = test_cfg(&data_dir, None, Some(mock.base_url.clone()), None);
    cfg.port = 0;
    let srv = start_desktop_server(cfg).unwrap();
    let c = Client::new(&srv);
    let (st_k, _, raw_k) = c.req("PUT", "/api/settings/providers", Some(&json!({ "keys": { "anthropic": "sk-ant-test-key" } })));
    assert_eq!(st_k, 200, "{raw_k}");
    let (_, s_v, _) = c.req("POST", "/api/sessions", Some(&json!({})));
    let sid = s_v["id"].as_str().unwrap().to_string();
    {
        let ledger = Ledger::open(&data_dir).unwrap();
        let pdf_bytes = minimal_raster_pdf();
        let blob = ledger.put_blob(&pdf_bytes).unwrap();
        let text = b"E = m c^2\n";
        let primary_path = "scan1/scan.txt";
        let full_path = data_dir.join("sessions").join(&sid).join("sources").join(primary_path);
        fs::create_dir_all(full_path.parent().unwrap()).unwrap();
        fs::write(&full_path, text).unwrap();
        let file_sha = ledger::sha256_hex(text);
        ledger.append_with_hash(&sid, "source.ingested", 1, &json!({
            "source_id": "scan1", "origin": "upload:scan.pdf", "title": "Scan", "format": "pdf",
            "status": "ok", "bytes": pdf_bytes.len(), "raw_blob": blob,
            "primary_path": primary_path, "files": [primary_path],
            "files_sha256": { primary_path: file_sha },
            "page_count": 1, "pdf_pages": [{ "page": 1, "basis": "none", "first_line": 1, "last_line": 1 }],
            "pdf_page_lines": [[1, 1, 1]],
        })).unwrap();
    }
    let (st, res, raw) = c.req(
        "POST",
        &format!("/api/sessions/{sid}/sources/scan1/transcribe-equations"),
        Some(&json!({ "page": 1, "opt_in": true, "provider": "anthropic", "model": "claude-sonnet-4-6" })),
    );
    assert_eq!(st, 200, "{raw}");
    assert_eq!(res["crop_image_media_type"], "image/png");
    assert!(res["crop_image_base64"].as_str().is_some_and(|s| !s.is_empty()));
}

#[test]
fn solve_loop_auto_harvests_scratch_png_artifact_for_download() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let ws = tmp.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let sid = "s-auto-art";
    let art_dir = data_dir.join("sessions").join(sid).join("scratch").join("artifacts");
    fs::create_dir_all(&art_dir).unwrap();
    let png = research_tools::pdf_render::encode_grayscale_png(2, 2, &[0xFF, 0x80, 0x40, 0x00]).unwrap();
    fs::write(art_dir.join("plot.png"), &png).unwrap();
    {
        let ledger = Ledger::open(&data_dir).unwrap();
        ledger.append_with_hash(sid, "solve.started", 1, &json!({ "origin": "new" })).unwrap();
        let rep = research_tools::solve_artifacts::harvest_scratch_artifacts(
            &ledger, sid, &data_dir.join("sessions").join(sid).join("scratch"), "call-auto", None,
        ).unwrap();
        assert_eq!(rep.harvested.len(), 1);
    }
    let srv = start_desktop_server(test_cfg(&data_dir, Some(ws), None, None)).unwrap();
    let (st, hdrs, raw) = raw_http(
        srv.addr.port(), "GET", &format!("/api/sessions/{sid}/solve/artifacts/art-1"),
        &[("X-ReSearch-Token", srv.info.token.as_str())], b"",
    );
    assert_eq!(st, 200);
    assert!(hdrs.iter().any(|(k, v)| k == "content-type" && v == "image/png"));
    assert_eq!(raw, png);
}
