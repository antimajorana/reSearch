//! Bounded, prompt-free authentication probe for Claude Code CLI (`M11`).
//!
//! Runs `<claude> auth status --json` with stdin closed and `CREATE_NO_WINDOW` on Windows,
//! sends nothing to any model, and parses `"loggedIn"` / account metadata from JSON output.

use crate::claude::ClaudeCode;
use crate::vendor::VendorCli;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Parsed result of `claude auth status --json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeAuthProbe {
    pub logged_in: bool,
    pub auth_method: Option<String>,
    pub email: Option<String>,
    pub subscription_type: Option<String>,
}

/// Run `<exe> auth status --json` with a bounded timeout and parse the sign-in state.
pub fn probe_auth_status(exe: &Path, timeout: Duration) -> Result<ClaudeAuthProbe, String> {
    let mut cmd = Command::new(exe);
    cmd.args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    ClaudeCode.prepare(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not run auth status: {e}"))?;
    let mut out = child.stdout.take().ok_or("no output pipe")?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 512];
        while buf.len() < 16_384 {
            match out.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer within {} s", timeout.as_secs()));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(500));
    let buf = rx.recv_timeout(left).map_err(|_| "auth status output did not arrive in time".to_string())?;
    let text = String::from_utf8_lossy(&buf);
    // `claude auth status --json` may exit non-zero when logged out while still printing JSON `{loggedIn: false}`.
    if let Ok(parsed) = parse_auth_status_json(text.trim()) {
        return Ok(parsed);
    }
    if !status.success() {
        return Err(format!("exited with {status}"));
    }
    Err("unexpected auth status output".to_string())
}

/// Parse the JSON object emitted by `claude auth status --json`.
pub fn parse_auth_status_json(raw: &str) -> Result<ClaudeAuthProbe, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("invalid auth status JSON: {e}"))?;
    let logged_in = v
        .get("loggedIn")
        .and_then(Value::as_bool)
        .ok_or_else(|| "auth status JSON missing boolean `loggedIn`".to_string())?;
    let opt = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Ok(ClaudeAuthProbe {
        logged_in,
        auth_method: opt("authMethod"),
        email: opt("email"),
        subscription_type: opt("subscriptionType"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_logged_in_and_logged_out_claude_auth_status_json() {
        let ok = parse_auth_status_json(
            r#"{"loggedIn":true,"authMethod":"claude.ai","email":"user@example.com","subscriptionType":"max"}"#,
        )
        .unwrap();
        assert!(ok.logged_in);
        assert_eq!(ok.email.as_deref(), Some("user@example.com"));
        assert_eq!(ok.subscription_type.as_deref(), Some("max"));

        let out = parse_auth_status_json(r#"{"loggedIn":false,"authMethod":"none"}"#).unwrap();
        assert!(!out.logged_in);
        assert!(parse_auth_status_json("{}").is_err());
    }
}
