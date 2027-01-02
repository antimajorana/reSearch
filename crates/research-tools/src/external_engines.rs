//! External scientific computing engine detection and approval-gated evaluation (`external_cas_eval`).
//!
//! `detect_scientific_engines()` is strictly read-only (`H4`): it probes `PATH` in memory and
//! never creates files or directories in `data_dir`.

use crate::lean_check::SCRUBBED_KEY_ENVS;
use crate::ResearchEnv;
use policy::EffectClass;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tools::canon::random_hex;
use tools::{ApprovalScope, ToolDef};

pub const EXTERNAL_CAS_EVAL: &str = "external_cas_eval";
const DEFAULT_TIMEOUT_S: u64 = 30;
const MAX_TIMEOUT_S: u64 = 60;
const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_CODE_BYTES: usize = 65_536;
const MAX_OUTPUT_BYTES: usize = 128 * 1024;
const MAX_VERSION_BYTES: usize = 4 * 1024;
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(1);

struct EngineSpec { id: &'static str, name: &'static str, binary: &'static str, ext: &'static str }

const ENGINES: &[EngineSpec] = &[
    EngineSpec { id: "sagemath", name: "SageMath", binary: "sage", ext: "sage" },
    EngineSpec { id: "pari_gp", name: "PARI/GP", binary: "gp", ext: "gp" },
    EngineSpec { id: "cadabra2", name: "Cadabra2", binary: "cadabra2", ext: "cdb" },
    EngineSpec { id: "form", name: "FORM", binary: "form", ext: "frm" },
    EngineSpec { id: "julia", name: "Julia", binary: "julia", ext: "jl" },
    EngineSpec { id: "maxima", name: "Maxima", binary: "maxima", ext: "mac" },
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EngineStatus {
    pub id: String,
    pub name: String,
    pub binary: String,
    pub available: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

struct TempDirGuard(Option<PathBuf>);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() { let _ = fs::remove_dir_all(dir); }
    }
}

struct BoundedResult {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    truncated: bool,
    timed_out: bool,
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() { return false; }
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; meta.permissions().mode() & 0o111 != 0 }
    #[cfg(not(unix))] { true }
}

fn find_executable_in_path(bin: &str, path_os: Option<&OsStr>) -> Option<PathBuf> {
    let path_os = path_os?;
    #[cfg(windows)] let exts: &[&str] = &[".exe", ".cmd", ".bat", ""];
    #[cfg(not(windows))] let exts: &[&str] = &[""];
    std::env::split_paths(path_os)
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| exts.iter().map(move |e| d.join(format!("{bin}{e}"))))
        .find(|p| is_executable_file(p))
}

fn spawn_bounded_reader<R: Read + Send + 'static>(mut pipe: R, max_bytes: usize) -> std::thread::JoinHandle<(String, bool)> {
    std::thread::spawn(move || {
        let mut buf = Vec::with_capacity(max_bytes.min(4096));
        let _ = (&mut pipe).take((max_bytes + 1) as u64).read_to_end(&mut buf);
        let truncated = buf.len() > max_bytes;
        if truncated { buf.truncate(max_bytes); }
        let _ = io::copy(&mut (&mut pipe).take(4 * 1024 * 1024), &mut io::sink());
        (String::from_utf8_lossy(&buf).into_owned(), truncated)
    })
}

fn run_command_bounded(cmd: &mut Command, timeout: Duration, max_bytes: usize) -> Result<BoundedResult, String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for key in SCRUBBED_KEY_ENVS { cmd.env_remove(key); }
    #[cfg(windows)] { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let mut child = cmd.spawn().map_err(|e| format!("failed to spawn engine: {e}"))?;
    let out_h = spawn_bounded_reader(child.stdout.take().expect("piped"), max_bytes);
    let err_h = spawn_bounded_reader(child.stderr.take().expect("piped"), max_bytes);
    let start = Instant::now();
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait().map_err(|e| format!("wait error: {e}"))? {
            Some(status) => break status.code(),
            None if start.elapsed() >= timeout => {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(15)),
        }
    };
    let (stdout, out_trunc) = out_h.join().unwrap_or_default();
    let (stderr, err_trunc) = err_h.join().unwrap_or_default();
    Ok(BoundedResult { exit_code, stdout, stderr, truncated: out_trunc || err_trunc, timed_out })
}

fn probe_version(bin_path: &Path) -> Option<String> {
    let mut cmd = Command::new(bin_path);
    cmd.arg("--version");
    let res = run_command_bounded(&mut cmd, VERSION_TIMEOUT, MAX_VERSION_BYTES).ok()?;
    if res.timed_out { return None; }
    let line = res.stdout.lines().chain(res.stderr.lines()).map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(200).collect())
}

