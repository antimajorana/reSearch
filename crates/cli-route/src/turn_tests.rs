use super::*;
use crate::vendor::VersionInfo;
use ledger::{AppendedEvent, Ledger};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;

struct NoopSink;
impl EventSink for NoopSink {
    fn on_event(&mut self, _receipt: &AppendedEvent, _kind: &str, _data: &Value) -> Result<(), String> {
        Ok(())
    }
}

struct StubVendor {
    tool_config_seen_in_version: AtomicBool,
    writes: AtomicUsize,
    version_result: Result<VersionInfo, String>,
}

impl StubVendor {
    fn ok() -> Self {
        Self {
            tool_config_seen_in_version: AtomicBool::new(false),
            writes: AtomicUsize::new(0),
            version_result: Ok(VersionInfo { raw: "1.0".into(), detected: "1.0".into(), tested: "1.0".into() }),
        }
    }
}

impl VendorCli for StubVendor {
    fn route(&self) -> &'static str {
        "stub"
    }
    fn caller(&self, session: &str) -> String {
        format!("stub:{session}")
    }
    fn locate(&self, explicit: Option<&Path>, _env: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
        Ok(explicit.unwrap_or_else(|| Path::new("stub")).to_path_buf())
    }
    fn version(&self, _exe: &Path) -> Result<VersionInfo, String> {
        if self.writes.load(Ordering::Acquire) > 0 {
            self.tool_config_seen_in_version.store(true, Ordering::Release);
        }
        self.version_result.clone()
    }
    fn env_auth_vars(&self) -> &'static [&'static str] {
        &[]
    }
    fn tool_name(&self, tool_id: &str) -> String {
        tool_id.to_string()
    }
    fn write_tool_config(&self, path: &Path, _core: &CoreLaunch) -> Result<(), String> {
        self.writes.fetch_add(1, Ordering::AcqRel);
        std::fs::write(path, b"{}").map_err(|e| e.to_string())
    }
    fn args(&self, _model: &str, _tool_config: &Path) -> Vec<String> {
        Vec::new()
    }
    fn prepare(&self, _cmd: &mut Command) {}
    fn is_handshake(&self, line: &Value) -> bool {
        line["event"] == "init"
    }
    fn check_handshake(&self, _line: &Value, _expected_tools: &[String]) -> Result<(), String> {
        Ok(())
    }
    fn check_auth(&self, _line: &Value, _allow_env_auth: bool) -> Result<(), String> {
        Ok(())
    }
    fn handshake_version(&self, _line: &Value) -> Option<String> {
        None
    }
    fn is_model_activity(&self, line: &Value) -> bool {
        line["event"] == "result"
    }
    fn map_line(&self, line: &Value) -> Vec<(String, Value)> {
        vec![("cli.other".into(), line.clone())]
    }
}

fn make_spec<'a>(
    session: &'a str,
    exe: &'a Path,
    work_dir: &'a Path,
    tool_config: &'a Path,
    core: &'a CoreLaunch,
) -> TurnSpec<'a> {
    TurnSpec {
        session,
        exe,
        work_dir,
        tool_config,
        core,
        model: "m",
        reasoning_effort: None,
        prompt: "hi",
        tool_defs: &[],
        policy_version: "v0",
        start_kind: "session.start",
        start_fields: json!({ "prompt": "hi" }),
        inherit_stderr: false,
        allow_env_auth: false,
    }
}

