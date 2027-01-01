//! The Connect entry, model catalog, and Explore-exchange helpers for the OpenAI Codex CLI.

use crate::state::{DesktopState, CODEX_CLI_ROUTE};
use cli_route::codex::{
    self as codex, CodexCli, ALLOW_CODEX_ENV_AUTH_VAR, CODEX_ENV_AUTH_VARS, VERSION_TIMEOUT,
};
use cli_route::VendorCli;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Label of the route in the Connect panel and the model dropdown.
pub const CODEX_LABEL: &str = "OpenAI Codex (your subscription, via Codex CLI)";
/// Plain-text note shown beside the model of a session on this route.
pub const CODEX_NOTE: &str = "Codex CLI";
/// Default Codex model when neither the request, session, nor UI settings names one.
pub const DEFAULT_CODEX_MODEL: &str = "gpt-5.4";
const HOW_TO: &str = "Install the OpenAI Codex CLI (`codex`) and sign in once by running `codex` in a terminal.";

/// Curated Codex models exposed in the model picker (zero network/disk probing).
pub const CURATED_MODELS: [(&str, &str); 4] = [
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-5.3-codex", "GPT-5.3 Codex"),
    ("o3", "o3"),
    ("o4-mini", "o4-mini"),
];

/// Validate a Codex model identifier so it can never be parsed as a CLI flag.
pub fn valid_model_id(model: &str) -> bool {
    !model.is_empty()
        && !model.starts_with('-')
        && model.len() <= 100
        && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '@'))
}

/// Whether the Codex CLI is located and allowed by the environment auth guard.
pub fn is_available(state: &DesktopState) -> bool {
    let env = |n: &str| state.env_var(n);
    CodexCli
        .locate(state.cfg.codex_exe.as_deref(), &env)
        .ok()
        .is_some_and(|p| p.is_file())
        && codex::check_env_auth(&env).is_ok()
}

/// Whether the Codex CLI route can start a turn now, and why not.
pub struct CodexStatus {
    pub connected: bool,
    pub found: bool,
    pub status: String,
    pub how_to: Option<String>,
    pub version: Option<String>,
    pub exe: Option<PathBuf>,
}

/// Probe Codex CLI availability without creating files or directories (`H4` read-only).
pub fn codex_status(state: &DesktopState) -> CodexStatus {
    let env = |n: &str| state.env_var(n);
    let exe = CodexCli
        .locate(state.cfg.codex_exe.as_deref(), &env)
        .ok()
        .filter(|p| p.is_file());
    let Some(exe) = exe else {
        return CodexStatus {
            connected: false,
            found: false,
            status: "The OpenAI Codex CLI (codex) was not found on this computer.".to_string(),
            how_to: Some(HOW_TO.to_string()),
            version: None,
            exe: None,
        };
    };
    let allowed = match codex::check_env_auth(&env) {
        Ok(names) => names,
        Err(_) => {
            let names = cli_route::env_auth::detect(CODEX_ENV_AUTH_VARS, &env).join(", ");
            return CodexStatus {
                connected: false,
                found: true,
                status: format!(
                    "Blocked: {names} set in re:Search's environment; with it the Codex CLI may bill an API key instead of your subscription login."
                ),
                how_to: Some(format!(
                    "Unset {names} before starting re:Search, or set {ALLOW_CODEX_ENV_AUTH_VAR}=1 to use it anyway."
                )),
                version: None,
                exe: Some(exe),
            };
        }
    };
    let version = match state.codex_version.get() {
        Some(v) => Ok(v.clone()),
        None => run_version(&exe).inspect(|v| {
            let _ = state.codex_version.set(v.clone());
        }),
    };
    let v = match version {
        Ok(v) => v,
        Err(e) => {
            return CodexStatus {
                connected: false,
                found: true,
                status: format!("Codex CLI detected (version check failed: {e})."),
                how_to: Some(HOW_TO.to_string()),
                version: None,
                exe: Some(exe),
            };
        }
    };
    if let Some(err) = state.codex_auth_error.lock().ok().and_then(|g| g.clone()) {
        return CodexStatus {
            connected: false,
            found: true,
            status: format!("Codex CLI is installed but its last turn could not sign in: {err}"),
            how_to: Some("Run `codex` in a terminal and sign in again.".to_string()),
            version: Some(v),
            exe: Some(exe),
        };
    }
    let mut status = format!("Codex CLI {v} ready.");
    if !allowed.is_empty() {
        status.push_str(&format!(
            " Using {} via {ALLOW_CODEX_ENV_AUTH_VAR}.",
            allowed.join(", ")
        ));
    }
    CodexStatus {
        connected: true,
        found: true,
        status,
        how_to: None,
        version: Some(v),
        exe: Some(exe),
    }
}

