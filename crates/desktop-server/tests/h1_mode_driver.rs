//! H1 integration tests: compile-time `ModeDriver` table, static asset routing without
//! duplicates, precondition/route HTTP status & error parity, and cached H3/H4 view snapshots.

mod common;

use common::{raw_http, test_cfg};
use desktop_server::assets::{lookup_asset, CORE_ASSETS, EXTENDED_CORE_ASSETS};
use desktop_server::auth::AuthGuard;
use desktop_server::cli_turn_setup::{build_cli_prompt, core_env_for_profile, CORE_CHECK_TIMEOUT_ENV};
use desktop_server::mode_driver::{driver_for, MODE_DRIVERS};
use desktop_server::session_mode::api_mode_name;
use desktop_server::sse::SseHub;
use desktop_server::start_desktop_server;
use desktop_server::state::{now_ms, DesktopState, SessionMeta};
use ledger::{sha256_hex, Ledger};
use research_tools::ingest::{ingest_bytes, IngestRequest};
use research_tools::paper_key::Mode;
use research_tools::policy_preset::SOLVE_CHECK_CALLER;
use research_tools::solve_model::event_kinds;
use research_tools::tool_profile::MARKER_IDEA_STARTED;
use research_tools::ResearchEnv;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

const SAMPLE_TEX: &[u8] = br#"\documentclass{article}
\newtheorem{theorem}{Theorem}
\begin{document}
\section{Main}\label{sec:main}
\begin{theorem}[Positivity]\label{thm:pos}
For every $x \ne 0$, $Q(x) > 0$.
\end{theorem}
\end{document}
"#;