#[test]
fn tool_config_is_not_written_when_version_fails_or_turn_is_stopped() {
    let dir = std::env::temp_dir().join(format!("cli-route-turn-cfg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("mcp.json");
    let core = CoreLaunch { exe: PathBuf::from("core"), env: BTreeMap::new() };
    let rec = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-1".into() };
    let spec = make_spec("s-1", Path::new("stub"), &dir, &cfg, &core);

    let mut fail_vendor = StubVendor::ok();
    fail_vendor.version_result = Err("version failed".into());
    assert!(run_turn(&fail_vendor, &rec, &mut NoopSink, &spec, &StopHandle::new()).is_err());
    assert_eq!(fail_vendor.writes.load(Ordering::Acquire), 0);
    assert!(!cfg.exists());

    let stop = StopHandle::new();
    stop.stop();
    let ok_vendor = StubVendor::ok();
    let report = run_turn(&ok_vendor, &rec, &mut NoopSink, &spec, &stop).unwrap();
    assert_eq!(report.end, TurnEnd::Stopped);
    assert_eq!(ok_vendor.writes.load(Ordering::Acquire), 0);
    assert!(!cfg.exists());

    // Even when spawn fails, version() ran before write_tool_config and ToolConfigGuard
    // cleans up the config file on exit. The exe is an absolute path that does not exist
    // (never a bare name looked up on PATH), so the spawn fails on every machine; the
    // failure after the start event is recorded as `session.abort`.
    let missing_exe = dir.join("definitely-missing-cli.exe");
    let spawn_spec = make_spec("s-1", &missing_exe, &dir, &cfg, &core);
    let spawn_fail_vendor = StubVendor::ok();
    let report = run_turn(&spawn_fail_vendor, &rec, &mut NoopSink, &spawn_spec, &StopHandle::new()).unwrap();
    assert!(matches!(&report.end, TurnEnd::Aborted(r) if r.contains("could not start the CLI")), "{:?}", report.end);
    assert!(!spawn_fail_vendor.tool_config_seen_in_version.load(Ordering::Acquire));
    assert_eq!(spawn_fail_vendor.writes.load(Ordering::Acquire), 1);
    assert!(!cfg.exists());
    assert_eq!(last_kinds(&rec, 2), ["session.start", "session.abort"]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn last_kinds(rec: &Recorder, n: usize) -> Vec<String> {
    let events = rec.ledger.read_session(&rec.session).unwrap();
    events.iter().rev().take(n).rev().map(|e| e.kind.clone()).collect()
}

struct FailingConfigVendor(StubVendor);

impl VendorCli for FailingConfigVendor {
    fn route(&self) -> &'static str {
        self.0.route()
    }
    fn caller(&self, session: &str) -> String {
        self.0.caller(session)
    }
    fn locate(&self, explicit: Option<&Path>, env: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
        self.0.locate(explicit, env)
    }
    fn version(&self, exe: &Path) -> Result<VersionInfo, String> {
        self.0.version(exe)
    }
    fn env_auth_vars(&self) -> &'static [&'static str] {
        &[]
    }
    fn tool_name(&self, tool_id: &str) -> String {
        tool_id.to_string()
    }
    fn write_tool_config(&self, _path: &Path, _core: &CoreLaunch) -> Result<(), String> {
        Err("disk full".into())
    }
    fn args(&self, model: &str, tool_config: &Path) -> Vec<String> {
        self.0.args(model, tool_config)
    }
    fn prepare(&self, _cmd: &mut Command) {}
    fn is_handshake(&self, line: &Value) -> bool {
        self.0.is_handshake(line)
    }
    fn check_handshake(&self, line: &Value, expected_tools: &[String]) -> Result<(), String> {
        self.0.check_handshake(line, expected_tools)
    }
    fn check_auth(&self, line: &Value, allow_env_auth: bool) -> Result<(), String> {
        self.0.check_auth(line, allow_env_auth)
    }
    fn handshake_version(&self, line: &Value) -> Option<String> {
        self.0.handshake_version(line)
    }
    fn is_model_activity(&self, line: &Value) -> bool {
        self.0.is_model_activity(line)
    }
    fn map_line(&self, line: &Value) -> Vec<(String, Value)> {
        self.0.map_line(line)
    }
}

#[test]
fn a_tool_config_write_failure_after_the_start_event_records_session_abort() {
    let dir = std::env::temp_dir().join(format!("cli-route-turn-cfgfail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("mcp.json");
    let core = CoreLaunch { exe: PathBuf::from("core"), env: BTreeMap::new() };
    let rec = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-cfgfail".into() };
    let missing_exe = dir.join("definitely-missing-cli.exe");
    let spec = make_spec("s-cfgfail", &missing_exe, &dir, &cfg, &core);
    let report = run_turn(&FailingConfigVendor(StubVendor::ok()), &rec, &mut NoopSink, &spec, &StopHandle::new()).unwrap();
    assert!(matches!(&report.end, TurnEnd::Aborted(r) if r.contains("tool configuration") && r.contains("disk full")), "{:?}", report.end);
    assert_eq!(last_kinds(&rec, 2), ["session.start", "session.abort"]);
    assert!(!cfg.exists());
    let prior = crate::history::prior_turns(&rec.ledger.read_session("s-cfgfail").unwrap());
    assert!(prior.last().is_some_and(|t| t.aborted));
    let _ = std::fs::remove_dir_all(&dir);
}

struct StubProc {
    code: Option<i32>,
    killed: bool,
    stop_on_wait: Option<StopHandle>,
}

impl TurnProcess for StubProc {
    fn kill(&mut self) {
        self.killed = true;
    }
    fn wait(&mut self) -> Result<Option<i32>, String> {
        if let Some(stop) = &self.stop_on_wait {
            stop.stop();
        }
        self.killed = true;
        Ok(self.code)
    }
}

#[test]
fn cli_exit_zero_without_init_records_session_abort() {
    let dir = std::env::temp_dir().join(format!("cli-route-turn-noinit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rec = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-noinit".into() };
    let mut sink = NoopSink;
    rec.emit_into(&mut sink, "session.start", json!({ "prompt": "hi" }), None).unwrap();

    let vendor = StubVendor::ok();
    let version = VersionInfo { raw: "1.0".into(), detected: "1.0".into(), tested: "1.0".into() };
    let mut reader = Cursor::new(Vec::<u8>::new());
    let stop = StopHandle::new();
    let mut proc = StubProc { code: Some(0), killed: false, stop_on_wait: None };
    let report =
        drive_turn_stream(&vendor, &rec, &mut sink, &version, &[], false, &stop, &mut reader, &mut proc).unwrap();

    assert!(proc.killed);
    assert_eq!(report.end, TurnEnd::Aborted("CLI exited without a verified init handshake".into()));
    let events = rec.ledger.read_session("s-noinit").unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"session.abort"), "{kinds:?}");
    assert!(!kinds.contains(&"session.end"), "{kinds:?}");
    let prior = crate::history::prior_turns(&events);
    assert_eq!(prior.len(), 1);
    assert!(prior[0].aborted);

    rec.emit_into(&mut sink, "session.resume", json!({ "prompt": "try again" }), None).unwrap();
    let mut reader = Cursor::new(b"{\"event\":\"init\"}\n");
    let mut proc = StubProc { code: Some(0), killed: false, stop_on_wait: Some(stop.clone()) };
    let report =
        drive_turn_stream(&vendor, &rec, &mut sink, &version, &[], false, &stop, &mut reader, &mut proc).unwrap();
    assert_eq!(report.end, TurnEnd::Stopped);
    let stopped = rec.ledger.read_session("s-noinit").unwrap().pop().unwrap();
    assert_eq!(stopped.kind, "session.abort");
    assert_eq!(stopped.payload["stopped"], true);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn model_activity_before_init_mentions_init_handshake() {
    let dir = std::env::temp_dir().join(format!("cli-route-turn-preinit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rec = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-preinit".into() };
    let mut sink = NoopSink;
    rec.emit_into(&mut sink, "session.start", json!({ "prompt": "hi" }), None).unwrap();

    let vendor = StubVendor::ok();
    let version = VersionInfo { raw: "1.0".into(), detected: "1.0".into(), tested: "1.0".into() };
    let mut reader = Cursor::new(b"{\"event\":\"result\"}\n".to_vec());
    let stop = StopHandle::new();
    let mut proc = StubProc { code: Some(0), killed: false, stop_on_wait: None };
    let report =
        drive_turn_stream(&vendor, &rec, &mut sink, &version, &[], false, &stop, &mut reader, &mut proc).unwrap();
    assert!(proc.killed);
    match report.end {
        TurnEnd::Aborted(reason) => {
            assert!(reason.contains("init handshake"), "{reason}");
            assert!(!reason.contains("system/init"), "{reason}");
        }
        other => panic!("expected Aborted, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn turn_spec_forwards_reasoning_effort_into_claude_and_antigravity_args() {
    use crate::antigravity::Antigravity;
    use crate::claude::ClaudeCode;

    let mcp = PathBuf::from("C:/d/mcp.json");
    let claude_none = ClaudeCode.args_with_effort("sonnet", &mcp, None);
    let claude_eff = ClaudeCode.args_with_effort("sonnet", &mcp, Some("xhigh"));
    assert!(!claude_none.iter().any(|a| a == "--effort"));
    assert!(claude_eff.windows(2).any(|w| w == ["--effort", "xhigh"]), "{claude_eff:?}");

    let agy = Antigravity::new();
    let agy_none = agy.args_with_effort("m", &mcp, None);
    let agy_eff = agy.args_with_effort("m", &mcp, Some("medium"));
    assert!(!agy_none.iter().any(|a| a == "--effort"));
    assert!(agy_eff.windows(2).any(|w| w == ["--effort", "medium"]), "{agy_eff:?}");
}

#[test]
fn h2_cli_route_admission_rejects_empty_inputs_and_pre_stop_writes_zero_ledger_events() {
    struct CountingVendor(AtomicUsize);
    impl VendorCli for CountingVendor {
        fn route(&self) -> &'static str { "stub" }
        fn caller(&self, session: &str) -> String { format!("stub:{session}") }
        fn locate(&self, explicit: Option<&Path>, _env: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
            Ok(explicit.unwrap_or_else(|| Path::new("stub")).to_path_buf())
        }
        fn version(&self, _exe: &Path) -> Result<VersionInfo, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(VersionInfo { raw: "1.0".into(), detected: "1.0".into(), tested: "1.0".into() })
        }
        fn env_auth_vars(&self) -> &'static [&'static str] { &[] }
        fn tool_name(&self, tool_id: &str) -> String { tool_id.to_string() }
        fn write_tool_config(&self, _path: &Path, _core: &CoreLaunch) -> Result<(), String> { Ok(()) }
        fn args(&self, _model: &str, _tool_config: &Path) -> Vec<String> { Vec::new() }
        fn prepare(&self, _cmd: &mut Command) {}
        fn is_handshake(&self, _line: &Value) -> bool { false }
        fn check_handshake(&self, _line: &Value, _expected_tools: &[String]) -> Result<(), String> { Ok(()) }
        fn check_auth(&self, _line: &Value, _allow_env_auth: bool) -> Result<(), String> { Ok(()) }
        fn handshake_version(&self, _line: &Value) -> Option<String> { None }
        fn is_model_activity(&self, _line: &Value) -> bool { false }
        fn map_line(&self, line: &Value) -> Vec<(String, Value)> { vec![("cli.other".into(), line.clone())] }
    }

    let dir = std::env::temp_dir().join(format!("cli-route-h2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rec = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-cli-h2".into() };
    let mut sink = NoopSink;
    let exe = PathBuf::from("fake-cli");
    let tool_cfg = dir.join("tools.json");
    let core = CoreLaunch { exe: PathBuf::from("fake-core"), env: BTreeMap::new() };

    // Empty / whitespace-only prompt & model fail before vendor.version and write 0 ledger events.
    for (bad_model, bad_prompt) in [("m", ""), ("m", "  \n\t "), ("   ", "hi")] {
        let vendor = CountingVendor(AtomicUsize::new(0));
        let stop = StopHandle::new();
        let mut spec = make_spec("s-cli-h2", &exe, &dir, &tool_cfg, &core);
        spec.model = bad_model;
        spec.prompt = bad_prompt;
        let err = run_turn(&vendor, &rec, &mut sink, &spec, &stop).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(vendor.0.load(Ordering::SeqCst), 0, "vendor.version must not run on bad input");
        assert!(rec.ledger.read_session("s-cli-h2").unwrap().is_empty(), "must write 0 events");
    }

    // Pre-stopped StopHandle returns Stopped BEFORE vendor.version and writes 0 ledger events.
    let vendor = CountingVendor(AtomicUsize::new(0));
    let stop = StopHandle::new();
    stop.stop();
    let spec = make_spec("s-cli-h2", &exe, &dir, &tool_cfg, &core);
    let report = run_turn(&vendor, &rec, &mut sink, &spec, &stop).unwrap();
    assert_eq!(report.end, TurnEnd::Stopped);
    assert_eq!(vendor.0.load(Ordering::SeqCst), 0, "vendor.version must not run when stopped");
    assert!(rec.ledger.read_session("s-cli-h2").unwrap().is_empty(), "pre-stopped CLI turn must write 0 ledger events");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn n1_n2_n4_turn_aborts_on_missing_core_tool_unconfined_builtin_and_claude_result_error() {
    use crate::antigravity::{eager_name, Antigravity};
    use crate::claude::ClaudeCode;

    let dir = std::env::temp_dir().join(format!("cli-route-n1n2n4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ledger = Ledger::open(&dir).unwrap();
    let version = VersionInfo { raw: "1.5.21".into(), detected: "1.5.21".into(), tested: "1.5.14".into() };
    let stop = StopHandle::new();

    // N1a: Antigravity missing core tool `step_record` aborts cleanly (never session.end).
    let rec1 = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-n1a".into() };
    let mut sink = NoopSink;
    rec1.emit_into(&mut sink, "session.start", json!({ "route": "antigravity" }), None).unwrap();
    let agy_lines = [
        json!({"event":"init","conversation_id":"c1","init":{"cwd":"C:/w","tools":["call_mcp_tool","generate_image"],"permission_mode":"request-review"}}),
        json!({"event":"step_update","step_update":{"conversation_id":"c1","step_index":36,"state":"ERROR","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"ServerName":"core","ToolName":"step_record","Arguments":{}},"error":{"message":"tool step_record is not enabled for server core"}}}}),
        json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"done","num_turns":1}}),
    ]
    .iter()
    .map(|v| format!("{v}\n"))
    .collect::<String>();
    let expected = vec![eager_name("step_record")];
    let mut proc1 = StubProc { code: Some(0), killed: false, stop_on_wait: None };
    let r1 = drive_turn_stream(
        &Antigravity::new(),
        &rec1,
        &mut sink,
        &version,
        &expected,
        false,
        &stop,
        &mut Cursor::new(agy_lines.into_bytes()),
        &mut proc1,
    )
    .unwrap();
    assert!(matches!(&r1.end, TurnEnd::Aborted(msg) if msg.contains("step_record")), "{:?}", r1.end);
    assert_eq!(last_kinds(&rec1, 1), ["session.abort"]);

    // N2: Non-denied vendor built-in tool execution aborts fail-closed.
    let rec2 = Recorder { ledger: Ledger::open(&dir).unwrap(), session: "s-n2".into() };
    rec2.emit_into(&mut sink, "session.start", json!({ "route": "antigravity" }), None).unwrap();
    let agy_builtin = [
        json!({"event":"init","conversation_id":"c2","init":{"cwd":"C:/w","tools":["call_mcp_tool","generate_image"],"permission_mode":"request-review"}}),
        json!({"event":"step_update","step_update":{"conversation_id":"c2","step_index":5,"state":"DONE","step_type":"tool","tool_name":"generate_image","tool_info":{"name":"generate_image","parameters":{"prompt":"cat"}}}}),
        json!({"event":"result","result":{"conversation_id":"c2","status":"SUCCESS","response":"done","num_turns":1}}),
    ]
    .iter()
    .map(|v| format!("{v}\n"))
    .collect::<String>();
    let mut proc2 = StubProc { code: Some(0), killed: false, stop_on_wait: None };
    let r2 = drive_turn_stream(
        &Antigravity::new(),
        &rec2,
        &mut sink,
        &version,
        &expected,
        false,
        &stop,
        &mut Cursor::new(agy_builtin.into_bytes()),
        &mut proc2,
    )
    .unwrap();
    assert!(matches!(&r2.end, TurnEnd::Aborted(msg) if msg.contains("generate_image")), "{:?}", r2.end);
    assert_eq!(last_kinds(&rec2, 1), ["session.abort"]);

    // N4: Claude Code is_error:true with error text in `result` (no `error` field) preserves auth message.
    let rec3 = Recorder { ledger, session: "s-n4".into() };
    rec3.emit_into(&mut sink, "session.start", json!({ "route": "claude-code-cli" }), None).unwrap();
    let claude_lines = [
        json!({"type":"system","subtype":"init","session_id":"c3","tools":["mcp__core__step_record"],"mcp_servers":[{"name":"core","status":"connected"}],"apiKeySource":"none"}),
        json!({"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: OAuth session expired and could not be refreshed","num_turns":1}),
    ]
    .iter()
    .map(|v| format!("{v}\n"))
    .collect::<String>();
    let claude_expected = vec!["mcp__core__step_record".to_string()];
    let mut proc3 = StubProc { code: Some(0), killed: false, stop_on_wait: None };
    let r3 = drive_turn_stream(
        &ClaudeCode,
        &rec3,
        &mut sink,
        &version,
        &claude_expected,
        false,
        &stop,
        &mut Cursor::new(claude_lines.into_bytes()),
        &mut proc3,
    )
    .unwrap();
    match &r3.end {
        TurnEnd::Aborted(msg) => {
            assert!(msg.contains("Failed to authenticate"), "{msg}");
            assert!(msg.contains("sign-in expired"), "{msg}");
        }
        other => panic!("expected Aborted, got {other:?}"),
    }
    let abort_ev = rec3.ledger.read_session("s-n4").unwrap().pop().unwrap();
    assert_eq!(abort_ev.kind, "session.abort");
    assert!(abort_ev.payload["reason"].as_str().unwrap().contains("Failed to authenticate"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repeated_intermediate_agy_tool_frames_remain_referenced_on_interruption_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let session = "tool-frames";
    let rec = Recorder {ledger: Ledger::open(dir.path()).unwrap(),session: session.into()};
    let mut sink = NoopSink;
    let version = VersionInfo{raw:"simulated".into(),detected:"1".into(),tested:"1".into()};
    let lines = [
        json!({"event":"init","init":{"permission_mode":"request-review","tools":["mcp_core_test"]}}),
        json!({"event":"step_update","step_update":{"step_index":1,"step_type":"tool","tool_name":"mcp_core_test","state":"RUNNING"}}),
        json!({"event":"step_update","step_update":{"step_index":1,"step_type":"tool","tool_name":"mcp_core_test","state":"RUNNING","progress":1}}),
    ].map(|v|v.to_string()).join("\n");
    for i in 0..3 {
        rec.emit_into(&mut sink,if i==0 {"session.start"} else {"session.resume"},json!({}),None).unwrap();
        let mut reader=Cursor::new(lines.as_bytes());
        let mut proc=StubProc{code:Some(1),killed:false,stop_on_wait:None};
        let report=drive_turn_stream(&crate::antigravity::Antigravity::new(),&rec,&mut sink,&version,
            &["mcp_core_test".into()],false,&StopHandle::new(),&mut reader,&mut proc).unwrap();
        assert!(matches!(report.end,TurnEnd::Aborted(_)));
    }
    drop(rec);
    let db=Ledger::open(dir.path()).unwrap();
    let report=db.verify_all().unwrap();
    assert_eq!(report.unreferenced_blobs,0);
    assert_eq!(report.blobs_verified,3);
    let (events,blobs)=db.backup_session(session).unwrap();
    assert_eq!(blobs.len(),3);
    assert_eq!(events.iter().filter(|e|e.kind=="cli.frame").count(),3);
}