fn detect_scientific_engines_in_path(path_os: Option<&OsStr>) -> Vec<EngineStatus> {
    ENGINES.iter().map(|spec| {
        let found = find_executable_in_path(spec.binary, path_os);
        let version = found.as_deref().and_then(probe_version);
        EngineStatus {
            id: spec.id.to_string(), name: spec.name.to_string(), binary: spec.binary.to_string(),
            available: found.is_some(), path: found.map(|p| p.display().to_string()), version,
        }
    }).collect()
}

/// Probe `PATH` in memory for installed scientific computing engines (`H4` read-only).
pub fn detect_scientific_engines() -> Vec<EngineStatus> {
    detect_scientific_engines_in_path(std::env::var_os("PATH").as_deref())
}

pub fn external_cas_eval_def() -> ToolDef {
    ToolDef {
        id: EXTERNAL_CAS_EVAL.into(),
        description: "Run code in an installed external scientific computing engine \
                      (SageMath, PARI/GP, Cadabra2, FORM, Julia, or Maxima) inside an ephemeral scratch directory."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "engine": { "type": "string", "enum": ["sagemath", "pari_gp", "cadabra2", "form", "julia", "maxima"], "description": "Scientific engine identifier." },
                "code": { "type": "string", "maxLength": 65536, "description": "Source code to execute." },
                "timeout_s": { "type": "integer", "minimum": 1, "maximum": 60, "description": "Timeout in seconds (default 30, max 60)." }
            },
            "required": ["engine", "code"],
            "additionalProperties": false
        }),
        effect: EffectClass::ExecuteCode,
        approval_scope: ApprovalScope::Once,
    }
}

fn create_scratch_dir() -> Result<TempDirGuard, String> {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("research_cas_{}_{}_{seq}", std::process::id(), random_hex(6)));
    fs::create_dir(&dir).map_err(|e| format!("failed to create scratch directory: {e}"))?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)); }
    Ok(TempDirGuard(Some(dir)))
}

fn build_engine_command(spec: &EngineSpec, bin_path: &Path, script_path: &Path) -> Command {
    let mut cmd = Command::new(bin_path);
    match spec.id {
        "sagemath" | "cadabra2" => { cmd.arg(script_path); }
        "pari_gp" => { cmd.args(["-q", "-f"]).arg(script_path); }
        "form" => { cmd.arg("-q").arg(script_path); }
        "julia" => { cmd.arg("--startup-file=no").arg(script_path); }
        "maxima" => { cmd.args(["--very-quiet", "-b"]).arg(script_path); }
        _ => unreachable!("validated engine id"),
    }
    cmd
}

fn run_external_cas_eval_with_path(args: &Value, path_os: Option<&OsStr>) -> Result<Value, String> {
    const ALLOWED: &[&str] = &["engine", "code", "timeout_s"];
    let obj = args.as_object().ok_or("arguments must be a JSON object")?;
    if let Some(k) = obj.keys().find(|k| !ALLOWED.contains(&k.as_str())) {
        return Err(format!("unknown argument `{k}`"));
    }
    let engine_id = obj.get("engine").and_then(Value::as_str).ok_or("`engine` must be a string")?;
    let spec = ENGINES.iter().find(|e| e.id == engine_id).ok_or_else(|| format!("unknown engine `{engine_id}`"))?;
    let code = obj.get("code").and_then(Value::as_str).ok_or("`code` must be a string")?;
    if code.trim().is_empty() { return Err("`code` must not be empty".into()); }
    if code.len() > MAX_CODE_BYTES { return Err(format!("`code` exceeds maximum of {MAX_CODE_BYTES} bytes")); }
    let timeout_s = match obj.get("timeout_s") {
        None | Some(Value::Null) => DEFAULT_TIMEOUT_S,
        Some(v) => {
            let n = v.as_u64().ok_or("`timeout_s` must be a positive integer")?;
            if !(1..=MAX_TIMEOUT_S).contains(&n) { return Err(format!("`timeout_s` must be between 1 and {MAX_TIMEOUT_S}")); }
            n
        }
    };

    let code_sha256 = ledger::sha256_hex(code.as_bytes());
    let Some(bin_path) = find_executable_in_path(spec.binary, path_os) else {
        return Ok(json!({
            "ok": false, "status": "engine_unavailable", "engine": spec.id, "binary": spec.binary,
            "version": Value::Null, "stdout": "", "stderr": "", "truncated": false, "wall_ms": 0,
            "code_sha256": code_sha256, "output_sha256": ledger::sha256_hex(b""),
            "hint": format!("Install {} (`{}`) and ensure it is on PATH.", spec.name, spec.binary),
        }));
    };

    let version = probe_version(&bin_path);
    let guard = create_scratch_dir()?;
    let scratch_dir = guard.0.as_deref().expect("scratch dir present");
    let script_path = scratch_dir.join(format!("script.{}", spec.ext));
    let mut f = OpenOptions::new().write(true).create_new(true).open(&script_path)
        .map_err(|e| format!("failed to create scratch script: {e}"))?;
    f.write_all(code.as_bytes()).map_err(|e| format!("failed to write scratch script: {e}"))?;

    let mut cmd = build_engine_command(spec, &bin_path, &script_path);
    cmd.current_dir(scratch_dir);
    let start = Instant::now();
    let res = run_command_bounded(&mut cmd, Duration::from_secs(timeout_s), MAX_OUTPUT_BYTES)?;
    let wall_ms = start.elapsed().as_millis() as u64;
    let stdout = crate::mcp_http_client::redact_secrets_in_text(&res.stdout);
    let stderr = crate::mcp_http_client::redact_secrets_in_text(&res.stderr);
    let output_sha256 = ledger::sha256_hex(stdout.as_bytes());

    if res.timed_out {
        return Ok(json!({
            "ok": false, "status": "timeout", "exit_code": Value::Null, "engine": spec.id,
            "binary": spec.binary, "version": version, "stdout": stdout, "stderr": stderr,
            "truncated": res.truncated, "wall_ms": wall_ms, "code_sha256": code_sha256, "output_sha256": output_sha256,
        }));
    }
    Ok(json!({
        "ok": res.exit_code == Some(0), "exit_code": res.exit_code, "engine": spec.id,
        "binary": spec.binary, "version": version, "stdout": stdout, "stderr": stderr,
        "truncated": res.truncated, "wall_ms": wall_ms, "code_sha256": code_sha256, "output_sha256": output_sha256,
    }))
}