fn post_json(port: u16, tok: &str, path: &str, body: Value) -> (u16, Value) {
    let bytes = serde_json::to_vec(&body).unwrap();
    let (st, _, raw) = raw_http(
        port,
        "POST",
        path,
        &[("X-ReSearch-Token", tok), ("Content-Type", "application/json")],
        &bytes,
    );
    (st, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

fn get_json(port: u16, tok: &str, path: &str) -> (u16, Value) {
    let (st, _, raw) = raw_http(port, "GET", path, &[("X-ReSearch-Token", tok)], b"");
    (st, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

#[test]
fn every_mode_resolves_to_complete_driver_with_matching_metadata() {
    assert_eq!(MODE_DRIVERS.len(), 4);
    let all_modes = [Mode::Research, Mode::Investigate, Mode::Explore, Mode::Solve];
    let mut seen_names = BTreeSet::new();

    for mode in all_modes {
        let driver = driver_for(mode);
        assert_eq!(driver.mode(), mode);
        assert_eq!(driver.api_name(), api_mode_name(mode));
        assert!(seen_names.insert(driver.api_name()));
        assert!(
            MODE_DRIVERS
                .iter()
                .any(|entry| entry.mode() == mode && entry.api_name() == driver.api_name()),
            "MODE_DRIVERS missing {mode:?}"
        );
        assert!(driver.validate_cli_route(false).is_ok());
        assert_eq!(driver.validate_cli_route(true).unwrap_err().0, 400);
    }

    assert_eq!(driver_for(Mode::Research).view_field_name(), None);
    assert_eq!(
        driver_for(Mode::Investigate).view_field_name(),
        Some("investigation")
    );
    assert_eq!(driver_for(Mode::Explore).view_field_name(), Some("idea"));
    assert_eq!(driver_for(Mode::Solve).view_field_name(), Some("solve"));

    assert!(!driver_for(Mode::Research).allows_empty_cli_prompt());
    assert!(driver_for(Mode::Solve).allows_empty_cli_prompt());
    assert!(!driver_for(Mode::Explore).apply_subagent_to_cli_message());
    assert!(!driver_for(Mode::Investigate).allow_cli_model_title());
    assert!(!driver_for(Mode::Explore).allow_cli_model_title());
    assert_eq!(
        driver_for(Mode::Solve).cli_relay_callers("cli:s1".into()),
        vec!["cli:s1".to_string(), SOLVE_CHECK_CALLER.to_string()]
    );
}

#[test]
fn static_asset_tables_have_zero_duplicates_and_serve_all_mode_assets_over_http() {
    let mut seen_paths = BTreeSet::new();
    let mut all_entries = Vec::new();
    for entry in CORE_ASSETS.iter().chain(EXTENDED_CORE_ASSETS.iter()) {
        assert!(
            seen_paths.insert(entry.path),
            "duplicate shared asset path `{}`",
            entry.path
        );
        all_entries.push(*entry);
    }
    for driver in MODE_DRIVERS {
        assert!(
            !driver.assets().is_empty(),
            "driver `{}` must declare its mode assets",
            driver.api_name()
        );
        for entry in driver.assets() {
            assert!(
                seen_paths.insert(entry.path),
                "duplicate asset path `{}` across drivers/core",
                entry.path
            );
            all_entries.push(*entry);
        }
    }

    for expected in [
        "/assets/composer.js",
        "/assets/pdf_preview.js",
        "/assets/rich_render.js",
        "/assets/writeup_btn.js",
        "/assets/step_cites.js",
        "/assets/claim_trace.js",
        "/assets/formal_library.js",
        "/assets/investigation.css",
        "/assets/investigation_v3_shell.js",
        "/assets/investigation_shell.css",
        "/assets/investigation_wholemap.js",
        "/assets/solve_setup.js",
        "/assets/solve_handoff_seed.js",
        "/assets/solve_result_sheet.js",
        "/assets/solve_why.js",
        "/assets/solve_why_helpers.js",
        "/assets/solve.css",
        "/assets/idea.js",
        "/assets/idea_directions.js",
        "/assets/idea_map.js",
        "/assets/idea.css",
    ] {
        assert!(
            seen_paths.contains(expected),
            "expected Package 1-4 / mode asset `{expected}` missing"
        );
        let resolved = lookup_asset(expected).expect("lookup_asset must resolve");
        assert!(!resolved.bytes.is_empty(), "empty bytes for `{expected}`");
    }

    let tmp = TempDir::new().unwrap();
    let srv = start_desktop_server(test_cfg(tmp.path(), None, None, None)).unwrap();
    let port = srv.addr.port();

    for entry in &all_entries {
        let (st, hdrs, body) = raw_http(port, "GET", entry.path, &[], b"");
        assert_eq!(st, 200, "GET {} failed", entry.path);
        let ct = hdrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        assert_eq!(ct, entry.content_type, "Content-Type mismatch for {}", entry.path);
        assert_eq!(body.as_slice(), entry.bytes, "bytes mismatch for {}", entry.path);
    }

    let (st_missing, _, _) = raw_http(port, "GET", "/assets/does-not-exist-h1.js", &[], b"");
    assert_eq!(st_missing, 404);
    srv.shutdown();
}

#[test]
fn precondition_failures_and_mode_route_status_codes_stay_identical() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let srv = start_desktop_server(test_cfg(&data, None, None, None)).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let (st, v) = post_json(port, &tok, "/api/sessions", json!({ "mode": "explore" }));
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("Explore sessions require an idea `text`"));

    let (st, v) = post_json(
        port,
        &tok,
        "/api/sessions",
        json!({ "mode": "solve", "prompt": "1+1" }),
    );
    assert_eq!(st, 400);
    assert_eq!(
        v["error"],
        "Create the Solve session and confirm its setup before starting a run."
    );

    let (st, v) = post_json(
        port,
        &tok,
        "/api/sessions",
        json!({ "mode": "investigate", "prompt": "read" }),
    );
    assert_eq!(st, 400);
    assert_eq!(
        v["error"],
        "Create the Investigation and upload its primary paper before starting a turn."
    );

    let (st, _) = post_json(port, &tok, "/api/sessions", json!({ "mode": "bogus" }));
    assert_eq!(st, 400);

    let (st, res) = post_json(port, &tok, "/api/sessions", json!({ "mode": "research", "title": "R" }));
    assert_eq!(st, 200);
    let sid_res = res["id"].as_str().unwrap().to_string();

    let (st, inv) = post_json(port, &tok, "/api/sessions", json!({ "mode": "investigate", "title": "I" }));
    assert_eq!(st, 200);
    let sid_inv = inv["id"].as_str().unwrap().to_string();

    let (st, slv) = post_json(port, &tok, "/api/sessions", json!({ "mode": "solve", "title": "S" }));
    assert_eq!(st, 200);
    let sid_slv = slv["id"].as_str().unwrap().to_string();

    let (st, exp) = post_json(
        port,
        &tok,
        "/api/sessions",
        json!({ "mode": "explore", "title": "E", "text": "Quadratic forms over Z", "offline": true }),
    );
    assert_eq!(st, 200);
    let sid_exp = exp["id"].as_str().unwrap().to_string();

    // Solve without setup -> 400 exact error.
    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_slv}/messages"),
        json!({ "prompt": "Solve it" }),
    );
    assert_eq!(st, 400);
    assert_eq!(v["error"], "Solve session requires setup before running a turn");

    // Bare Explore session without `idea.stated` -> 400 exact error.
    let sid_bare_exp = "s-bare-explore-h1";
    {
        let ledger = Ledger::open(&data).unwrap();
        ledger
            .append_new_session(sid_bare_exp, &[(MARKER_IDEA_STARTED, 1, &json!({}))])
            .unwrap();
        let meta_dir = data.join("sessions").join(sid_bare_exp);
        std::fs::create_dir_all(&meta_dir).unwrap();
        std::fs::write(
            meta_dir.join("meta.json"),
            serde_json::to_vec(&SessionMeta {
                id: sid_bare_exp.to_string(),
                title: "Bare Explore".into(),
                created_ms: now_ms(),
                ..SessionMeta::default()
            })
            .unwrap(),
        )
        .unwrap();
    }
    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_bare_exp}/messages"),
        json!({ "prompt": "Explain" }),
    );
    assert_eq!(st, 400);
    assert_eq!(
        v["error"],
        "Explore session requires an idea statement before running a conversation turn."
    );

    // Investigate v2 task on CLI provider -> 400.
    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_inv}/investigation/tasks"),
        json!({ "task": "orient", "provider": "claude-cli" }),
    );
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("in-core API or ChatGPT provider"));

    // Top-level Explore preview route & unknown method 404.
    let (st, prev) = post_json(port, &tok, "/api/idea/preview", json!({ "text": "Majorana zero modes" }));
    assert_eq!(st, 200);
    assert!(prev["presets"].is_array());
    assert_eq!(get_json(port, &tok, "/api/idea/preview").0, 404);

    // Cross-mode route rejections & 404s.
    let (st, v) = get_json(port, &tok, &format!("/api/sessions/{sid_res}/solve/view"));
    assert_eq!(st, 400);
    assert_eq!(v["error"], "This endpoint is only available for Solve sessions.");

    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_res}/idea/revise"),
        json!({ "text": "New idea" }),
    );
    assert_eq!(st, 400);
    assert!(v["error"].as_str().unwrap().contains("is not an Explore session"));

    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_res}/investigation/tasks"),
        json!({ "task": "orient" }),
    );
    assert_eq!(st, 400);
    assert_eq!(
        v["error"],
        "Open an Investigation session before starting an Investigate task."
    );

    assert_eq!(get_json(port, &tok, &format!("/api/sessions/{sid_inv}/investigation/unknown")).0, 404);
    assert_eq!(get_json(port, &tok, &format!("/api/sessions/{sid_inv}/investigation/notes")).0, 404);
    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_inv}/investigation/unknown"),
        json!({}),
    );
    assert_eq!(st, 400);
    assert!(v["error"].as_str().is_some_and(|m| !m.is_empty()));

    let (st, v) = get_json(port, &tok, &format!("/api/sessions/{sid_slv}/solve/unknown"));
    assert_eq!(st, 404);
    assert_eq!(v["error"], "unknown solve endpoint: GET /unknown");

    let (st, v) = post_json(port, &tok, &format!("/api/sessions/{sid_exp}/idea/unknown"), json!({}));
    assert_eq!(st, 404);
    assert_eq!(v["error"], "unknown Explore operation `unknown`");

    assert_eq!(get_json(port, &tok, "/api/sessions/s-missing/solve/view").0, 404);

    // 409 Conflict: pinning a second paper and stale node_fp on investigation notes.
    let env = ResearchEnv::new(data.clone());
    let mutex = Mutex::new(Ledger::open_readwrite(&data).unwrap());
    let ing1 = ingest_bytes(
        &env.sandbox(),
        &mutex,
        &IngestRequest {
            session_id: &sid_inv,
            file_name: "p1.tex",
            origin: "upload:p1",
            raw_bytes: SAMPLE_TEX,
            source_id_hint: Some("src-p1"),
            section_filter: None,
            title: Some("Paper 1"),
        },
    )
    .unwrap();
    let ing2 = ingest_bytes(
        &env.sandbox(),
        &mutex,
        &IngestRequest {
            session_id: &sid_inv,
            file_name: "p2.tex",
            origin: "upload:p2",
            raw_bytes: SAMPLE_TEX,
            source_id_hint: Some("src-p2"),
            section_filter: None,
            title: Some("Paper 2"),
        },
    )
    .unwrap();
    drop(mutex);

    let (st, skel) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_inv}/investigation/skeleton"),
        json!({ "source_id": ing1.source_id, "pin": true }),
    );
    assert_eq!(st, 200);
    let tag = skel["skeleton"]["nodes"][0]["tag"].as_str().unwrap().to_string();

    let (st, v) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_inv}/investigation/skeleton"),
        json!({ "source_id": ing2.source_id, "pin": true }),
    );
    assert_eq!(st, 409);
    assert_eq!(v["error"], "Start a new Investigation for a different primary paper.");

    let (st, _) = post_json(
        port,
        &tok,
        &format!("/api/sessions/{sid_inv}/investigation/notes"),
        json!({ "tag": tag, "node_fp": "stale-fp", "text": "Check" }),
    );
    assert_eq!(st, 409);

    srv.shutdown();
}

