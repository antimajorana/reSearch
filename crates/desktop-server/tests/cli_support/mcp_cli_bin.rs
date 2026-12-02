// Standalone MCP-capable test CLI executable (Claude Code & Antigravity stand-in).
// Zero external crate dependencies; compiled once per test process with `rustc --edition 2021`.
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

mod mcp_cli_json;
use mcp_cli_json::{quote_json, Json};

struct McpProc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpProc {
    fn spawn(cmd_path: &str, args: &[String], env_map: &BTreeMap<String, String>) -> Self {
        let mut cmd = Command::new(cmd_path);
        cmd.args(args);
        for key in [
            "CORE_SOLVE_ROLE",
            "CORE_TOOL_PROFILE",
            "CORE_SESSION",
            "CORE_DATA_DIR",
            "CORE_ENABLE_RESEARCH_TOOLS",
            "CORE_PYTHON",
            "CORE_WORKER_SCRIPT",
            "CORE_SCRATCH",
            "CORE_PYCACHE",
            "CORE_CHECK_SCRATCH",
            "CORE_CHECK_PYCACHE",
            "CORE_VERIFIER_SCRATCH",
            "CORE_VERIFIER_PYCACHE",
            "CORE_APPROVAL_ADDR",
            "CORE_SESSION_TOKEN",
            "CORE_VERIFIER_TARGETS",
            "CORE_VERIFIER_BATCH_ID",
            "CORE_VERIFIER_PROVIDER",
            "CORE_VERIFIER_MODEL",
            "CORE_VERIFIER_RAW_BLOB",
        ] {
            cmd.env_remove(key);
        }
        for (k, v) in env_map {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap_or_else(|e| panic!("spawn `{cmd_path}` failed: {e}"));
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout, next_id: 1 }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn req(&mut self, method: &str, params_json: &str) -> Json {
        let id = self.next_id;
        self.next_id += 1;
        let payload = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":{},\"params\":{params_json}}}",
            quote_json(method)
        );
        self.send(&payload);
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).expect("read core stdout");
            if n == 0 {
                let mut err_buf = String::new();
                if let Some(mut se) = self.child.stderr.take() {
                    let _ = se.read_to_string(&mut err_buf);
                }
                panic!("core.exe closed stdout during `{method}`; stderr: {err_buf}");
            }
            if line.trim().is_empty() {
                continue;
            }
            let parsed = Json::parse(line.trim()).unwrap_or_else(|e| panic!("bad core json `{line}`: {e}"));
            if parsed.get("id").is_some() {
                return parsed;
            }
        }
    }

    fn call_tool(&mut self, name: &str, args_json: &str) -> (bool, String) {
        let params = format!("{{\"name\":{},\"arguments\":{args_json}}}", quote_json(name));
        let resp = self.req("tools/call", &params);
        if let Some(err) = resp.get("error") {
            return (true, err.to_json_string());
        }
        let result = resp.get("result").expect("tools/call missing result");
        let is_err = result.get("isError").and_then(Json::as_bool).unwrap_or(false);
        let text = result
            .get("content")
            .and_then(Json::as_arr)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("text"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        (is_err, text)
    }
}

fn here() -> PathBuf {
    std::env::current_exe().unwrap().parent().unwrap().to_path_buf()
}