fn run_version(exe: &Path) -> Result<String, String> {
    let raw = codex::probe_version(exe, VERSION_TIMEOUT)?;
    let v: String = codex::parse_cli_version(raw.lines().next().unwrap_or(""))
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        .take(40)
        .collect();
    if v.is_empty() {
        Err("no version printed".to_string())
    } else {
        Ok(v)
    }
}

/// The Connect panel entry for Codex CLI.
pub fn connection_entry(state: &DesktopState) -> Value {
    let st = codex_status(state);
    json!({
        "id": CODEX_CLI_ROUTE,
        "label": CODEX_LABEL,
        "kind": "subscription",
        "route": CODEX_CLI_ROUTE,
        "connected": st.connected,
        "found": st.found,
        "status": st.status,
        "how_to": st.how_to,
        "version": st.version,
        "accepts_key": false,
        "key_required": false,
        "has_saved_key": false,
        "key_source": null,
        "key_env": null,
        "base_url": null,
        "session_note": CODEX_NOTE,
    })
}

/// The curated model group when Codex CLI is connected (`H4` read-only, zero disk writes).
pub fn model_group(state: &DesktopState) -> Option<Value> {
    let st = codex_status(state);
    if !st.connected {
        return None;
    }
    let ui = state.load_ui_settings();
    let saved = ui
        .default_provider
        .as_deref()
        .filter(|p| *p == CODEX_CLI_ROUTE)
        .and(ui.default_model.clone());
    let default = saved
        .filter(|id| CURATED_MODELS.iter().any(|(m, _)| *m == id.as_str()))
        .unwrap_or_else(|| DEFAULT_CODEX_MODEL.to_string());
    let list: Vec<Value> = CURATED_MODELS
        .iter()
        .map(|(id, label)| {
            json!({
                "id": id,
                "label": label,
                "provider": CODEX_CLI_ROUTE,
                "default": *id == default.as_str(),
            })
        })
        .collect();
    let catalog_in: Vec<(String, String, Option<i64>, bool)> = CURATED_MODELS
        .iter()
        .map(|(id, label)| ((*id).to_string(), (*label).to_string(), None, *id == default.as_str()))
        .collect();
    let catalog = crate::model_catalog_families::build_provider_catalog(CODEX_CLI_ROUTE, &catalog_in);
    Some(json!({
        "id": CODEX_CLI_ROUTE,
        "label": CODEX_LABEL,
        "short_label": "Codex",
        "kind": "subscription",
        "route": CODEX_CLI_ROUTE,
        "session_note": CODEX_NOTE,
        "models": list,
        "catalog": catalog,
        "source": "curated",
        "stale": false,
        "error": null,
        "fetched_ms": null,
    }))
}

/// Pinned Codex CLI flags for plain JSON-block Explore exchanges (empty MCP config, prompt on stdin).
pub fn exchange_codex_args(model: &str, empty_mcp_toml: &Path, effort: Option<&str>) -> Vec<String> {
    codex::codex_args(model, empty_mcp_toml, effort)
}

/// Write an empty per-attempt TOML MCP config for plain JSON-block Codex exchanges.
pub(crate) fn write_empty_codex_mcp_toml(path: &Path) -> Result<(), String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    file.write_all(b"# no MCP servers for plain JSON-block exchange\n")
        .map_err(|e| e.to_string())
}