pub fn run_external_cas_eval(_env: &ResearchEnv, _session: &str, args: &Value) -> Result<Value, String> {
    run_external_cas_eval_with_path(args, std::env::var_os("PATH").as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_and_eval_with_fake_engine_in_temp_path() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = detect_scientific_engines_in_path(Some(tmp.path().as_os_str()));
        assert_eq!(missing.len(), 6);
        assert!(missing.iter().all(|e| !e.available && e.path.is_none() && e.version.is_none()));
        let unavail = run_external_cas_eval_with_path(&json!({ "engine": "julia", "code": "println(1+1)" }), Some(tmp.path().as_os_str())).unwrap();
        assert_eq!((unavail["ok"].as_bool(), unavail["status"].as_str()), (Some(false), Some("engine_unavailable")));
        assert!(run_external_cas_eval_with_path(&json!({ "engine": "unknown", "code": "1" }), None).is_err());

        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let fake_julia = tmp.path().join("julia");
            let script = "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"julia version 9.9.9\"; exit 0; fi\n\
                          if [ -n \"${OPENAI_API_KEY:-}\" ]; then echo \"LEAK:$OPENAI_API_KEY\" >&2; exit 2; fi\n\
                          echo \"args:$1\"\ncat \"$2\"\nif grep -q \"SLEEP\" \"$2\" 2>/dev/null; then sleep 3; fi\nexit 0\n";
            fs::write(&fake_julia, script).unwrap();
            fs::set_permissions(&fake_julia, fs::Permissions::from_mode(0o755)).unwrap();

            let detected = detect_scientific_engines_in_path(Some(tmp.path().as_os_str()));
            let jl = detected.iter().find(|e| e.id == "julia").unwrap();
            assert!(jl.available && jl.version.as_deref() == Some("julia version 9.9.9"));

            let code = "println(2+2)\n";
            let out = run_external_cas_eval_with_path(&json!({ "engine": "julia", "code": code, "timeout_s": 5 }), Some(tmp.path().as_os_str())).unwrap();
            assert_eq!((out["ok"].as_bool(), out["version"].as_str(), out["truncated"].as_bool()), (Some(true), Some("julia version 9.9.9"), Some(false)));
            assert_eq!(out["code_sha256"].as_str(), Some(ledger::sha256_hex(code.as_bytes()).as_str()));
            assert!(out["stdout"].as_str().unwrap().contains("args:--startup-file=no"));
            assert!(out["stdout"].as_str().unwrap().contains("println(2+2)"));

            let timed = run_external_cas_eval_with_path(&json!({ "engine": "julia", "code": "SLEEP\n", "timeout_s": 1 }), Some(tmp.path().as_os_str())).unwrap();
            assert_eq!((timed["ok"].as_bool(), timed["status"].as_str()), (Some(false), Some("timeout")));
        }
    }

    #[test]
    fn scrubbed_env_strips_api_keys() {
        #[cfg(unix)] {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "test -z \"${ANTHROPIC_API_KEY:-}\" && test -z \"${RE_SEARCH_API_KEY:-}\""]);
            cmd.env("ANTHROPIC_API_KEY", "secret-a").env("RE_SEARCH_API_KEY", "secret-b");
            assert_eq!(run_command_bounded(&mut cmd, Duration::from_secs(3), 1024).unwrap().exit_code, Some(0));
        }
    }
}