fn read_opt(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

fn subst_vars(
    mut s: String,
    last_call_ref: &str,
    last_entry_id: &str,
    last_check_id: &str,
    target0: &str,
    claimed_step: &str,
    entry_ids: &[String],
    check_ids: &[String],
) -> String {
    s = s.replace("__LAST_CALL_REF__", last_call_ref);
    s = s.replace("__LAST_ENTRY_ID__", last_entry_id);
    s = s.replace("__LAST_CHECK_ID__", last_check_id);
    s = s.replace("__TARGET_0__", target0);
    s = s.replace("__CLAIMED_STEP__", claimed_step);
    for (idx, eid) in entry_ids.iter().enumerate() {
        s = s.replace(&format!("__STEP_{idx}__"), eid);
    }
    for (idx, cid) in check_ids.iter().enumerate() {
        s = s.replace(&format!("__CHECK_{idx}__"), cid);
    }
    s
}

fn main() {
    let dir = here();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("invocations.txt")) {
        let _ = writeln!(log, "{}", args.join(" "));
    }
    if args.iter().any(|a| a == "--version") {
        let def = if read_opt(&dir, "mode.txt").as_deref().map(str::trim) == Some("antigravity") {
            "1.5.14"
        } else {
            "2.1.318 (Claude Code)"
        };
        println!("{}", read_opt(&dir, "version.txt").unwrap_or_else(|| def.into()).trim());
        return;
    }
    if args.first().map(String::as_str) == Some("models") {
        let text = read_opt(&dir, "models.txt")
            .unwrap_or_else(|| "gemini-3.8-flash-medium\tGemini 3.8 Flash\nclaude-opus-5-5-medium\tClaude Opus 5.5\n".into());
        print!("{text}");
        return;
    }
    if args.first().map(String::as_str) == Some("auth")
        && args.get(1).map(String::as_str) == Some("status")
    {
        let text = read_opt(&dir, "auth_status.json")
            .unwrap_or_else(|| r#"{"loggedIn":true,"authMethod":"claude.ai"}"#.into());
        println!("{}", text.trim());
        return;
    }

    let _ = std::fs::write(dir.join("argv.txt"), args.join("\n"));
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    let _ = std::fs::write(dir.join("stdin.txt"), &input);

    let mcp_flag = args.iter().position(|a| a == "--mcp-config").and_then(|i| args.get(i + 1)).cloned();
    let is_claude = mcp_flag.is_some();
    let mcp_path = mcp_flag
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap().join(".agents").join("mcp_config.json"));
    let mcp_raw = std::fs::read_to_string(&mcp_path)
        .unwrap_or_else(|e| panic!("failed to read mcp config {}: {e}", mcp_path.display()));
    let _ = std::fs::write(dir.join("mcp_copy.json"), &mcp_raw);

    let cfg_json = Json::parse(&mcp_raw).expect("parse mcp_config");
    let core_srv = cfg_json.get("mcpServers").and_then(|m| m.get("core")).expect("mcpServers.core");
    let core_cmd = core_srv.get("command").and_then(Json::as_str).expect("core.command").to_string();
    let core_args: Vec<String> = core_srv
        .get("args")
        .and_then(Json::as_arr)
        .map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let mut core_env = BTreeMap::new();
    if let Some(pairs) = core_srv.get("env").and_then(Json::as_obj) {
        for (k, v) in pairs {
            if let Some(sv) = v.as_str() {
                core_env.insert(k.clone(), sv.to_string());
            }
        }
    }

    let is_verifier = core_env.get("CORE_SOLVE_ROLE").map(String::as_str) == Some("verifier");
    let target0 = core_env
        .get("CORE_VERIFIER_TARGETS")
        .and_then(|raw| Json::parse(raw).ok())
        .and_then(|j| j.as_arr().and_then(|a| a.first()).and_then(Json::as_str).map(str::to_string))
        .unwrap_or_default();
    let _ = std::fs::write(
        dir.join(if is_verifier { "verifier_mcp_copy.json" } else { "solver_mcp_copy.json" }),
        &mcp_raw,
    );

    let mut proc = McpProc::spawn(&core_cmd, &core_args, &core_env);
    let init_resp = proc.req(
        "initialize",
        "{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{},\"clientInfo\":{\"name\":\"mcp-e2e\",\"version\":\"0.1.0\"}}",
    );
    assert!(init_resp.get("result").is_some(), "initialize failed: {}", init_resp.to_json_string());
    proc.send("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":{}}");

    let list_resp = proc.req("tools/list", "{}");
    let listed_tools: Vec<String> = list_resp
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Json::as_arr)
        .expect("tools/list tools array")
        .iter()
        .filter_map(|t| t.get("name").and_then(Json::as_str).map(str::to_string))
        .collect();

    let plan_name = if is_verifier && dir.join("verifier_plan.txt").exists() {
        "verifier_plan.txt"
    } else if !is_verifier && dir.join("solver_plan.txt").exists() {
        "solver_plan.txt"
    } else {
        "plan.txt"
    };
    let plan = read_opt(&dir, plan_name).unwrap_or_default();
    let mut final_text = String::from("Completed via real MCP core.");
    let mut last_call_ref = String::new();
    let mut last_entry_id = String::new();
    let mut last_check_id = String::new();
    let mut claimed_step = String::new();
    let mut entry_ids: Vec<String> = Vec::new();
    let mut check_ids: Vec<String> = Vec::new();
    let mut trace_calls: Vec<Json> = Vec::new();

    for raw_line in plan.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(txt) = line.strip_prefix("FINAL_TEXT ") {
            final_text = txt.to_string();
            continue;
        }
        if line == "EXPECT_VERIFIER_TOOLS" {
            let expected = [
                "check_run",
                "expr_show",
                "ledger_query",
                "read_paper_lines",
                "report_verdict",
                "search_paper_passages",
                "sympy_eval",
            ];
            let mut got = listed_tools.clone();
            got.sort();
            let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
            assert_eq!(got, exp, "verifier tools/list mismatch");
            continue;
        }
        let (expect_err, rest) = if let Some(r) = line.strip_prefix("CALL_EXPECT_ERR ") {
            (true, r)
        } else if let Some(r) = line.strip_prefix("CALL ") {
            (false, r)
        } else {
            panic!("unknown plan directive: {line}");
        };
        let (tool, raw_args) = rest.split_once(' ').unwrap_or((rest, "{}"));
        let sub_args = subst_vars(
            raw_args.to_string(),
            &last_call_ref,
            &last_entry_id,
            &last_check_id,
            &target0,
            &claimed_step,
            &entry_ids,
            &check_ids,
        );
        let (is_err, text) = proc.call_tool(tool, sub_args.trim());
        trace_calls.push(Json::Obj(vec![
            ("tool".into(), Json::Str(tool.into())),
            ("is_error".into(), Json::Bool(is_err)),
            ("text".into(), Json::Str(text.clone())),
        ]));
        if expect_err {
            assert!(is_err, "expected MCP tool `{tool}` to fail, got ok: {text}");
            continue;
        }
        assert!(!is_err, "MCP tool `{tool}` failed unexpectedly: {text}");
        if let Ok(parsed) = Json::parse(&text) {
            if let Some(cr) = parsed.get("tool_call_ref").and_then(Json::as_str) {
                last_call_ref = cr.to_string();
            }
            if tool == "step_record" {
                if let Some(eid) = parsed.get("entry_id").and_then(Json::as_str) {
                    last_entry_id = eid.to_string();
                    entry_ids.push(last_entry_id.clone());
                }
            }
            if tool == "check_run" {
                if let Some(cid) = parsed.get("check_id").and_then(Json::as_str) {
                    last_check_id = cid.to_string();
                    check_ids.push(last_check_id.clone());
                }
            }
            if tool == "ledger_query" {
                if let Some(arr) = parsed.get("entries").and_then(Json::as_arr) {
                    for ent in arr {
                        let is_sym = ent.get("entry_type").and_then(Json::as_str) == Some("symbolic_computation");
                        let has_claims = ent.get("claims").and_then(Json::as_arr).is_some_and(|c| !c.is_empty());
                        if is_sym || has_claims {
                            if let Some(eid) = ent.get("entry_id").and_then(Json::as_str) {
                                claimed_step = eid.to_string();
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    drop(proc.stdin);
    let _ = proc.child.wait();

    let trace_json = Json::Obj(vec![
        (
            "tools".into(),
            Json::Arr(listed_tools.iter().map(|t| Json::Str(t.clone())).collect()),
        ),
        ("calls".into(), Json::Arr(trace_calls)),
    ]);
    let trace_name = if is_verifier { "verifier_trace.json" } else { "solver_trace.json" };
    let _ = std::fs::write(dir.join(trace_name), trace_json.to_json_string());

    let mut out = io::stdout().lock();
    if is_claude {
        let init_tools = Json::Arr(
            listed_tools.iter().map(|t| Json::Str(format!("mcp__core__{t}"))).collect(),
        );
        let init_line = Json::Obj(vec![
            ("type".into(), Json::Str("system".into())),
            ("subtype".into(), Json::Str("init".into())),
            ("tools".into(), init_tools),
            (
                "mcp_servers".into(),
                Json::Arr(vec![Json::Obj(vec![
                    ("name".into(), Json::Str("core".into())),
                    ("status".into(), Json::Str("connected".into())),
                ])]),
            ),
            ("model".into(), Json::Str("claude-sonnet-4-6".into())),
            ("claude_code_version".into(), Json::Str("2.1.318".into())),
            ("apiKeySource".into(), Json::Str("none".into())),
            ("session_id".into(), Json::Str("mcp-e2e".into())),
        ]);
        let asst_line = Json::Obj(vec![
            ("type".into(), Json::Str("assistant".into())),
            (
                "message".into(),
                Json::Obj(vec![(
                    "content".into(),
                    Json::Arr(vec![Json::Obj(vec![
                        ("type".into(), Json::Str("text".into())),
                        ("text".into(), Json::Str(final_text.clone())),
                    ])]),
                )]),
            ),
        ]);
        let res_line = Json::Obj(vec![
            ("type".into(), Json::Str("result".into())),
            ("subtype".into(), Json::Str("success".into())),
            ("is_error".into(), Json::Bool(false)),
            ("result".into(), Json::Str(final_text)),
            ("num_turns".into(), Json::Num("1".into())),
            ("duration_ms".into(), Json::Num("5".into())),
        ]);
        writeln!(out, "{}", init_line.to_json_string()).unwrap();
        writeln!(out, "{}", asst_line.to_json_string()).unwrap();
        writeln!(out, "{}", res_line.to_json_string()).unwrap();
    } else {
        let init_tools = Json::Arr(
            listed_tools.iter().map(|t| Json::Str(format!("mcp_core_{t}"))).collect(),
        );
        let init_line = Json::Obj(vec![
            ("event".into(), Json::Str("init".into())),
            ("conversation_id".into(), Json::Str("c-mcp".into())),
            (
                "init".into(),
                Json::Obj(vec![
                    ("cwd".into(), Json::Str(".".into())),
                    ("tools".into(), init_tools),
                    ("permission_mode".into(), Json::Str("request-review".into())),
                    ("model".into(), Json::Str("gemini-3.8-flash-medium".into())),
                ]),
            ),
        ]);
        let step_line = Json::Obj(vec![
            ("event".into(), Json::Str("step_update".into())),
            (
                "step_update".into(),
                Json::Obj(vec![
                    ("conversation_id".into(), Json::Str("c-mcp".into())),
                    ("step_index".into(), Json::Num("0".into())),
                    ("state".into(), Json::Str("DONE".into())),
                    ("step_type".into(), Json::Str("CORTEX_STEP_TYPE_PLANNER_RESPONSE".into())),
                    (
                        "planner_response".into(),
                        Json::Obj(vec![("response".into(), Json::Str(final_text.clone()))]),
                    ),
                ]),
            ),
        ]);
        let res_line = Json::Obj(vec![
            ("event".into(), Json::Str("result".into())),
            (
                "result".into(),
                Json::Obj(vec![
                    ("conversation_id".into(), Json::Str("c-mcp".into())),
                    ("status".into(), Json::Str("SUCCESS".into())),
                    ("response".into(), Json::Str(final_text)),
                    ("num_turns".into(), Json::Num("1".into())),
                    ("duration_seconds".into(), Json::Num("0.1".into())),
                ]),
            ),
        ]);
        writeln!(out, "{}", init_line.to_json_string()).unwrap();
        writeln!(out, "{}", step_line.to_json_string()).unwrap();
        writeln!(out, "{}", res_line.to_json_string()).unwrap();
    }
    out.flush().unwrap();
}