/// Fail-closed handshake check for a Codex JSON-block exchange: zero tools, zero MCP servers,
/// and subscription auth unless explicitly opted in.
pub fn check_codex_exchange_init(val: &Value, allow_env_auth: bool) -> Result<(), String> {
    let ty = val["type"].as_str().unwrap_or("");
    if !matches!(ty, "thread.started" | "init") {
        return Err("not a thread.started or init handshake event".into());
    }
    if let Some(servers_val) = val.get("mcp_servers") {
        let servers = servers_val.as_array().ok_or("handshake `mcp_servers` must be an array")?;
        if !servers.is_empty() {
            return Err(format!(
                "exchange MCP servers mismatch: expected none, Codex CLI attached {servers_val}"
            ));
        }
    }
    if let Some(tools_val) = val.get("tools") {
        let tools = tools_val.as_array().ok_or("handshake `tools` must be an array")?;
        if !tools.is_empty() {
            return Err(format!(
                "exchange tool list mismatch: expected zero tools, Codex CLI offered {tools_val}"
            ));
        }
    }
    codex::check_auth_source(val, allow_env_auth)
}

/// Mutable stream-state hook passed to [`feed_codex_exchange_line`].
pub(crate) struct CodexExchangeSink<'a> {
    pub init_ok: &'a mut bool,
    pub result_received: &'a mut bool,
    pub abort: &'a mut Option<String>,
    pub observed_model: &'a mut String,
    pub usage: &'a mut Value,
    pub text_blocks: &'a mut Vec<String>,
    pub result_text: &'a mut String,
    pub unexpected_tool: &'a mut Option<(String, String, Value)>,
    pub pending_builtin_tools: &'a mut BTreeMap<u64, (String, String, Value)>,
    pub unindexed_builtin_seq: &'a mut u64,
}

