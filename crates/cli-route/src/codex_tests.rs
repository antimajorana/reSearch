use super::*;
use std::collections::{BTreeMap, HashMap};

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let map: HashMap<String, OsString> =
        pairs.iter().map(|(k, v)| (k.to_string(), OsString::from(*v))).collect();
    move |n: &str| map.get(n).cloned()
}

#[test]
fn version_parsing_extracts_semver_token() {
    assert_eq!(parse_cli_version("codex-cli 0.48.0"), "0.48.0");
    assert_eq!(parse_cli_version("0.48.0"), "0.48.0");
    assert_eq!(parse_cli_version("codex-cli v0.48.0"), "0.48.0");
    assert_eq!(parse_cli_version("codex 0.48.0-beta.1 (linux)"), "0.48.0-beta.1");
    assert_eq!(parse_cli_version("   "), "");
    assert_eq!(parse_cli_version("custom-build"), "custom-build");
}

#[test]
fn locate_prefers_explicit_then_env_then_path() {
    let tmp = tempfile::tempdir().unwrap();
    let bin_dir = tmp.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    #[cfg(windows)]
    let bin_file = bin_dir.join("codex.exe");
    #[cfg(not(windows))]
    let bin_file = bin_dir.join("codex");
    std::fs::write(&bin_file, b"").unwrap();

    let path_var = bin_dir.to_string_lossy().into_owned();
    assert_eq!(
        CodexCli.locate(Some(Path::new("/explicit/codex")), &env_of(&[("RE_SEARCH_CODEX", "/env/codex"), ("PATH", &path_var)])).unwrap(),
        PathBuf::from("/explicit/codex")
    );
    assert_eq!(
        CodexCli.locate(None, &env_of(&[("RE_SEARCH_CODEX", "/env/codex"), ("PATH", &path_var)])).unwrap(),
        PathBuf::from("/env/codex")
    );
    assert_eq!(CodexCli.locate(None, &env_of(&[("PATH", &path_var)])).unwrap(), bin_file);
    assert!(CodexCli.locate(None, &env_of(&[])).unwrap_err().contains("RE_SEARCH_CODEX"));
}

#[test]
fn write_tool_config_renders_escaped_toml_and_json_privately() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = BTreeMap::new();
    env.insert("CORE_SESSION".to_string(), "s-\"1\"\nline2".to_string());
    env.insert("BAD.KEY".to_string(), "C:\\path\\to\\val".to_string());
    env.insert("CTRL".to_string(), "a\tb\u{0007}c".to_string());
    let core = CoreLaunch {
        exe: PathBuf::from("C:\\Program Files\\reSearch\\\"core\".exe"),
        env,
    };

    let toml_path = tmp.path().join("nested").join("config.toml");
    CodexCli.write_tool_config(&toml_path, &core).unwrap();
    let toml_text = std::fs::read_to_string(&toml_path).unwrap();
    assert_eq!(toml_text, codex_mcp_toml(&core));
    assert!(toml_text.contains("[mcp_servers.core]\n"), "{toml_text}");
    assert!(toml_text.contains("command = \"C:\\\\Program Files\\\\reSearch\\\\\\\"core\\\".exe\"\n"), "{toml_text}");
    assert!(toml_text.contains("args = []\n"), "{toml_text}");
    assert!(toml_text.contains("[mcp_servers.core.env]\n"), "{toml_text}");
    assert!(toml_text.contains("CORE_SESSION = \"s-\\\"1\\\"\\nline2\"\n"), "{toml_text}");
    assert!(toml_text.contains("\"BAD.KEY\" = \"C:\\\\path\\\\to\\\\val\"\n"), "{toml_text}");
    assert!(toml_text.contains("CTRL = \"a\\tb\\u0007c\"\n"), "{toml_text}");

    let json_path = tmp.path().join("sub").join("mcp.json");
    CodexCli.write_tool_config(&json_path, &core).unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(&json_path).unwrap()).unwrap();
    assert_eq!(v["mcp_servers"].as_object().unwrap().len(), 1);
    assert_eq!(v["mcp_servers"]["core"]["command"], "C:\\Program Files\\reSearch\\\"core\".exe");
    assert_eq!(v["mcp_servers"]["core"]["env"]["CORE_SESSION"], "s-\"1\"\nline2");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&toml_path, &json_path] {
            let mode = std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "expected 0600 on {}, got {mode:o}", p.display());
        }
    }
}