#[test]
fn mode_view_snapshots_and_cli_setup_preserve_h3_cache_and_h4_readonly_invariants() {
    let tmp = TempDir::new().unwrap();
    let missing_dir = tmp.path().join("never-created");
    let ro_cfg = test_cfg(&missing_dir, None, None, None);
    let ro_auth = AuthGuard::new(0).unwrap();
    let ro_state = DesktopState::new(
        ro_cfg,
        ro_auth,
        Arc::new(SseHub::new()),
        desktop_server::chatgpt::ChatGptHub::new(&test_cfg(&missing_dir, None, None, None)).unwrap(),
    );

    for mode in [Mode::Research, Mode::Investigate, Mode::Explore, Mode::Solve] {
        let snap = driver_for(mode)
            .view_snapshot(&ro_state, "s-missing", None, &[])
            .unwrap();
        if mode == Mode::Research {
            assert!(snap.is_none());
            assert!(driver_for(mode).validate_turn_preconditions(&ro_state, "s-missing", &[], &json!({}), false).is_ok());
            assert_eq!(driver_for(mode).validate_turn_preconditions(&ro_state, "s-missing", &[], &json!({}), true).unwrap_err().0, 400);
        } else {
            assert!(snap.is_some());
            assert_eq!(driver_for(mode).validate_turn_preconditions(&ro_state, "s-missing", &[], &json!({}), mode == Mode::Investigate).is_ok(), mode == Mode::Investigate);
        }
        assert_eq!(driver_for(mode).finish_turn(&ro_state, "s-missing", &json!({}), Ok("done".into()), false).as_deref(), Ok("done"));
    }
    assert!(
        !missing_dir.exists(),
        "H4 violation: view_snapshot created missing data_dir"
    );

    let data = tmp.path().join("data");
    let mut cfg = test_cfg(&data, None, None, None);
    cfg.python = Some(Path::new("py.exe").to_path_buf());
    cfg.worker_script = Some(Path::new("w.py").to_path_buf());
    let srv = start_desktop_server(cfg.clone()).unwrap();
    let (port, tok) = (srv.addr.port(), srv.info.token.clone());

    let sid_res = post_json(port, &tok, "/api/sessions", json!({ "mode": "research", "title": "Res" })).1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sid_inv = post_json(port, &tok, "/api/sessions", json!({ "mode": "investigate", "title": "Inv" })).1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sid_exp = post_json(
        port,
        &tok,
        "/api/sessions",
        json!({ "mode": "explore", "title": "Exp", "text": "Bessel asymptotics", "offline": true }),
    )
    .1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sid_slv = post_json(port, &tok, "/api/sessions", json!({ "mode": "solve", "title": "Slv" })).1["id"]
        .as_str()
        .unwrap()
        .to_string();

    let env = ResearchEnv::new(data.clone());
    let mutex = Mutex::new(Ledger::open_readwrite(&data).unwrap());
    let ing = ingest_bytes(
        &env.sandbox(),
        &mutex,
        &IngestRequest {
            session_id: &sid_inv,
            file_name: "paper.tex",
            origin: "upload:paper",
            raw_bytes: SAMPLE_TEX,
            source_id_hint: Some("src-h1"),
            section_filter: None,
            title: Some("Paper H1"),
        },
    )
    .unwrap();
    drop(mutex);
    assert_eq!(
        post_json(
            port,
            &tok,
            &format!("/api/sessions/{sid_inv}/investigation/skeleton"),
            json!({ "source_id": ing.source_id, "pin": true }),
        )
        .0,
        200
    );

    {
        let ledger = Ledger::open_readwrite(&data).unwrap();
        ledger
            .append_with_hash(
                &sid_slv,
                event_kinds::SOLVE_SETUP,
                1,
                &json!({
                    "revision": 1,
                    "statement": "Compute $\\int_0^1 x^2 dx$",
                    "task_kind": "calculate",
                    "target": { "description": "1/3", "form": "closed_form" },
                    "done": [],
                    "conventions": "",
                    "symbols": [],
                    "dimensions": {},
                    "assumptions": [],
                    "sources": [],
                    "roles": { "solver": { "provider": "", "model": "" }, "verifier": { "provider": "", "model": "" } },
                    "budgets": { "max_model_calls": 8, "max_wall_minutes": 10, "max_model_calls_per_leg": 8, "max_review_loops": 1, "max_gate_bounces": 2 },
                    "review": "off",
                    "tool_profile": "solve/1",
                    "math_sha256": sha256_hex(b"x2")
                }),
            )
            .unwrap();
    }

    let (_, res_http) = get_json(port, &tok, &format!("/api/sessions/{sid_res}"));
    let (_, inv_http) = get_json(port, &tok, &format!("/api/sessions/{sid_inv}"));
    let (_, exp_http) = get_json(port, &tok, &format!("/api/sessions/{sid_exp}"));
    let (_, slv_http) = get_json(port, &tok, &format!("/api/sessions/{sid_slv}"));

    assert_eq!(res_http["mode"], "research");
    assert!(res_http.get("idea").is_none());
    assert!(res_http["solve"].is_null());

    let ro_ledger = Ledger::open_readonly(&data).unwrap().unwrap();
    let snap_state = DesktopState::new(
        cfg.clone(),
        AuthGuard::new(0).unwrap(),
        Arc::new(SseHub::new()),
        desktop_server::chatgpt::ChatGptHub::new(&cfg).unwrap(),
    );

    let res_evs = ro_ledger.read_session(&sid_res).unwrap();
    assert!(driver_for(Mode::Research)
        .view_snapshot(&snap_state, &sid_res, Some(&ro_ledger), &res_evs)
        .unwrap()
        .is_none());

    let inv_evs = ro_ledger.read_session(&sid_inv).unwrap();
    let inv_snap = driver_for(Mode::Investigate)
        .view_snapshot(&snap_state, &sid_inv, Some(&ro_ledger), &inv_evs)
        .unwrap()
        .unwrap();
    assert_eq!(inv_snap["skeleton_seq"], inv_http["investigation"]["skeleton_seq"]);

    let exp_evs = ro_ledger.read_session(&sid_exp).unwrap();
    let exp_snap = driver_for(Mode::Explore)
        .view_snapshot(&snap_state, &sid_exp, Some(&ro_ledger), &exp_evs)
        .unwrap()
        .unwrap();
    assert_eq!(exp_snap["statement"]["text"], "Bessel asymptotics");
    assert_eq!(exp_snap["statement"], exp_http["idea"]["statement"]);

    let slv_evs = ro_ledger.read_session(&sid_slv).unwrap();
    let slv_snap = driver_for(Mode::Solve)
        .view_snapshot(&snap_state, &sid_slv, Some(&ro_ledger), &slv_evs)
        .unwrap()
        .unwrap();
    assert_eq!(slv_snap["setup"]["statement"], "Compute $\\int_0^1 x^2 dx$");
    assert_eq!(slv_snap["setup"], slv_http["solve"]["setup"]);

    // Verify CLI env & prompt routing through ModeDriver.
    let res_env = core_env_for_profile(&cfg, &sid_res, "tok", "127.0.0.1:1", Path::new("s"), Path::new("p"), None, Mode::Research, "research/1", None);
    assert_eq!(res_env.get("CORE_ENABLE_RESEARCH_TOOLS").map(String::as_str), Some("1"));
    assert!(res_env.contains_key("CORE_PYTHON"));

    let exp_env = core_env_for_profile(&cfg, &sid_exp, "tok", "127.0.0.1:1", Path::new("s"), Path::new("p"), None, Mode::Explore, "explore/1", None);
    assert!(!exp_env.contains_key("CORE_ENABLE_RESEARCH_TOOLS"));
    assert!(!exp_env.contains_key("CORE_PYTHON"));

    let slv_env = core_env_for_profile(&cfg, &sid_slv, "tok", "127.0.0.1:1", Path::new("s"), Path::new("p"), None, Mode::Solve, "solve/1", Some((Path::new("cs"), Path::new("cp"))));
    assert!(!slv_env.contains_key("CORE_ENABLE_RESEARCH_TOOLS"));
    assert!(slv_env.contains_key(CORE_CHECK_TIMEOUT_ENV));

    let res_prompt = build_cli_prompt(Mode::Research, &res_evs, Some(&ro_ledger), "hi", None, None, false, true);
    assert!(res_prompt.prompt.contains("search_formal_library"));
    let inv_prompt = build_cli_prompt(Mode::Investigate, &inv_evs, Some(&ro_ledger), "hi", None, None, false, true);
    assert!(!inv_prompt.prompt.contains("search_formal_library"));
    let slv_prompt = build_cli_prompt(Mode::Solve, &slv_evs, Some(&ro_ledger), "", None, None, false, true);
    assert!(slv_prompt.prompt.contains("Solve mode (`solve/1`)"));

    srv.shutdown();
}
