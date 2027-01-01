//! Integration tests for unified model catalog grouping, Settings -> Models persistence,
//! offline bundled fallbacks, Solve `model_connected` across CLI routes, and
//! `POST /api/sessions/{id}/solve/continue` dispatching `claude-cli` / `antigravity`.

#[cfg(windows)]
mod cli_support;
mod common;

#[cfg(windows)]
use cli_route::core_tools::core_tool_set_for_profile;
use cli_route::testkit::FakeCli;
#[cfg(windows)]
use cli_support::{agy_init, agy_result, agy_step, clear_agy_env_auth, clear_env_auth};
use common::{raw_http, test_cfg};
use desktop_server::model_catalog;
use desktop_server::start_desktop_server;
#[cfg(windows)]
use ledger::Ledger;
#[cfg(windows)]
use research_tools::tool_profile::PROFILE_SOLVE_V1;
#[cfg(windows)]
use research_tools::ResearchEnv;
use serde_json::{json, Value};
#[cfg(windows)]
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct MockApi {
    base: String,
}

impl MockApi {
    fn start(path: &'static str, status: u16, body: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let payload = body.to_string().into_bytes();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (st, bytes): (u16, &[u8]) = if target.split('?').next() == Some(path) {
                    (status, &payload)
                } else {
                    (404, b"{}")
                };
                let mut s = stream;
                let head = format!(
                    "HTTP/1.1 {st} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(bytes);
                let _ = s.flush();
            }
        });
        Self { base }
    }
}

fn closed_base() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", l.local_addr().unwrap())
}

fn parse_body(raw: &[u8]) -> Value {
    serde_json::from_slice(raw).unwrap_or_else(|e| {
        panic!("invalid JSON body ({e}): {}", String::from_utf8_lossy(raw))
    })
}

#[test]
fn models_api_catalog_grouping_fallback_and_picker_settings_persistence() {
    let tmp = TempDir::new().unwrap();
    let anthropic = MockApi::start(
        "/v1/models",
        200,
        json!({
            "data": [
                { "id": "claude-fable-5-2", "display_name": "Claude Fable 5.2" },
                { "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" },
                { "id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5" },
                { "id": "claude-sonnet-4-6", "display_name": "Claude Sonnet 4.6" },
                { "id": "claude-haiku-4-5", "display_name": "Claude Haiku 4.5" }
            ]
        }),
    );
    let openai = MockApi::start("/v1/models", 500, json!({ "error": "down" }));
    let closed = closed_base();

    let fake_cli = FakeCli::new(tmp.path(), "claude-version");
    fake_cli.script(&[]);
    let mut cfg = test_cfg(tmp.path(), None, None, None);
    cfg.claude_exe = Some(fake_cli.exe.clone());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let hdrs = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let (st, _, raw) = raw_http(
        port,
        "PUT",
        "/api/settings/providers",
        &hdrs,
        serde_json::to_vec(&json!({
            "keys": { "anthropic": "sk-ant-test-1", "openai": "sk-openai-test-1" },
            "base_urls": { "anthropic": anthropic.base, "openai": openai.base, "ollama": closed },
            "model_picker": {
                "show_older": true,
                "enabled": { "anthropic::claude-haiku-4-5": false }
            }
        }))
        .unwrap()
        .as_slice(),
    );
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    let (st, _, raw) = raw_http(port, "GET", "/api/models?refresh=1", &hdrs, b"");
    assert_eq!(st, 200);
    let models = parse_body(&raw);
    assert_eq!(models["cache_ttl_s"], 600);
    assert_eq!(models["picker_settings"]["show_older"], true);
    assert_eq!(models["picker_settings"]["enabled"]["anthropic::claude-haiku-4-5"], false);

    let providers = models["providers"].as_array().unwrap();
    let ant = providers.iter().find(|p| p["id"] == "anthropic").unwrap();
    assert_eq!(ant["short_label"], "Anthropic");
    let cat = ant["catalog"].as_array().unwrap();
    let s55 = cat.iter().find(|e| e["id"] == "claude-sonnet-5-5").unwrap();
    let s46 = cat.iter().find(|e| e["id"] == "claude-sonnet-4-6").unwrap();
    assert_eq!(s55["is_latest"], true);
    assert_eq!(s46["is_latest"], false);
    assert_eq!(s55["label"], "Sonnet 5.5");

    // Failing OpenAI mock falls back cleanly to bundled models with valid catalog.
    let oai = providers.iter().find(|p| p["id"] == "openai").unwrap();
    assert_eq!(oai["source"], "fallback");
    assert!(!oai["catalog"].as_array().unwrap().is_empty());

    // claude-cli group appears with catalog metadata.
    assert!(providers.iter().any(|p| p["id"] == "claude-cli" && !p["catalog"].as_array().unwrap().is_empty()));

    // Persistence across server restart.
    srv.shutdown();
    let srv2 = start_desktop_server(test_cfg(tmp.path(), None, None, None)).unwrap();
    let hdrs2 = [("X-ReSearch-Token", srv2.info.token.as_str())];
    let (st, _, raw) = raw_http(srv2.addr.port(), "GET", "/api/settings/providers", &hdrs2, b"");
    assert_eq!(st, 200);
    let settings = parse_body(&raw);
    assert_eq!(settings["model_picker"]["show_older"], true);
    assert_eq!(settings["model_picker"]["enabled"]["anthropic::claude-haiku-4-5"], false);
    srv2.shutdown();
}