#[test]
fn args_with_effort_pins_flags_and_omits_prompt_or_secrets() {
    let cfg = Path::new("C:\\d\\s-1\\\"cfg\".toml");
    let base = CodexCli.args("gpt-5-codex", cfg);
    assert_eq!(
        &base[..9],
        &["exec", "--json", "--ephemeral", "--sandbox", "read-only", "--ask-for-approval", "never", "--model", "gpt-5-codex"]
    );
    assert_eq!(base.last().map(String::as_str), Some("-"));
    let cfg_pos = base.iter().position(|a| a == "-c").unwrap();
    assert_eq!(base[cfg_pos + 1], "mcp_servers.config_path=\"C:\\\\d\\\\s-1\\\\\\\"cfg\\\".toml\"");
    assert!(!base.iter().any(|a| a.contains("model_reasoning_effort")));
    assert!(!base.iter().any(|a| a.contains("yolo") || a.contains("dangerously") || a.contains("full-auto")));

    let def = CodexCli.args_with_effort("gpt-5-codex", cfg, Some("default"));
    assert!(!def.iter().any(|a| a.contains("model_reasoning_effort")));

    let high = CodexCli.args_with_effort("gpt-5-codex", cfg, Some("HIGH"));
    assert!(high.iter().any(|a| a == "model_reasoning_effort=\"high\""), "{high:?}");
    assert_eq!(high.last().map(String::as_str), Some("-"));
}

#[test]
fn prepare_keeps_codex_home_and_removes_nesting_vars() {
    let mut cmd = Command::new("codex");
    cmd.env("CODEX_HOME", "/home/u/.codex").env("CODEX_THREAD_ID", "t-1").env("CODEX_MANAGED_BY_NPM", "1");
    CodexCli.prepare(&mut cmd);
    let envs: HashMap<String, Option<String>> = cmd
        .get_envs()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|s| s.to_string_lossy().into_owned())))
        .collect();
    assert_eq!(envs.get("CODEX_HOME"), Some(&Some("/home/u/.codex".to_string())));
    assert_eq!(envs.get("CODEX_THREAD_ID"), Some(&None));
    assert_eq!(envs.get("CODEX_MANAGED_BY_NPM"), Some(&None));
}

#[test]
fn env_auth_guard_refuses_api_keys_without_leaking_values() {
    assert_eq!(check_env_auth(&env_of(&[("PATH", "/usr/bin"), ("CODEX_HOME", "/h")])), Ok(vec![]));
    assert_eq!(check_env_auth(&env_of(&[("OPENAI_API_KEY", "")])), Ok(vec![]));
    for name in CODEX_ENV_AUTH_VARS {
        let err = check_env_auth(&env_of(&[(name, "sk-super-secret-999")])).unwrap_err();
        assert!(err.contains(name) && err.contains(ALLOW_CODEX_ENV_AUTH_VAR), "{err}");
        assert!(!err.contains("sk-super-secret-999"), "{err}");
        for yes in ["1", "true", "YES"] {
            assert_eq!(check_env_auth(&env_of(&[(name, "v"), (ALLOW_CODEX_ENV_AUTH_VAR, yes)])), Ok(vec![*name]));
        }
        for no in ["0", "false", "no"] {
            assert!(check_env_auth(&env_of(&[(name, "v"), (ALLOW_CODEX_ENV_AUTH_VAR, no)])).is_err());
        }
    }
    assert_eq!(CodexCli.env_auth_vars(), CODEX_ENV_AUTH_VARS);
}

