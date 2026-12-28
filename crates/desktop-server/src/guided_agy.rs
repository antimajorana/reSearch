//! A single text exchange. The Solve loop owns accounting and persistence.
use crate::cli_turn::{is_cli_auth_error, record_cli_turn_auth, CliRouteKind};
use crate::state::DesktopState;
use agent::transport::*;
use cli_route::antigravity::{self as agy, Antigravity};
use cli_route::{TurnEnd, VendorCli};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use worker::sandbox::JobObjectSandbox;

const LIMIT: u64 = 8 * 1024 * 1024;
const NAME: &str = "re-search-guided";
const AGENT: &str = "---\nname: re-search-guided\ndescription: One text-only mathematics reply.\nmainAgent: true\nsubagent: false\ncommandExecutionPolicy: off\nskills: []\nplugins: []\n---\nReply in text only. Never invoke tools, agents, files, terminals, web access or MCP.\n";

pub(super) struct GuidedAgy {
    state: Arc<DesktopState>,
    exe: PathBuf,
    model: String,
    version: String,
}

fn auth_guard(state: &DesktopState) -> Result<(), String> {
    agy::check_env_auth(&|key| {
        if key == agy::ALLOW_ENV_AUTH_VAR {
            std::env::var_os(key)
        } else {
            std::env::var_os(key).or_else(|| state.env_var(key))
        }
    })
    .map(|_| ())
}

impl GuidedAgy {
    pub(super) fn connect(state: &Arc<DesktopState>, model: &str) -> Result<Self, String> {
        auth_guard(state)?;
        if !agy::valid_model_id(model) || model.to_ascii_lowercase().contains("orchestrator") {
            return Err("Select a single Antigravity model in Edit setup.".into());
        }
        let status = crate::antigravity::agy_status(state);
        if !status.connected {
            return Err(status.status);
        }
        Ok(Self {
            state: Arc::clone(state),
            exe: status
                .exe
                .ok_or("Install agy and sign in first.")?
                .canonicalize()
                .map_err(|e| e.to_string())?,
            version: status.version.unwrap_or_default(),
            model: model.to_string(),
        })
    }
}