#[test]
fn antigravity_catalog_collapses_effort_slugs_and_models_ttls() {
    let sample_models = vec![
        ("gemini-4-neon-medium".into(), "Gemini 4 Neon (Medium)".into(), None, false),
        ("gemini-4-neon-high".into(), "Gemini 4 Neon (High)".into(), None, false),
        ("gemini-4-neon-xhigh".into(), "Gemini 4 Neon (Extra High)".into(), None, false),
        ("gemini-3.8-flash-medium".into(), "Gemini 3.8 Flash (Medium)".into(), None, true),
    ];
    let cat = desktop_server::model_catalog_families::build_provider_catalog("antigravity", &sample_models);
    assert_eq!(cat.len(), 2);
    let neon = &cat[0];
    assert_eq!(neon["label"], "Gemini 4 Neon");
    assert_eq!(neon["id"], "gemini-4-neon-medium");
    assert_eq!(neon["default_effort"], "medium");
    assert_eq!(neon["effort_models"]["xhigh"], "gemini-4-neon-xhigh");
    let effs: Vec<&str> = neon["efforts"].as_array().unwrap().iter().filter_map(|e| e["id"].as_str()).collect();
    assert_eq!(effs, ["medium", "high", "xhigh"]);
    assert_eq!(model_catalog::CACHE_TTL.as_secs(), 600);
}

