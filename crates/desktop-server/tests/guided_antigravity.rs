// Windows uses the real job-object lifecycle and an isolated scripted agy.exe.
// There is no model account, provider relay, API key, Python runtime or core.exe.
#![cfg(windows)]
mod cli_support;
mod common;
use cli_support::*;
use ledger::Ledger;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn session(calls: u32) -> (CliHarness, String) {
    clear_agy_env_auth();
    let h = CliHarness::start_agy();
    h.fake.write("version.txt", "1.6.4");
    let (st, created) = h.post(
        "/api/sessions",
        &json!({"mode":"solve","title":"Guided trial"}),
    );
    assert_eq!(st, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_string();
    let mut setup = e2e_helpers::toy_setup_body(
        ("antigravity", "fake-model-a"),
        ("antigravity", "fake-model-b"),
        false,
    );
    setup["work_together"] = json!(true);
    setup["budgets"]["max_model_calls"] = json!(calls);
    setup["budgets"]["max_model_calls_per_leg"] = json!(calls);
    let (st, reply) = h.post(&format!("/api/sessions/{sid}/solve/setup"), &setup);
    assert_eq!(st, 200, "{reply}");
    assert_eq!(reply["view"]["setup"]["work_together"], true);
    (h, sid)
}

fn send(h: &CliHarness, sid: &str, action: &str, note: &str) {
    let (st, v) = h.post(
        &format!("/api/sessions/{sid}/solve/continue"),
        &json!({"guided_action":action,"note":note}),
    );
    assert_eq!(st, 202, "{v}");
}
fn wait(h: &CliHarness, sid: &str) -> Value {
    let start = Instant::now();
    loop {
        let (st, v) = h.get(&format!("/api/sessions/{sid}/solve/view"));
        assert_eq!(st, 200, "{v}");
        if v["run_state"]["running"] == false
            && (v["guidance"]["failure"].is_string()
                || v["solver_replies"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty()))
        {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "{v}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn native_guidance_uses_exactly_one_process_per_turn_and_no_tools() {
    let (h, sid) = session(9);
    let mut sse = h.sse(&sid);
    for (i, (action, note, steps)) in [
        ("approaches", "", 0),
        ("step", "My own hybrid method", 1),
        ("explain", "Why?", 1),
        ("challenge", "Check the premise", 1),
        ("check", "Try zero", 1),
        ("review", "Audit it", 1),
        ("revise", "Tighten the domain", 1),
        ("recap", "", 1),
        ("step", "", 2),
    ]
    .iter()
    .enumerate()
    {
        let text = format!("Saved proposal {i}");
        h.fake.script(&[
            agy_init(&["call_mcp_tool".to_string()], "request-review").replace(
                "fake-model-a",
                if *action == "review" {
                    "fake-model-b"
                } else {
                    "fake-model-a"
                },
            ),
            agy_result("SUCCESS", &text),
        ]);
        send(&h, &sid, action, note);
        sse.wait_turn_end(Duration::from_secs(30)).unwrap();
        let v = wait(&h, &sid);
        assert_eq!(v["guidance"]["failure"], Value::Null, "{v}");
        assert_eq!(v["solver_replies"][i]["text"], text);
        assert_eq!(v["guidance"]["step_count"], *steps);
        assert_eq!(v["run_state"]["model_calls_used"], i + 1);
        assert!(v["done"].is_null());
        let stdin = h.fake.stdin().unwrap();
        assert!(stdin.contains("guided Solve session") && stdin.contains(note));
        if *action == "review" {
            assert!(stdin.contains("step_to_review") && stdin.contains("Saved proposal 1"));
        }
        let argv = h.fake.argv().unwrap();
        assert!(argv.contains(&if *action == "review" {
            "fake-model-b".into()
        } else {
            "fake-model-a".into()
        }));
        assert_eq!(
            h.fake.read("mcp_copy.json").unwrap(),
            r#"{"mcpServers":{}}"#
        );
        assert!(!std::path::Path::new(&h.fake.read("cwd.txt").unwrap()).exists());
    }
    let (st, _) = h.post(
        &format!("/api/sessions/{sid}/solve/continue"),
        &json!({"guided_action":"step"}),
    );
    assert_eq!(st, 409);
    let ledger = Ledger::open(&h.data).unwrap();
    let log = ledger.read_session(&sid).unwrap();
    assert_eq!(log.iter().filter(|e| e.kind == "model.request").count(), 9);
    assert!(log.iter().all(|e| !e.kind.starts_with("tool.")));
    assert_eq!(ledger.verify_all().unwrap().unreferenced_blobs, 0);
}

#[test]
fn interrupts_stalled_process_rejects_unexpected_tools_and_allows_explicit_retry() {
    let (h, sid) = session(9);
    let mut sse = h.sse(&sid);
    h.fake.script(&[
        agy_init(&[], "request-review"),
        "@sleep 60000".into(),
        agy_result("SUCCESS", "late"),
    ]);
    send(&h, &sid, "approaches", "");
    let start = Instant::now();
    while h.fake.read("cwd.txt").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        h.post(&format!("/api/sessions/{sid}/stop"), &json!({})).1["stopped"],
        true
    );
    let _ = sse.wait_turn_end(Duration::from_secs(10));
    assert!(wait(&h, &sid)["guidance"]["failure"].is_string());
    assert!(!std::path::Path::new(&h.fake.read("cwd.txt").unwrap()).exists());
    h.fake.script(&[
        agy_init(&[], "request-review"),
        agy_tool(1, "RUNNING", "run_command", json!({}), None, None),
    ]);
    send(&h, &sid, "approaches", "");
    let _ = sse.wait_turn_end(Duration::from_secs(15));
    let v = wait(&h, &sid);
    assert!(v["guidance"]["failure"].as_str().unwrap().contains("tool"));
    assert_eq!(v["solver_replies"], json!([]));
    h.fake.script(&[
        agy_init(&[], "request-review"),
        agy_result("SUCCESS", "two ways"),
    ]);
    send(&h, &sid, "approaches", "");
    sse.wait_turn_end(Duration::from_secs(15)).unwrap();
    let v = wait(&h, &sid);
    assert_eq!(v["solver_replies"].as_array().unwrap().len(), 1);
    assert_eq!(v["run_state"]["model_calls_used"], 3);
}

#[test]
fn cli_login_failure_can_recover_after_explicit_catalog_refresh() {
    let (h, sid) = session(9);
    let mut sse = h.sse(&sid);
    h.fake.script(&[
        agy_init(&[], "request-review"),
        json!({"event":"result","result":{"status":"ERROR","error":"sign-in expired"}}).to_string(),
    ]);
    send(&h, &sid, "approaches", "");
    let _ = sse.wait_turn_end(Duration::from_secs(30));
    assert!(wait(&h, &sid)["guidance"]["failure"].is_string());
    let connected = |url: &str| {
        let (_, v) = h.get(url);
        v["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "antigravity")
            .unwrap()["connected"]
            == true
    };
    assert!(!connected("/api/connections"));
    h.fake.write(
        "models.txt",
        include_str!("../../cli-route/fixtures/agy_models_1_5_13.txt"),
    );
    assert!(connected("/api/connections?refresh=1"));
    assert_eq!(wait(&h, &sid)["run_state"]["model_calls_used"], 1);
}