// Use the existing sandbox and headless flags. No core, no relay, no tool grants.
fn command(exe: &Path, model: &str, work: &Path) -> Result<Command, String> {
    let agents = work.join(".agents/agents");
    std::fs::create_dir_all(&agents).map_err(|e| e.to_string())?;
    std::fs::write(agents.join(format!("{NAME}.md")), AGENT).map_err(|e| e.to_string())?;
    std::fs::write(work.join(agy::TOOL_CONFIG_REL), r#"{"mcpServers":{}}"#)
        .map_err(|e| e.to_string())?;
    let mut settings = agy::session_settings();
    settings["permissions"]["allow"] = json!([]);
    settings["permissions"]["deny"]
        .as_array_mut()
        .unwrap()
        .extend([json!("mcp(*)"), json!("unsandboxed(*)")]);
    let mut args = agy::agy_args(model);
    for i in 1..args.len() {
        match args[i - 1].as_str() {
            "--settings" => args[i] = settings.to_string(),
            "--agent" => args[i] = NAME.into(),
            _ => {}
        }
    }
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(work)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(cmd)
}

fn err(kind: TransportErrorKind, message: impl Into<String>) -> TransportError {
    TransportError {
        kind,
        message: message.into(),
        status: None,
        raw_body: None,
    }
}
fn invalid(message: impl Into<String>) -> TransportError {
    err(TransportErrorKind::MalformedResponse, message)
}
fn io(e: std::io::Error) -> TransportError {
    err(
        TransportErrorKind::Config,
        format!("Could not run Antigravity: {e}"),
    )
}
#[derive(Default)]
struct Stream {
    vendor: Antigravity,
    ready: bool,
    actual_model: Option<String>,
    text: Option<String>,
    result: Option<Value>,
}
impl Stream {
    fn accept(&mut self, line: &Value) -> Result<(), TransportError> {
        if self.result.is_some() {
            return Err(invalid("Unexpected data after the Antigravity result."));
        }
        if self.vendor.is_handshake(line) {
            if self.ready {
                return Err(invalid("Duplicate Antigravity handshake."));
            }
            self.vendor.check_handshake(line, &[]).map_err(invalid)?;
            self.actual_model = agy::body(line, "init")["model"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            self.ready = true;
            return Ok(());
        }
        let step = agy::body(line, "step_update");
        if step["step_type"] == "tool"
            || step["tool_info"].is_object()
            || step["tool_name"].as_str().is_some_and(|s| !s.is_empty())
        {
            return Err(invalid("Antigravity reported a tool request. Guided Solve stopped without accepting a step."));
        }
        if line["event"] == "result" || line["event"] == "error" {
            let result = agy::body(line, "result");
            if result["status"] != "SUCCESS"
                || !result["error"].as_str().unwrap_or("").is_empty()
                || result["error"].is_object()
                || result["finished_reason"] == "print_timeout"
            {
                if is_cli_auth_error(&line.to_string()) {
                    return Err(err(TransportErrorKind::Auth,"Antigravity authentication required. Run agy to sign in and refresh the connection."));
                }
                return Err(invalid("Antigravity returned an error or an incomplete reply. Check the selected model and sign-in, then retry."));
            }
        }
        if !self.ready {
            return Err(invalid(
                "No verified Antigravity handshake before the response.",
            ));
        }
        for (kind, payload) in self.vendor.map_line(line) {
            match kind.as_str(){
                "model.text" if self.text.is_none()=>self.text=payload["text"].as_str().map(str::to_owned),
                "cli.result" if payload["is_error"]==false && payload["num_turns"].as_u64().unwrap_or(1)<=1=> self.result=Some(payload),
                "cli.step" | "cli.delta" => {},
                _=>return Err(invalid("Unexpected tool, extra turn or invalid Antigravity event. No step was accepted.")),
            }
        }
        Ok(())
    }
    fn finish(self, model: &str, version: &str) -> Result<ModelResponse, TransportError> {
        if self
            .actual_model
            .as_deref()
            .is_some_and(|id| !id.eq_ignore_ascii_case(model))
        {
            return Err(invalid("The Antigravity CLI reported a different model. Refresh the catalog and retry with the intended model."));
        }
        let result = self.result.ok_or_else(|| {
            invalid("Antigravity exited without a complete result. Retry this turn.")
        })?;
        let text = result["result"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or(self.text.as_deref())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| invalid("Antigravity returned no written step."))?
            .to_owned();
        let usage = result["usage"].clone();
        let raw_body=json!({"model":model,"provider":agy::ROUTE,"cli_version":version,"response":text,"usage":usage,
            "permission_mode":agy::EXPECTED_PERMISSION_MODE,"tools":[]}).to_string().into_bytes();
        Ok(ModelResponse {
            raw_body,
            id: None,
            model: model.to_string(),
            stop_reason: StopReason::EndTurn,
            content: vec![ContentBlock::Text { text }],
            usage,
        })
    }
}
fn receive(stdout: impl Read, tx: mpsc::SyncSender<Result<Value, TransportError>>) {
    let mut reader = BufReader::new(stdout.take(LIMIT + 1));
    let mut used = 0;
    loop {
        let mut line = Vec::new();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return,
            Ok(n) => used += n as u64,
            Err(e) => {
                let _ = tx.send(Err(io(e)));
                return;
            }
        }
        if used > LIMIT {
            let _ = tx.send(Err(err(
                TransportErrorKind::OversizedResponse,
                "Antigravity output exceeded the safety limit.",
            )));
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let event = serde_json::from_slice(&line)
            .map_err(|_| invalid("Invalid JSON in the Antigravity response."));
        if tx.send(event).is_err() {
            return;
        }
    }
}

impl GuidedAgy {
    fn exchange(
        &self,
        req: &PreparedRequest,
        observer: &dyn StreamObserver,
    ) -> Result<ModelResponse, TransportError> {
        if observer.is_cancelled() {
            return Err(TransportError::cancelled());
        }
        auth_guard(&self.state).map_err(|e| err(TransportErrorKind::Config, e))?;
        let tmp = tempfile::Builder::new()
            .prefix("reSearch-guided-")
            .tempdir()
            .map_err(io)?;
        let cmd = command(&self.exe, &self.model, tmp.path())
            .map_err(|e| err(TransportErrorKind::Config, e))?;
        let mut job = JobObjectSandbox.spawn_command(cmd).map_err(io)?;
        let mut input = job
            .child()
            .stdin
            .take()
            .ok_or_else(|| invalid("Missing Antigravity input pipe."))?;
        let stdout = job
            .child()
            .stdout
            .take()
            .ok_or_else(|| invalid("Missing Antigravity output pipe."))?;
        let (tx, rx) = mpsc::sync_channel(16);
        let reader = std::thread::spawn(move || receive(stdout, tx));
        let body = req.body.clone();
        let writer = std::thread::spawn(move || input.write_all(&body));
        let deadline = Instant::now() + Duration::from_secs(300);
        let result = (|| {
            let mut stream = Stream::default();
            loop {
                if observer.is_cancelled() {
                    return Err(TransportError::cancelled());
                }
                if Instant::now() >= deadline {
                    return Err(invalid(
                        "Antigravity did not finish in five minutes. Retry or split this step.",
                    ));
                }
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(line) => stream.accept(&line?)?,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if let Some(s) = job.child().try_wait().map_err(io)? {
                            if !s.success() {
                                return Err(invalid("Antigravity exited unsuccessfully. Check sign-in and CLI compatibility."));
                            }
                            return stream.finish(&self.model, &self.version);
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        })();
        drop(rx);
        job.kill_tree();
        let read_ok = reader.join().is_ok();
        let write_ok = matches!(writer.join(), Ok(Ok(())));
        let reply = result?;
        if observer.is_cancelled() {
            return Err(TransportError::cancelled());
        }
        if !write_ok || !read_ok {
            return Err(invalid("Antigravity stream interrupted."));
        }
        Ok(reply)
    }
}
impl Transport for GuidedAgy {
    fn info(&self) -> TransportInfo {
        TransportInfo {
            provider: agy::ROUTE,
            endpoint: format!("agy {} (guided, text only)", self.version),
            api_key_env: "none".into(),
        }
    }
    fn prepare_request(&self, req: &ModelRequest) -> Result<PreparedRequest, TransportError> {
        if req.model != self.model || !req.tools.is_empty() {
            return Err(invalid(
                "Guided Antigravity requires a single text-only request.",
            ));
        }
        let [Message {
            role: Role::User,
            content,
        }] = req.messages.as_slice()
        else {
            return Err(invalid("Expected one guided direction."));
        };
        let [ContentBlock::Text { text }] = content.as_slice() else {
            return Err(invalid("Expected text in guided Solve."));
        };
        let system = req
            .system
            .as_deref()
            .ok_or_else(|| invalid("Missing guided instructions."))?;
        Ok(PreparedRequest {
            body: agy::user_event(&format!("{system}\n\n{text}")),
        })
    }
    fn send_prepared(&self, p: &PreparedRequest) -> Result<ModelResponse, TransportError> {
        self.send_prepared_streaming(p, &mut NoopStreamObserver)
    }
    fn send_prepared_streaming(
        &self,
        p: &PreparedRequest,
        obs: &mut dyn StreamObserver,
    ) -> Result<ModelResponse, TransportError> {
        let outcome = self.exchange(p, obs);
        let end = match &outcome {
            Ok(_) => TurnEnd::Completed {
                exit_code: Some(0),
                init_verified: true,
            },
            Err(e) if e.kind == TransportErrorKind::Auth => TurnEnd::Aborted(e.message.clone()),
            _ => return outcome,
        };
        record_cli_turn_auth(&self.state, CliRouteKind::Antigravity, &end);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn init() -> Value {
        json!({"event":"init","init":{"tools":["run_command","call_mcp_tool"],"permission_mode":"request-review"}})
    }
    fn result() -> Value {
        json!({"event":"result","result":{"status":"SUCCESS","num_turns":1,"usage":{"output_tokens":5}}})
    }
    #[test]
    fn a_model_substitution_cannot_be_recorded_as_a_second_opinion() {
        let mut s = Stream::default();
        let mut start = init();
        start["init"]["model"] = json!("original");
        s.accept(&start).unwrap();
        s.accept(&result()).unwrap();
        assert!(s
            .finish("reviewer", "simulated")
            .err()
            .unwrap()
            .message
            .contains("different model"));
    }
    #[test]
    fn only_a_complete_single_text_response_can_be_accepted() {
        let mut s = Stream::default();
        s.accept(&init()).unwrap();
        for (state, text) in [("RUNNING", "Long"), ("DONE", "Long equation")] {
            s.accept(&json!({"event":"step_update","step_update":{"state":state,"text_delta":text,"step_index":1,"step_type":"agent_response"}})).unwrap();
        }
        s.accept(&result()).unwrap();
        let reply = s.finish("model", "simulated").unwrap();
        assert_eq!(
            reply.content,
            vec![ContentBlock::Text {
                text: "Long equation".into()
            }]
        );
        assert_eq!(reply.usage["output_tokens"], 5);
        assert!(Stream::default().accept(&result()).is_err());
        let mut bad = init();
        bad["init"]["permission_mode"] = json!("auto");
        assert!(Stream::default().accept(&bad).is_err());
        bad = init();
        bad["init"]["tools"] = json!(["mcp_core_solve_finish"]);
        assert!(Stream::default().accept(&bad).is_err());
        for v in [
            json!({"event":"step_update","step_update":{"step_type":"tool"}}),
            json!({"event":"step_update","step_update":{"tool_name":"read_file","step_type":"agent_response"}}),
            json!({"event":"result","result":{"status":"SUCCESS","num_turns":2}}),
            json!({"event":"result","result":{"status":"SUCCESS","finished_reason":"print_timeout"}}),
        ] {
            let mut s = Stream::default();
            s.accept(&init()).unwrap();
            assert!(s.accept(&v).is_err());
        }
        assert!(Stream::default().finish("model", "simulated").is_err());
    }
    #[test]
    fn empty_config_has_no_core_credentials_and_no_allowed_tool() {
        let dir = tempfile::tempdir().unwrap();
        let cmd = command(Path::new("agy"), "model", dir.path()).unwrap();
        let args = cmd
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect::<Vec<_>>();
        let settings: Value =
            serde_json::from_str(args[args.iter().position(|a| *a == "--settings").unwrap() + 1])
                .unwrap();
        assert_eq!(settings["permissions"]["allow"], json!([]));
        assert!(settings["permissions"]["deny"]
            .as_array()
            .unwrap()
            .contains(&json!("mcp(*)")));
        assert!(args.contains(&"--sandbox") && args.contains(&"--disable-slash-commands"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(agy::TOOL_CONFIG_REL)).unwrap(),
            r#"{"mcpServers":{}}"#
        );
    }
}
