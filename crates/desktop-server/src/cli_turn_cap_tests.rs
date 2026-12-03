use super::*;
use ledger::Ledger;
use research_tools::solve_model::event_kinds;
use serde_json::json;
use tempfile::TempDir;

struct NullSink(usize);
impl EventSink for NullSink {
    fn on_event(&mut self, _: &AppendedEvent, _: &str, _: &Value) -> Result<(), String> {
        self.0 += 1;
        Ok(())
    }
}

fn seed(ledger: &Ledger, sid: &str, leg_cap: u32) {
    ledger.append_with_hash(sid, "solve.started", 1, &json!({})).unwrap();
    ledger
        .append_with_hash(sid, event_kinds::SOLVE_SETUP, 1, &json!({
            "revision": 1, "statement": "s", "task_kind": "calculate",
            "target": { "description": "t", "form": "closed_form" }, "done": [],
            "conventions": "", "symbols": [], "dimensions": {}, "assumptions": [], "sources": [],
            "roles": { "solver": { "provider": "claude-cli", "model": "sonnet" }, "verifier": { "provider": "", "model": "" } },
            "budgets": { "max_model_calls": 24, "max_wall_minutes": 10, "max_model_calls_per_leg": leg_cap, "max_review_loops": 2, "max_gate_bounces": 3 },
            "review": "off", "tool_profile": "solve/1", "math_sha256": "0".repeat(64)
        }))
        .unwrap();
    ledger.append_with_hash(sid, "session.start", 1, &json!({ "route": "claude-code-cli" })).unwrap();
}

#[test]
fn cap_is_reached_only_when_the_leg_count_hits_the_cap() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed(&ledger, "s-cap", 2);
    let use_ev = |gid: &str| json!({ "id": format!("t-{gid}"), "name": "mcp__core__sympy_eval", "generation_id": gid });
    ledger.append_with_hash("s-cap", "model.tool_use", 1, &use_ev("g1")).unwrap();
    assert_eq!(cli_cap_reached(&ledger.read_session("s-cap").unwrap()), None);
    ledger.append_with_hash("s-cap", "model.tool_use", 1, &use_ev("g2")).unwrap();
    let reason = cli_cap_reached(&ledger.read_session("s-cap").unwrap()).expect("cap reached at 2 of 2");
    assert!(reason.starts_with(CAP_STOP_PREFIX) && reason.contains("leg_cap"), "{reason}");

    // Not a Solve session: never a cap.
    ledger.append_with_hash("s-plain", "session.start", 1, &json!({})).unwrap();
    assert_eq!(cli_cap_reached(&ledger.read_session("s-plain").unwrap()), None);
}

#[test]
fn watch_stops_only_after_every_call_of_the_generation_has_its_result() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed(&ledger, "s-watch", 1);
    let stop = StopHandle::new();
    let mut inner = NullSink(0);
    let mut sink = CapWatchSink::new(&mut inner, true, tmp.path(), "s-watch", &stop);
    let mut feed = |kind: &str, data: Value| {
        let receipt = ledger.append_with_hash("s-watch", kind, 1, &data).unwrap();
        sink.on_event(&receipt, kind, &data).unwrap();
    };
    // One generation with two calls: the cap (1 of 1) is reached, but a sibling still runs.
    feed("model.tool_use", json!({ "id": "a", "name": "mcp__core__step_record", "generation_id": "g1" }));
    feed("model.tool_use", json!({ "id": "b", "name": "mcp__core__solve_finish", "generation_id": "g1" }));
    feed("model.tool_result", json!({ "tool_use_id": "a", "is_error": false, "text": "ok" }));
    assert!(!stop.is_stopped(), "never stop while a sibling call of the generation runs");
    feed("model.tool_result", json!({ "tool_use_id": "b", "is_error": false, "text": "ok" }));
    assert!(stop.is_stopped());
    let reason = stop.cap_reason().expect("a cap stop, not a user stop");
    assert!(reason.contains("1 / 1"), "{reason}");
    drop(sink);
    assert_eq!(inner.0, 4, "every event is forwarded");

    // Re-armed for post-turn work; the reason is handed back once.
    assert_eq!(stop.clear_cap_stop(), Some(reason));
    assert!(!stop.is_stopped());
    assert_eq!(stop.clear_cap_stop(), None);
}

#[test]
fn a_user_stop_always_wins_over_a_cap_stop() {
    let stop = StopHandle::new();
    stop.stop_at_cap("cap");
    stop.stop();
    assert_eq!(stop.cap_reason(), None);
    assert_eq!(stop.clear_cap_stop(), None, "a user stop is never re-armed");
    assert!(stop.is_stopped());

    let user_first = StopHandle::new();
    user_first.stop();
    user_first.stop_at_cap("cap");
    assert_eq!(user_first.cap_reason(), None);
}

#[test]
fn disabled_watch_only_forwards() {
    let tmp = TempDir::new().unwrap();
    let ledger = Ledger::open(tmp.path()).unwrap();
    seed(&ledger, "s-off", 1);
    let stop = StopHandle::new();
    let mut inner = NullSink(0);
    let mut sink = CapWatchSink::new(&mut inner, false, tmp.path(), "s-off", &stop);
    for (kind, data) in [
        ("model.tool_use", json!({ "id": "a", "name": "x", "generation_id": "g1" })),
        ("model.tool_result", json!({ "tool_use_id": "a", "text": "ok" })),
    ] {
        let receipt = ledger.append_with_hash("s-off", kind, 1, &data).unwrap();
        sink.on_event(&receipt, kind, &data).unwrap();
    }
    assert!(!stop.is_stopped());
}