#[cfg(windows)]
#[test]
fn solve_recognizes_cli_connected_model_and_continue_dispatches_claude_cli_turn() {
    clear_env_auth();
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let fake = FakeCli::new(tmp.path(), "solve-cli-cont");

    let mut cfg = test_cfg(&data, None, None, None);
    cfg.claude_exe = Some(fake.exe.clone());
    cfg.core_exe = Some(fake.exe.clone());
    cfg.connection_env = Some(BTreeMap::new());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let hdrs = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let sid = "s-cli-solve-cont";
    let (st, _, raw) = raw_http(
        port,
        "POST",
        "/api/sessions",
        &hdrs,
        serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap().as_slice(),
    );
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    // Only claude-cli is available -> solve/view must report model_connected == true!
    let (st, _, raw) = raw_http(port, "GET", &format!("/api/sessions/{sid}/solve/view"), &hdrs, b"");
    assert_eq!(st, 200);
    let view = parse_body(&raw);
    assert_eq!(view["model_connected"], true, "claude-cli must mark Solve as connected: {view}");

    let tools: Vec<String> = core_tool_set_for_profile(Arc::new(ResearchEnv::new(&data)), PROFILE_SOLVE_V1)
        .unwrap()
        .defs
        .iter()
        .map(|d| format!("mcp__core__{}", d.id))
        .collect();
    fake.script(&[
        json!({
            "type": "system", "subtype": "init", "tools": tools,
            "mcp_servers": [{ "name": "core", "status": "connected" }],
            "model": "claude-sonnet", "claude_code_version": "2.1.318",
            "apiKeySource": "none", "session_id": "cli-cont-1"
        }).to_string(),
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Derived on CLI." }] } }).to_string(),
        json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Derived on CLI.", "num_turns": 1, "duration_ms": 5 }).to_string(),
    ]);

    // Check connected Claude CLI verifier is accepted in roles.verifier via prefill (`#22`).
    let (st, _, raw) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/prefill"),
        &hdrs,
        serde_json::to_vec(&json!({
            "statement": "Compute $1+1$",
            "solver": { "provider": "claude-cli", "model": "sonnet" },
            "verifier": { "provider": "claude-cli", "model": "haiku" }
        }))
        .unwrap()
        .as_slice(),
    );
    assert_eq!(st, 200);
    let prefill = parse_body(&raw);
    assert_eq!(prefill["cli_review"]["on_cli_route"], true);
    assert_eq!(prefill["cli_review"]["cli_helper_rejected"], false);
    assert_eq!(prefill["cli_review"]["automatic_review_available"], true);
    assert_eq!(prefill["cli_review"]["verifier_transport"], "claude_cli");
    assert_eq!(prefill["cli_review"]["s14_verifier_loop_ready"], true);
    assert_eq!(prefill["cli_review"]["verifier"]["provider"], "claude-cli");
    assert_eq!(prefill["cli_review"]["notice"], Value::Null);

    // Save Solve setup targeting claude-cli solver with reasoning_effort = xhigh.
    let (st, _, raw) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/setup"),
        &hdrs,
        serde_json::to_vec(&json!({
            "statement": "Compute $1+1$",
            "task_kind": "calculate",
            "target": { "description": "2", "form": "closed_form" },
            "done": [],
            "conventions": "",
            "symbols": [],
            "dimensions": {},
            "assumptions": [],
            "roles": {
                "solver": { "provider": "claude-cli", "model": "sonnet" },
                "verifier": { "provider": "", "model": "" }
            },
            "budgets": {
                "max_model_calls": 60,
                "max_wall_minutes": 30,
                "max_model_calls_per_leg": 48,
                "max_review_loops": 6,
                "max_gate_bounces": 3
            },
            "review": "prose_only",
            "tool_profile": "solve/1",
            "ask_before_running": false,
            "reasoning_effort": "xhigh"
        }))
        .unwrap()
        .as_slice(),
    );
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    // Reloading session & solve/view must expose setup.reasoning_effort ("xhigh").
    let (st_get, _, raw_get) = raw_http(port, "GET", &format!("/api/sessions/{sid}"), &hdrs, b"");
    assert_eq!(st_get, 200);
    let reloaded = parse_body(&raw_get);
    assert_eq!(reloaded["solve"]["setup"]["reasoning_effort"], "xhigh");

    // Resetting effort back to Default (null) clears meta.reasoning_effort and view setup.reasoning_effort.
    let (st_rst, _, raw_rst) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/setup"),
        &hdrs,
        serde_json::to_vec(&json!({
            "statement": "Compute $1+1$",
            "task_kind": "calculate",
            "target": { "description": "2", "form": "closed_form" },
            "done": [],
            "conventions": "",
            "symbols": [],
            "dimensions": {},
            "assumptions": [],
            "roles": {
                "solver": { "provider": "claude-cli", "model": "sonnet" },
                "verifier": { "provider": "", "model": "" }
            },
            "budgets": {
                "max_model_calls": 60,
                "max_wall_minutes": 30,
                "max_model_calls_per_leg": 48,
                "max_review_loops": 6,
                "max_gate_bounces": 3
            },
            "review": "prose_only",
            "tool_profile": "solve/1",
            "ask_before_running": false,
            "reasoning_effort": null
        }))
        .unwrap()
        .as_slice(),
    );
    assert_eq!(st_rst, 200, "{}", String::from_utf8_lossy(&raw_rst));
    assert!(parse_body(&raw_rst)["view"]["setup"]["reasoning_effort"].is_null());

    // Restore xhigh before dispatching FakeCli turn to verify --effort xhigh forwarding.
    let (st_back, _, _) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/setup"),
        &hdrs,
        serde_json::to_vec(&json!({
            "statement": "Compute $1+1$",
            "task_kind": "calculate",
            "target": { "description": "2", "form": "closed_form" },
            "done": [],
            "conventions": "",
            "symbols": [],
            "dimensions": {},
            "assumptions": [],
            "roles": {
                "solver": { "provider": "claude-cli", "model": "sonnet" },
                "verifier": { "provider": "", "model": "" }
            },
            "budgets": {
                "max_model_calls": 60,
                "max_wall_minutes": 30,
                "max_model_calls_per_leg": 48,
                "max_review_loops": 6,
                "max_gate_bounces": 3
            },
            "review": "prose_only",
            "tool_profile": "solve/1",
            "ask_before_running": false,
            "reasoning_effort": "xhigh"
        }))
        .unwrap()
        .as_slice(),
    );
    assert_eq!(st_back, 200);

    // POST /solve/continue must accept claude-cli with HTTP 202 and spawn FakeCli turn!
    let (st, _, raw) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/continue"),
        &hdrs,
        b"{}",
    );
    assert_eq!(st, 202, "expected 202 from CLI solve/continue, got: {}", String::from_utf8_lossy(&raw));

    let ledger = Ledger::open(&data).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if ledger.read_session(sid).unwrap().iter().any(|e| e.kind == "session.end" || e.kind == "session.abort") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let evs = ledger.read_session(sid).unwrap();
    assert!(evs.iter().any(|e| e.kind == "session.end"), "expected session.end in {evs:#?}");
    assert!(!evs.iter().any(|e| e.kind == "session.abort"), "unexpected session.abort in {evs:#?}");
    let argv = fake.argv().expect("fake CLI argv recorded");
    assert!(argv.iter().any(|a| a == "--effort") && argv.iter().any(|a| a == "xhigh"), "expected --effort xhigh in {argv:?}");

    srv.shutdown();
}

