//! Read-only scientific engine status and external stdio MCP settings endpoints.
//!
//! `GET /api/settings/engines` and `GET /api/settings/mcp` obey `H4`: they never create
//! files or directories inside `data_dir`.

use crate::routes_session::{bad, parse_json_body, ApiResult};
use crate::state::DesktopState;
use research_tools::external_engines::detect_scientific_engines;
use research_tools::mcp_client::{load_mcp_configs_readonly, save_mcp_configs, ExternalMcpServerConfig};
use serde::Deserialize;
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_VERSION_BYTES: usize = 2048;
const LATEX_COMPILERS: &[&str] = &["pdflatex", "latexmk", "xelatex", "lualatex"];
const SCRUBBED_KEY_ENVS: &[&str] = &[
    "RE_SEARCH_API_KEY",
    "RESEARCH_CORE_API_KEY",
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OLLAMA_API_KEY",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct McpServersPayload {
    servers: Vec<ExternalMcpServerConfig>,
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_on_path(bin: &str, path_os: Option<&OsStr>) -> Option<PathBuf> {
    let path_os = path_os?;
    #[cfg(windows)]
    let exts: &[&str] = &[".exe", ".cmd", ".bat", ""];
    #[cfg(not(windows))]
    let exts: &[&str] = &[""];
    std::env::split_paths(path_os)
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| exts.iter().map(move |e| d.join(format!("{bin}{e}"))))
        .find(|p| is_executable_file(p))
}

fn probe_first_line(bin: &Path) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in SCRUBBED_KEY_ENVS {
        cmd.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(MAX_VERSION_BYTES as u64).read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    let exited = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if start.elapsed() < PROBE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(15));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let buf = handle.join().unwrap_or_default();
    if !exited {
        return None;
    }
    String::from_utf8_lossy(&buf)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(200).collect())
}

fn detect_lean(path_os: Option<&OsStr>) -> Value {
    let from_env = std::env::var_os("RE_SEARCH_LEAN")
        .map(PathBuf::from)
        .filter(|p| is_executable_file(p));
    let from_elan = {
        #[cfg(windows)]
        {
            std::env::var_os("USERPROFILE")
                .map(|h| PathBuf::from(h).join(".elan").join("bin").join("lean.exe"))
        }
        #[cfg(not(windows))]
        {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".elan").join("bin").join("lean"))
        }
    }
    .filter(|p| is_executable_file(p));
    let found = from_env
        .or_else(|| find_on_path("lean", path_os))
        .or(from_elan);
    let version = found.as_deref().and_then(probe_first_line);
    json!({
        "available": found.is_some(),
        "binary": "lean",
        "path": found.map(|p| p.display().to_string()),
        "version": version,
    })
}

fn detect_latex(path_os: Option<&OsStr>) -> Value {
    let compilers: Vec<Value> = LATEX_COMPILERS
        .iter()
        .map(|bin| {
            let found = find_on_path(bin, path_os);
            let version = found.as_deref().and_then(probe_first_line);
            json!({
                "binary": bin,
                "available": found.is_some(),
                "path": found.map(|p| p.display().to_string()),
                "version": version,
            })
        })
        .collect();
    let any_available = compilers.iter().any(|c| c["available"] == true);
    json!({
        "available": any_available,
        "compilers": compilers,
    })
}

/// `GET /api/settings/engines`: strictly read-only probe of scientific engines, Lean 4, and LaTeX (`H4`).
pub fn handle_get_engines(_state: &DesktopState) -> ApiResult {
    let path_os = std::env::var_os("PATH");
    let engines = detect_scientific_engines();
    let lean = detect_lean(path_os.as_deref());
    let latex = detect_latex(path_os.as_deref());
    Ok((
        200,
        json!({
            "engines": engines,
            "lean": lean,
            "latex": latex,
        }),
    ))
}

/// `GET /api/settings/mcp`: strictly read-only load of configured external stdio MCP servers (`H4`).
pub fn handle_get_mcp(state: &DesktopState) -> ApiResult {
    let servers = load_mcp_configs_readonly(&state.cfg.data_dir);
    Ok((200, json!({ "servers": servers })))
}

/// `POST /api/settings/mcp`: validate `{ "servers": [...] }` and persist atomically.
pub fn handle_post_mcp(state: &DesktopState, body: &[u8]) -> ApiResult {
    let raw = parse_json_body(body)?;
    let parsed: McpServersPayload = serde_json::from_value(raw)
        .map_err(|e| bad(format!("invalid MCP configuration payload: {e}")))?;
    save_mcp_configs(&state.cfg.data_dir, &parsed.servers).map_err(bad)?;
    Ok((200, json!({ "ok": true, "servers": parsed.servers })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthGuard;
    use crate::sse::SseHub;
    use crate::DesktopConfig;

    fn test_state(dir: &Path) -> DesktopState {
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
            codex_exe: None,
            connection_env: Some(std::collections::BTreeMap::new()),
            chatgpt_test: None,
        };
        let chatgpt = crate::chatgpt::ChatGptHub::new(&cfg).unwrap();
        DesktopState::new(cfg, AuthGuard::new(1).unwrap(), std::sync::Arc::new(SseHub::new()), chatgpt)
    }

    #[test]
    fn get_engines_and_mcp_are_readonly_and_post_mcp_validates() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("no_data_dir");
        let st = test_state(&missing);

        let (code_eng, eng) = handle_get_engines(&st).unwrap();
        assert_eq!(code_eng, 200);
        assert!(eng["engines"].as_array().unwrap().len() >= 6);
        assert!(eng["lean"].is_object());
        assert!(eng["latex"]["compilers"].is_array());
        assert!(!missing.exists(), "H4: GET /api/settings/engines must not create data_dir");

        let (code_mcp, mcp) = handle_get_mcp(&st).unwrap();
        assert_eq!(code_mcp, 200);
        assert_eq!(mcp["servers"], json!([]));
        assert!(!missing.exists(), "H4: GET /api/settings/mcp must not create data_dir");

        let bad_id = br#"{"servers":[{"id":"Invalid ID","command":"python3","args":[]}]}"#;
        assert_eq!(handle_post_mcp(&st, bad_id).unwrap_err().0, 400);

        let bad_env = br#"{"servers":[{"id":"sym","command":"python3","args":[],"env_allowlist":["OPENAI_API_KEY"]}]}"#;
        assert_eq!(handle_post_mcp(&st, bad_env).unwrap_err().0, 400);

        let good = br#"{"servers":[{"id":"sym-py","command":"python3","args":["-u"],"env_allowlist":["SAFE_VAR"]}]}"#;
        let (code_save, saved) = handle_post_mcp(&st, good).unwrap();
        assert_eq!(code_save, 200);
        assert_eq!(saved["ok"], true);
        let (_, reloaded) = handle_get_mcp(&st).unwrap();
        assert_eq!(reloaded["servers"], saved["servers"]);
    }
}
