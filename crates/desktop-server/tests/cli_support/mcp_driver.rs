//! Helper to compile and configure a real-MCP-driving fake CLI executable (`mcp_cli_bin.rs`)
//! and locate the real `core.exe` & Python math runtime for true `#22` E2E parity tests.
#![allow(dead_code)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

static COMPILED_MCP_CLI: OnceLock<Result<PathBuf, String>> = OnceLock::new();

fn compile_mcp_cli() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("re-search-mcp-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let src = dir.join("mcp_cli_bin.rs");
    std::fs::write(&src, include_str!("mcp_cli_bin.rs")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("mcp_cli_json.rs"), include_str!("mcp_cli_json.rs"))
        .map_err(|e| e.to_string())?;
    let exe = dir.join(format!("mcp_cli_bin{}", std::env::consts::EXE_SUFFIX));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc)
        .arg("--edition")
        .arg("2021")
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .output()
        .map_err(|e| format!("failed to run rustc: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "rustc mcp_cli_bin.rs failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(exe)
}

pub struct McpCliHandle {
    pub dir: PathBuf,
    pub exe: PathBuf,
}

impl McpCliHandle {
    pub fn new(parent: &Path, name: &str, antigravity: bool) -> Self {
        let compiled = COMPILED_MCP_CLI
            .get_or_init(compile_mcp_cli)
            .clone()
            .expect("compile mcp_cli_bin");
        let dir = parent.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(compiled.file_name().unwrap());
        std::fs::copy(&compiled, &exe).unwrap();
        std::fs::write(
            dir.join("mode.txt"),
            if antigravity { "antigravity" } else { "claude" },
        )
        .unwrap();
        Self { dir, exe }
    }

    pub fn set_solver_plan(&self, lines: &[String]) {
        std::fs::write(self.dir.join("solver_plan.txt"), lines.join("\n")).unwrap();
    }

    pub fn set_verifier_plan(&self, lines: &[String]) {
        std::fs::write(self.dir.join("verifier_plan.txt"), lines.join("\n")).unwrap();
    }

    pub fn read_solver_trace(&self) -> Value {
        let raw = std::fs::read_to_string(self.dir.join("solver_trace.json"))
            .expect("solver_trace.json missing");
        serde_json::from_str(&raw).unwrap()
    }

    pub fn read_verifier_trace(&self) -> Value {
        let raw = std::fs::read_to_string(self.dir.join("verifier_trace.json"))
            .expect("verifier_trace.json missing");
        serde_json::from_str(&raw).unwrap()
    }

    pub fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(name)).ok()
    }
}

/// Locate the real compiled `core.exe` binary (`RE_SEARCH_CORE_EXE` or target `debug/core.exe`).
pub fn resolve_real_core_exe() -> PathBuf {
    if let Some(p) = std::env::var_os("RE_SEARCH_CORE_EXE").filter(|v| !v.is_empty()) {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return pb;
        }
    }
    let bin = format!("core{}", std::env::consts::EXE_SUFFIX);
    if let Some(td) = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(td).join("debug").join(&bin);
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Ok(cur) = std::env::current_exe() {
        for anc in cur.ancestors().skip(1) {
            let direct = anc.join(&bin);
            if direct.is_file() {
                return direct;
            }
            let dbg = anc.join("debug").join(&bin);
            if dbg.is_file() {
                return dbg;
            }
        }
    }
    panic!(
        "real `{bin}` binary not found; build `cargo build -p mcp-server --bin core` before running solve_cli_e2e_parity"
    );
}

/// Resolve configured Python math runtime (`RE_SEARCH_PYTHON` + `RE_SEARCH_WORKER_SCRIPT`).
pub fn resolve_math_runtime() -> (PathBuf, PathBuf) {
    let py = std::env::var_os("RE_SEARCH_PYTHON")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .expect("RE_SEARCH_PYTHON must point to an existing Python interpreter for SymPy E2E tests");
    let worker = std::env::var_os("RE_SEARCH_WORKER_SCRIPT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join("python/worker.py");
            repo.is_file().then_some(repo)
        })
        .expect("RE_SEARCH_WORKER_SCRIPT (or repo python/worker.py) must exist for SymPy E2E tests");
    (py, worker)
}