#[cfg(windows)]
#[test]
fn solve_antigravity_setup_and_continue_dispatches_agy_cli_turn() {
    clear_agy_env_auth();
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let fake = FakeCli::new_agy(tmp.path(), "agy");
    fake.write("version.txt", "1.5.14");
    fake.write("models.txt", include_str!("../../cli-route/fixtures/agy_models_1_5_13.txt"));

    let mut cfg = test_cfg(&data, None, Some("http://127.0.0.1:9".into()), None);
    cfg.agy_exe = Some(fake.exe.clone());
    cfg.core_exe = Some(fake.exe.clone());
    cfg.connection_env = Some(BTreeMap::new());
    let srv = start_desktop_server(cfg).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());
    let hdrs = [("X-ReSearch-Token", tok.as_str()), ("Content-Type", "application/json")];

    let sid = "s-solve-agy-cont";
    let (st, _, raw) = raw_http(
        port,
        "POST",
        "/api/sessions",
        &hdrs,
        serde_json::to_vec(&json!({ "id": sid, "mode": "solve" })).unwrap().as_slice(),
    );
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    let mut tools = vec!["run_command".to_string(), "view_file".to_string(), "call_mcp_tool".to_string()];
    let solve_tools = core_tool_set_for_profile(Arc::new(ResearchEnv::new(&data)), PROFILE_SOLVE_V1).unwrap();
    tools.extend(solve_tools.defs.iter().map(|d| format!("mcp_core_{}", d.id)));
    fake.script(&[
        agy_init(&tools, "request-review"),
        agy_step(1, "DONE", "agent_response", json!({ "text_delta": "Antigravity solved it." })),
        agy_result("SUCCESS", "Antigravity solved it."),
    ]);

    let (st, _, raw) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/setup"),
        &hdrs,
        serde_json::to_vec(&json!({
            "statement": "Compute $2+2$",
            "task_kind": "calculate",
            "target": { "description": "4", "form": "closed_form" },
            "done": [],
            "conventions": "",
            "symbols": [],
            "dimensions": {},
            "assumptions": [],
            "roles": {
                "solver": { "provider": "antigravity", "model": "gemini-4-neon-low" },
                "verifier": { "provider": "", "model": "" }
            },
            "budgets": {
                "max_model_calls": 60,
                "max_wall_minutes": 30,
                "max_model_calls_per_leg": 48,
                "max_review_loops": 6,
                "max_gate_bounces": 3
            },
            "review": "prose_only",
            "tool_profile": "solve/1",
            "ask_before_running": false,
            "reasoning_effort": "low"
        }))
        .unwrap()
        .as_slice(),
    );
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&raw));

    let (st, _, raw) = raw_http(port, "POST", &format!("/api/sessions/{sid}/solve/continue"), &hdrs, b"{}");
    assert_eq!(st, 202, "expected 202 from antigravity solve/continue: {}", String::from_utf8_lossy(&raw));

    let ledger = Ledger::open(&data).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if ledger.read_session(sid).unwrap().iter().any(|e| e.kind == "session.end" || e.kind == "session.abort") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let evs = ledger.read_session(sid).unwrap();
    assert!(evs.iter().any(|e| e.kind == "session.end"), "expected session.end in {evs:#?}");
    assert!(!evs.iter().any(|e| e.kind == "session.abort"), "unexpected session.abort in {evs:#?}");
    let argv = fake.argv().expect("fake agy argv recorded");
    assert!(argv.windows(2).any(|w| w == ["--model", "gemini-4-neon-low"]), "expected --model gemini-4-neon-low in {argv:?}");

    // `#20`: saved legacy Antigravity variant slug keeps exact effort when unset and re-resolves when effort changes;
    // bare family IDs also resolve cleanly for assigned CLI verifiers once the catalog is warm.
    let (st_m, _, raw_m) = raw_http(port, "GET", "/api/models", &hdrs, b"");
    assert_eq!(st_m, 200, "{}", String::from_utf8_lossy(&raw_m));
    let (_, _, raw_pf) = raw_http(
        port,
        "POST",
        &format!("/api/sessions/{sid}/solve/prefill"),
        &hdrs,
        serde_json::to_vec(&json!({
            "statement": "Compute $2+2$",
            "solver": { "provider": "antigravity", "model": "gemini-4-neon-low" },
            "verifier": { "provider": "antigravity", "model": "gemini-4-neon" }
        }))
        .unwrap()
        .as_slice(),
    );
    let pf_val = parse_body(&raw_pf);
    assert_ne!(pf_val["cli_review"]["verifier"]["model"], "gemini-4-neon", "bare family must resolve to effort variant: {pf_val}");
    assert!(
        pf_val["cli_review"]["verifier"]["model"].as_str().is_some_and(|m| m.starts_with("gemini-4-neon-")),
        "expected resolved gemini-4-neon-<effort> verifier model: {pf_val}"
    );

    let mut research_tools = vec!["run_command".to_string(), "view_file".to_string(), "call_mcp_tool".to_string()];
    research_tools.extend(cli_support::agy_expected_tools(&data));
    for (req_suffix, req_effort, expected_model) in [
        ("unset", None, "gemini-4-neon-high"),
        ("override", Some("low"), "gemini-4-neon-low"),
    ] {
        let sid_msg = format!("s-agy-legacy-{req_suffix}");
        let (st_c, _, raw_c) = raw_http(
            port,
            "POST",
            "/api/sessions",
            &hdrs,
            serde_json::to_vec(&json!({
                "id": sid_msg,
                "provider": "antigravity",
                "model": "gemini-4-neon-high"
            }))
            .unwrap()
            .as_slice(),
        );
        assert_eq!(st_c, 200, "{}", String::from_utf8_lossy(&raw_c));
        fake.script(&[
            agy_init(&research_tools, "request-review"),
            agy_step(1, "DONE", "agent_response", json!({ "text_delta": "Done." })),
            agy_result("SUCCESS", "Done."),
        ]);
        let mut msg_body = json!({
            "prompt": "Check $x^2$",
            "provider": "antigravity",
            "model": "gemini-4-neon-high"
        });
        if let Some(eff) = req_effort {
            msg_body["reasoning_effort"] = json!(eff);
        }
        let (st_send, _, raw_send) = raw_http(
            port,
            "POST",
            &format!("/api/sessions/{sid_msg}/messages"),
            &hdrs,
            serde_json::to_vec(&msg_body).unwrap().as_slice(),
        );
        assert_eq!(st_send, 202, "{}", String::from_utf8_lossy(&raw_send));
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if ledger.read_session(&sid_msg).unwrap().iter().any(|e| e.kind == "session.end" || e.kind == "session.abort") {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let evs_msg = ledger.read_session(&sid_msg).unwrap();
        assert!(evs_msg.iter().any(|e| e.kind == "session.end"), "{req_suffix}: expected session.end in {evs_msg:#?}");
        let argv_msg = fake.argv().expect("fake agy argv for message turn");
        assert!(
            argv_msg.windows(2).any(|w| w == ["--model", expected_model]),
            "expected --model {expected_model} for {req_suffix} in {argv_msg:?}"
        );
        if let Some(eff) = req_effort {
            assert!(
                argv_msg.windows(2).any(|w| w == ["--effort", eff]),
                "expected --effort {eff} for {req_suffix} in {argv_msg:?}"
            );
        }
    }

    srv.shutdown();
}