#[test]
fn check_handshake_handles_thread_started_and_strict_tool_validation() {
    let expected = vec![CodexCli.tool_name("ledger_note"), CodexCli.tool_name("sympy_eval")];
    assert_eq!(expected, vec!["mcp__core__ledger_note", "mcp__core__sympy_eval"]);

    let bare_thread = json!({ "type": "thread.started", "thread_id": "t-1", "cli_version": "0.48.0" });
    assert!(CodexCli.is_handshake(&bare_thread));
    assert!(CodexCli.check_handshake(&bare_thread, &expected).is_ok());
    assert_eq!(CodexCli.handshake_version(&bare_thread).as_deref(), Some("0.48.0"));

    let init_norm = json!({
        "type": "init",
        "version": "0.48.0",
        "tools": ["core/sympy_eval", "mcp_core_ledger_note"],
        "mcp_servers": [{ "name": "core", "status": "connected" }]
    });
    assert!(CodexCli.is_handshake(&init_norm));
    assert!(CodexCli.check_handshake(&init_norm, &expected).is_ok());
    assert_eq!(CodexCli.handshake_version(&init_norm).as_deref(), Some("0.48.0"));

    let thread_with_valid = json!({
        "type": "thread.started",
        "tools": ["mcp__core__ledger_note", "core/sympy_eval"],
        "mcp_servers": [{ "name": "core", "status": "connected" }]
    });
    assert!(CodexCli.check_handshake(&thread_with_valid, &expected).is_ok());

    // Fail-closed cases.
    assert!(CodexCli.check_handshake(&json!({ "type": "turn.completed" }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({ "type": "init", "mcp_servers": [{ "name": "core", "status": "connected" }] }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({ "type": "init", "tools": expected }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({
        "type": "thread.started",
        "mcp_servers": [{ "name": "core", "status": "connected" }, { "name": "fs", "status": "connected" }]
    }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({
        "type": "thread.started",
        "mcp_servers": [{ "name": "core", "status": "disconnected" }]
    }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({
        "type": "thread.started",
        "mcp_servers": "core"
    }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({
        "type": "thread.started",
        "tools": ["mcp__core__ledger_note", "mcp__core__sympy_eval", "shell"]
    }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({
        "type": "thread.started",
        "tools": ["mcp__core__ledger_note"]
    }), &expected).is_err());
    assert!(CodexCli.check_handshake(&json!({
        "type": "thread.started",
        "tools": [42]
    }), &expected).is_err());
}

#[test]
fn check_auth_accepts_subscription_and_refuses_api_key_sources() {
    assert!(CodexCli.check_auth(&json!({ "type": "thread.started" }), false).is_ok());
    for ok_src in [json!(null), json!("none"), json!("chatgpt"), json!("subscription"), json!("ChatGPT")] {
        assert!(CodexCli.check_auth(&json!({ "type": "init", "auth_source": ok_src }), false).is_ok());
    }
    for (field, src) in [
        ("api_key_source", json!("OPENAI_API_KEY")),
        ("auth_source", json!("CODEX_API_KEY")),
        ("auth_source", json!("api_key")),
        ("api_key_source", json!(123)),
    ] {
        let line = json!({ "type": "init", field: src });
        let err = CodexCli.check_auth(&line, false).unwrap_err();
        assert!(err.contains(field) && err.contains(ALLOW_CODEX_ENV_AUTH_VAR), "{err}");
        assert!(CodexCli.check_auth(&line, true).is_ok());
    }
    let secret = CodexCli.check_auth(&json!({ "type": "init", "api_key_source": "sk-proj-secretvalue123456" }), false).unwrap_err();
    assert!(!secret.contains("secretvalue") && secret.contains("<redacted>"), "{secret}");
    let fallback = CodexCli.check_auth(&json!({ "type": "init", "api_key_source": null, "auth_source": "OPENAI_API_KEY" }), false).unwrap_err();
    assert!(fallback.contains("auth_source") && fallback.contains("OPENAI_API_KEY"), "{fallback}");
}

#[test]
fn is_model_activity_matches_documented_events() {
    for active in ["item.started", "item.completed", "turn.completed", "message"] {
        assert!(CodexCli.is_model_activity(&json!({ "type": active })), "{active}");
    }
    for non_active in ["thread.started", "init", "turn.started", "error", "turn.failed"] {
        assert!(!CodexCli.is_model_activity(&json!({ "type": non_active })), "{non_active}");
    }
}

#[test]
fn map_line_covers_all_codex_event_types() {
    let init = CodexCli.map_line(&json!({
        "type": "thread.started",
        "thread_id": "th-1",
        "cli_version": "0.48.0",
        "auth_source": "chatgpt"
    }));
    assert_eq!(init[0].0, "cli.init");
    assert_eq!(init[0].1["thread_id"], "th-1");
    assert_eq!(init[0].1["cli_version"], "0.48.0");
    assert_eq!(init[0].1["auth_source"], "chatgpt");

    let text = CodexCli.map_line(&json!({
        "type": "item.completed",
        "item": { "id": "m1", "type": "agent_message", "text": "hello world" }
    }));
    assert_eq!(text, vec![("model.text".to_string(), json!({ "text": "hello world", "id": "m1" }))]);

    let reasoning = CodexCli.map_line(&json!({
        "type": "item.completed",
        "item": { "id": "r1", "type": "reasoning", "text": "secret thought" }
    }));
    assert_eq!(reasoning, vec![("model.thinking".to_string(), json!({ "chars": 14 }))]);

    let long_out = "x".repeat(4500);
    let mcp = CodexCli.map_line(&json!({
        "type": "item.completed",
        "item": {
            "id": "c1",
            "type": "mcp_tool_call",
            "server": "core",
            "tool": "sympy_eval",
            "arguments": { "expr": "1+1" },
            "result": { "content": [{ "type": "text", "text": long_out }] },
            "status": "completed"
        }
    }));
    assert_eq!(mcp.len(), 2);
    assert_eq!(mcp[0].0, "model.tool_use");
    assert_eq!(mcp[0].1["name"], "mcp__core__sympy_eval");
    assert_eq!(mcp[0].1["input"], json!({ "expr": "1+1" }));
    assert_eq!(mcp[1].0, "model.tool_result");
    assert_eq!(mcp[1].1["tool_use_id"], "c1");
    assert_eq!(mcp[1].1["is_error"], false);
    assert_eq!(mcp[1].1["truncated"], true);
    assert_eq!(mcp[1].1["text"].as_str().unwrap().chars().count(), 4000);

    let mcp_err = CodexCli.map_line(&json!({
        "type": "item.completed",
        "item": {
            "id": "c2",
            "type": "mcp_tool_call",
            "name": "core/ledger_note",
            "input": {},
            "error": { "message": "denied" }
        }
    }));
    assert_eq!(mcp_err[0].1["name"], "mcp__core__ledger_note");
    assert_eq!(mcp_err[1].1["is_error"], true);
    assert_eq!(mcp_err[1].1["text"], "denied");

    for (builtin, extra, expect_failed) in [
        ("command_execution", json!({ "command": "ls", "exit_code": 0, "status": "completed" }), false),
        ("command_execution", json!({ "command": "cat /etc/shadow", "exit_code": 1, "status": "failed" }), true),
        ("file_change", json!({ "changes": [{ "path": "a.txt" }], "status": "completed" }), false),
        ("web_search", json!({ "query": "codex", "status": "completed" }), false),
    ] {
        let mut item = json!({ "id": "b1", "type": builtin });
        for (k, v) in extra.as_object().unwrap() {
            item[k] = v.clone();
        }
        let evs = CodexCli.map_line(&json!({ "type": "item.completed", "item": item }));
        assert_eq!(evs[0].0, "vendor.builtin_tool");
        assert_eq!(evs[0].1["tool_name"], builtin);
        assert_eq!(evs[0].1["denied_or_failed"], expect_failed);
        assert_eq!(evs[0].1["state"], if expect_failed { "FAILED" } else { "COMPLETED" });
    }

    let ok_turn = CodexCli.map_line(&json!({
        "type": "turn.completed",
        "result": "done",
        "usage": { "input_tokens": 10, "output_tokens": 5 }
    }));
    assert_eq!(ok_turn[0].0, "cli.result");
    assert_eq!(ok_turn[0].1["is_error"], false);
    assert_eq!(ok_turn[0].1["usage"]["input_tokens"], 10);

    let failed_turn = CodexCli.map_line(&json!({
        "type": "turn.failed",
        "error": { "message": "not logged in" }
    }));
    assert_eq!(failed_turn[0].0, "cli.result");
    assert_eq!(failed_turn[0].1["is_error"], true);
    assert_eq!(failed_turn[0].1["result"], "not logged in");

    let err_line = CodexCli.map_line(&json!({ "type": "error", "message": "network failure" }));
    assert_eq!(err_line[0].0, "cli.result");
    assert_eq!(err_line[0].1["is_error"], true);
    assert_eq!(err_line[0].1["result"], "network failure");

    let other_item = CodexCli.map_line(&json!({ "type": "item.completed", "item": { "type": "todo_list" } }));
    assert_eq!(other_item[0].0, "cli.other");
    assert_eq!(other_item[0].1["item_type"], "todo_list");
    assert_eq!(CodexCli.map_line(&json!({ "type": "turn.started" }))[0].0, "cli.other");
}

#[cfg(unix)]
#[test]
fn version_runs_mock_executable_and_handles_failure() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();

    let ok_exe = tmp.path().join("codex-ok");
    std::fs::write(&ok_exe, "#!/bin/sh\necho 'codex-cli 0.48.0'\n").unwrap();
    let mut perms = std::fs::metadata(&ok_exe).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&ok_exe, perms).unwrap();

    let info = CodexCli.version(&ok_exe).unwrap();
    assert_eq!(info.raw, "codex-cli 0.48.0");
    assert_eq!(info.detected, "0.48.0");
    assert_eq!(info.tested, TESTED_CLI_VERSION);
    assert!(info.matches_tested());

    let fail_exe = tmp.path().join("codex-fail");
    std::fs::write(&fail_exe, "#!/bin/sh\nexit 2\n").unwrap();
    let mut perms = std::fs::metadata(&fail_exe).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fail_exe, perms).unwrap();

    assert!(CodexCli.version(&fail_exe).unwrap_err().contains("exited with"));
}

#[test]
fn codex_caller_identity_passes_approval_relay_check() {
    use crate::relay::{handle_stream_checked_callers, RelayAsk, RelayDecider, RelayDecision};
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    struct ApproveOnce;
    impl RelayDecider for ApproveOnce {
        fn decide(&self, _ask: &RelayAsk<'_>) -> RelayDecision {
            RelayDecision::Answered { approved: true, by: "test-user".into() }
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let ledger = ledger::Ledger::open(tmp.path()).unwrap();
    let session = "s-codex-relay";
    let token = "tok-codex";
    let expected = CodexCli.caller(session);
    assert_eq!(expected, "codex-cli:s-codex-relay");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let req_msg = json!({
        "v": tools::APPROVAL_CHANNEL_VERSION,
        "token": token,
        "contained": true,
        "containment": "bwrap",
        "request": {
            "session": session,
            "caller": expected,
            "call_id": "c-1",
            "digest": "d-1",
            "scope": "once",
            "tool_id": "sympy_eval"
        }
    });
    let mut client = TcpStream::connect(addr).unwrap();
    let (server, _) = listener.accept().unwrap();
    let handle = std::thread::spawn(move || {
        handle_stream_checked_callers(server, token, session, Some(&[expected]), &ledger, &ApproveOnce)
    });
    writeln!(client, "{req_msg}").unwrap();
    client.flush().unwrap();
    let mut reply_line = String::new();
    BufReader::new(&mut client).read_line(&mut reply_line).unwrap();
    writeln!(client, "{}", json!({ "v": tools::APPROVAL_CHANNEL_VERSION, "ack": true })).unwrap();
    client.flush().unwrap();
    drop(client);

    handle.join().unwrap().unwrap();
    let reply: Value = serde_json::from_str(&reply_line).unwrap();
    assert_eq!(reply["approved"], true, "unexpected relay reply: {reply}");
}