/// Process one parsed Codex `--json` line for Explore plain JSON-block exchanges.
pub(crate) fn feed_codex_exchange_line(
    sink: CodexExchangeSink<'_>,
    val: &Value,
    allow_env_auth: bool,
) {
    if CodexCli.is_handshake(val) {
        match check_codex_exchange_init(val, allow_env_auth) {
            Ok(()) => {
                *sink.init_ok = true;
                if let Some(m) = val["model"].as_str().filter(|s| !s.is_empty()) {
                    *sink.observed_model = m.to_string();
                }
            }
            Err(e) => {
                *sink.abort = Some(e);
                return;
            }
        }
    } else if !*sink.init_ok && CodexCli.is_model_activity(val) {
        *sink.abort = Some("Codex CLI emitted model activity before verified handshake".into());
        return;
    }
    for (ev_kind, data) in CodexCli.map_line(val) {
        match ev_kind.as_str() {
            "model.text" => {
                if let Some(t) = data["text"].as_str().filter(|s| !s.is_empty()) {
                    if sink.text_blocks.last().map(String::as_str) != Some(t) {
                        sink.text_blocks.push(t.to_string());
                    }
                }
            }
            "model.tool_use" if sink.unexpected_tool.is_none() => {
                *sink.unexpected_tool = Some((
                    data["id"].as_str().unwrap_or("codex-tool").to_string(),
                    data["name"].as_str().unwrap_or("unknown").to_string(),
                    data["input"].clone(),
                ));
            }
            "vendor.builtin_tool" if sink.unexpected_tool.is_none() => {
                let key = *sink.unindexed_builtin_seq;
                *sink.unindexed_builtin_seq = sink.unindexed_builtin_seq.saturating_add(1);
                if data["denied_or_failed"].as_bool() == Some(true) {
                    sink.pending_builtin_tools.remove(&key);
                    continue;
                }
                *sink.unexpected_tool = Some((
                    data["item_id"].as_str().unwrap_or("codex-builtin").to_string(),
                    data["tool_name"].as_str().filter(|s| !s.is_empty()).unwrap_or("vendor_builtin").to_string(),
                    json!({ "parameters": data["parameters"] }),
                ));
            }
            "cli.result" => {
                *sink.result_received = true;
                if let Some(t) = data["result"].as_str() {
                    *sink.result_text = t.to_string();
                }
                if !data["usage"].is_null() {
                    *sink.usage = data["usage"].clone();
                }
                if data["is_error"].as_bool() == Some(true) {
                    *sink.abort = Some(
                        data["error"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("Codex CLI reported a failed exchange")
                            .to_string(),
                    );
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthGuard;
    use crate::sse::SseHub;
    use crate::DesktopConfig;
    use std::collections::BTreeMap;

    fn test_state(dir: &Path, codex_exe: Option<PathBuf>, env: BTreeMap<String, String>) -> DesktopState {
        let cfg = DesktopConfig {
            port: 0,
            data_dir: dir.to_path_buf(),
            workspace_root: None,
            python: None,
            worker_script: None,
            api_base_override: None,
            literature_endpoints: research_tools::LiteratureEndpoints::default(),
            open_window: false,
            print_url_json: false,
            eval_timeout_s: 30,
            core_exe: None,
            claude_exe: None,
            agy_exe: None,
            codex_exe,
            connection_env: Some(env),
            chatgpt_test: None,
        };
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt)
    }

    #[cfg(unix)]
    fn write_fake_codex(dir: &Path, version_out: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("codex");
        let script = format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"{version_out}\"; exit 0; fi\nexit 1\n");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn codex_status_and_model_group_are_readonly() {
        let tmp = tempfile::tempdir().unwrap();
        let missing_data = tmp.path().join("never_created");
        let st = test_state(&missing_data, None, BTreeMap::new());
        let entry = connection_entry(&st);
        assert_eq!(entry["id"], CODEX_CLI_ROUTE);
        assert_eq!(entry["connected"], false);
        assert_eq!(entry["found"], false);
        assert!(model_group(&st).is_none());
        assert!(!missing_data.exists(), "H4: status checks must not create data_dir");

        #[cfg(unix)]
        {
            let exe = write_fake_codex(tmp.path(), "codex-cli 0.48.0");
            let mut blocked_env = BTreeMap::new();
            blocked_env.insert("OPENAI_API_KEY".into(), "sk-secret".into());
            let blocked_st = test_state(&missing_data, Some(exe.clone()), blocked_env);
            let blocked = codex_status(&blocked_st);
            assert!(!blocked.connected && blocked.found);
            assert!(blocked.status.contains("OPENAI_API_KEY"));
            assert!(!blocked.status.contains("sk-secret"));

            let ok_st = test_state(&missing_data, Some(exe), BTreeMap::new());
            let ok = codex_status(&ok_st);
            assert!(ok.connected && ok.version.as_deref() == Some("0.48.0"));
            let grp = model_group(&ok_st).expect("curated codex model group");
            assert_eq!(grp["id"], CODEX_CLI_ROUTE);
            assert_eq!(grp["models"].as_array().unwrap().len(), 4);
            assert_eq!(grp["models"][0]["id"], DEFAULT_CODEX_MODEL);
            assert_eq!(grp["models"][0]["default"], true);
            assert_eq!(grp["models"][0]["provider"], CODEX_CLI_ROUTE);
            assert!(!missing_data.exists(), "H4: model_group must not create data_dir");

            *ok_st.codex_auth_error.lock().unwrap() = Some("not logged in".into());
            assert!(!codex_status(&ok_st).connected);
        }
    }

    #[test]
    fn codex_exchange_init_and_model_validation_fail_closed() {
        assert!(valid_model_id("gpt-5.4"));
        assert!(valid_model_id("gpt-5.3-codex"));
        assert!(!valid_model_id("-bad"));
        assert!(!valid_model_id("bad model"));
        assert!(check_codex_exchange_init(&json!({"type": "thread.started", "thread_id": "t1"}), false).is_ok());
        assert!(check_codex_exchange_init(&json!({"type": "init", "tools": [], "mcp_servers": []}), false).is_ok());
        assert!(check_codex_exchange_init(&json!({"type": "init", "tools": ["bash"], "mcp_servers": []}), false).is_err());
        assert!(check_codex_exchange_init(&json!({"type": "init", "tools": [], "mcp_servers": [{"name": "core"}]}), false).is_err());
        assert!(check_codex_exchange_init(&json!({"type": "init", "tools": [], "mcp_servers": [], "api_key_source": "env"}), false).is_err());
        assert!(check_codex_exchange_init(&json!({"type": "init", "tools": [], "mcp_servers": [], "api_key_source": "env"}), true).is_ok());
    }
}
