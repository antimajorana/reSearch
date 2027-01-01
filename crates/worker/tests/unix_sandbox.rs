//! Integration tests for Unix worker pipes, containment, check role, and timeouts.
//! Discovers `python3` from `RE_SEARCH_PYTHON` (or `RESEARCH_CORE_PYTHON`) or `PATH`;
//! skips gracefully only when `sympy` is unavailable.
#![cfg(unix)]

use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use worker::sandbox::Sandbox;
use worker::unix::process_is_gone;
use worker::unix_sandbox::{build_default_unix_sandbox, ContainedUnixSandbox};
use worker::{Worker, WorkerConfig, WorkerError, WorkerRole};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "research-unix-sandbox-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        TempDirGuard(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn find_python_with_sympy() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["RE_SEARCH_PYTHON", "RESEARCH_CORE_PYTHON"] {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() {
                candidates.push(PathBuf::from(val));
            }
        }
    }
    if candidates.is_empty() {
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in ["python3", "python"] {
                    let cand = dir.join(name);
                    if cand.is_file() {
                        candidates.push(cand);
                    }
                }
            }
        }
    }
    for cand in candidates {
        let ok = Command::new(&cand)
            .args(["-c", "import sympy"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Some(cand);
        }
    }
    None
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn make_config(python: &Path, scratch: &Path, pycache: &Path) -> WorkerConfig {
    WorkerConfig {
        python: python.to_path_buf(),
        script: repo_root().join("python/worker.py"),
        scratch: scratch.to_path_buf(),
        pycache: pycache.to_path_buf(),
        startup_timeout: Duration::from_secs(60),
        job_memory_limit_bytes: None,
    }
}

#[test]
fn solver_and_check_roles_work_on_unix() {
    let Some(python) = find_python_with_sympy() else {
        eprintln!("SKIPPED: no Python with sympy found (set RE_SEARCH_PYTHON)");
        return;
    };
    let tmp = TempDirGuard::new("roles");
    let scratch = tmp.path().join("scratch");
    let pycache = tmp.path().join("pycache");

    let mut solver = Worker::new(
        make_config(&python, &scratch, &pycache),
        build_default_unix_sandbox(scratch.clone(), pycache.clone()),
    );
    let (res, ep) = solver
        .evaluate_in_epoch(
            "x = Symbol('x')\n\
             print('noise')\n\
             lhs = (x + 1)**2\n\
             rhs = expand(lhs)\n\
             save_expr('lhs', lhs)\n\
             save_expr('rhs', rhs)\n\
             integrate(x * sin(x), x)",
            Duration::from_secs(30),
            None,
        )
        .expect("solver evaluate");
    assert_eq!(ep, 1);
    assert_eq!(res["stdout"], "noise\n");
    assert_eq!(res["value"], "-x*cos(x) + sin(x)");
    assert!(res.get("error").is_none(), "unexpected error: {res}");
    let lhs_srepr = res["exprs_out"]["lhs"].as_str().expect("lhs srepr").to_string();
    let rhs_srepr = res["exprs_out"]["rhs"].as_str().expect("rhs srepr").to_string();

    let mut checker = Worker::new_with_role(
        make_config(&python, &scratch, &pycache),
        build_default_unix_sandbox(scratch, pycache),
        WorkerRole::Check,
    );
    let (canon, cep) = checker
        .canonicalize_expr(&lhs_srepr, Duration::from_secs(30), None)
        .expect("check canonicalize");
    assert_eq!(cep, 1);
    assert!(canon.portable, "expected portable expr: {canon:?}");
    assert_eq!(canon.latex, r"\left(x + 1\right)^{2}");

    let handles = BTreeMap::from([("lhs".into(), lhs_srepr), ("rhs".into(), rhs_srepr)]);
    let (chk, _) = checker
        .run_check("identity_symbolic", &handles, json!({}), Duration::from_secs(30), Some(1))
        .expect("identity_symbolic check");
    assert_eq!(chk["outcome"], "pass", "unexpected check result: {chk}");

    let err = checker.evaluate("1 + 1", Duration::from_secs(5)).unwrap_err();
    assert!(matches!(err, WorkerError::Protocol(_)), "{err}");
}

#[cfg(target_os = "linux")]
#[test]
fn bwrap_sandbox_blocks_outside_writes_and_network() {
    let Some(python) = find_python_with_sympy() else {
        eprintln!("SKIPPED: no Python with sympy found (set RE_SEARCH_PYTHON)");
        return;
    };
    if !ContainedUnixSandbox::is_available() {
        eprintln!("SKIPPED: bwrap unavailable on this Linux host");
        return;
    }

    let tmp = TempDirGuard::new("bwrap");
    let scratch = tmp.path().join("scratch");
    let pycache = tmp.path().join("pycache");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).expect("create outside dir");
    let secret = outside.join("secret.txt");
    fs::write(&secret, "host-secret").expect("write host secret");
    let outside_escape = outside.join("escape.txt");
    let var_tmp_escape = PathBuf::from(format!("/var/tmp/research-escape-{}", std::process::id()));
    let _ = fs::remove_file(&var_tmp_escape);

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    listener.set_nonblocking(true).expect("set nonblocking");
    let port = listener.local_addr().expect("local addr").port();

    let sandbox = ContainedUnixSandbox::new(scratch.clone(), pycache.clone()).expect("bwrap sandbox");
    assert_eq!(sandbox.containment().backend, "linux-bwrap");
    assert!(sandbox.containment().is_contained());

    let mut worker = Worker::new(make_config(&python, &scratch, &pycache), Box::new(sandbox));
    let code = format!(
        r#"import json, pathlib, socket
scratch = pathlib.Path({scratch:?})
outside_escape = pathlib.Path({outside_escape:?})
var_tmp_escape = pathlib.Path({var_tmp_escape:?})
secret = pathlib.Path({secret:?})
port = {port}
inside = scratch / 'inside.txt'
inside.write_text('ok', encoding='utf-8')
def blocked_write(p):
    try:
        pathlib.Path(p).write_text('bad', encoding='utf-8')
        return False
    except OSError:
        return True
def blocked_read(p):
    try:
        pathlib.Path(p).read_text(encoding='utf-8')
        return False
    except OSError:
        return True
try:
    s = socket.create_connection(('127.0.0.1', port), timeout=1.0)
    s.close()
    net_blocked = False
except OSError:
    net_blocked = True
numpy_ok = True
try:
    import numpy
    numpy_ok = bool(numpy.zeros(4).sum() == 0)
except ImportError:
    pass
print(json.dumps({{
    'inside_ok': inside.read_text(encoding='utf-8') == 'ok',
    'outside_write_blocked': blocked_write(outside_escape),
    'usr_write_blocked': blocked_write('/usr/research-escape-test'),
    'var_tmp_write_blocked': blocked_write(var_tmp_escape),
    'outside_read_blocked': blocked_read(secret),
    'net_blocked': net_blocked,
    'numpy_ok': numpy_ok,
}}))"#,
        scratch = scratch.to_string_lossy(),
        port = port,
        outside_escape = outside_escape.to_string_lossy(),
        var_tmp_escape = var_tmp_escape.to_string_lossy(),
        secret = secret.to_string_lossy(),
    );
    let res = worker.evaluate(&code, Duration::from_secs(30)).expect("sandbox probe evaluate");
    assert!(res.get("error").is_none(), "probe error: {res}");
    let raw = res["stdout"].as_str().expect("json stdout");
    let report: serde_json::Value = serde_json::from_str(raw.trim()).expect("parse probe json");
    assert_eq!(report["inside_ok"], true, "{report}");
    assert_eq!(report["outside_write_blocked"], true, "{report}");
    assert_eq!(report["usr_write_blocked"], true, "{report}");
    assert_eq!(report["var_tmp_write_blocked"], true, "{report}");
    assert_eq!(report["outside_read_blocked"], true, "{report}");
    assert_eq!(report["net_blocked"], true, "{report}");
    assert_eq!(report["numpy_ok"], true, "{report}");
    assert_eq!(fs::read_to_string(scratch.join("inside.txt")).unwrap(), "ok");
    assert!(!outside_escape.exists(), "outside escape file leaked onto host");
    assert!(!var_tmp_escape.exists(), "/var/tmp escape file leaked onto host");
    assert!(listener.accept().is_err(), "sandbox unexpectedly reached host loopback listener");
}

#[test]
fn timeout_kills_infinite_loop_and_respawns_fresh_epoch() {
    let Some(python) = find_python_with_sympy() else {
        eprintln!("SKIPPED: no Python with sympy found (set RE_SEARCH_PYTHON)");
        return;
    };
    let tmp = TempDirGuard::new("timeout");
    let scratch = tmp.path().join("scratch");
    let pycache = tmp.path().join("pycache");

    let mut w = Worker::new(
        make_config(&python, &scratch, &pycache),
        build_default_unix_sandbox(scratch, pycache),
    );
    let (r, ep) = w.evaluate_in_epoch("sentinel = 42\nsentinel", Duration::from_secs(30), None).unwrap();
    assert_eq!(ep, 1);
    assert_eq!(r["value"], "42");
    let first_pid = w.worker_pid().expect("host pid");

    let started = Instant::now();
    let err = w.evaluate("while True: pass", Duration::from_secs(2)).unwrap_err();
    assert!(matches!(err, WorkerError::Timeout(_)), "{err}");
    assert_eq!(w.live_epoch(), None);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(process_is_gone(first_pid, 5000), "worker pid {first_pid} survived timeout kill");

    let err = w.evaluate_in_epoch("1 + 1", Duration::from_secs(5), Some(1)).unwrap_err();
    assert!(matches!(err, WorkerError::EpochMismatch { expected: 1, actual: None }), "{err}");
    assert_eq!(w.spawn_count(), 1);

    let (r2, ep2) = w.evaluate_in_epoch("'sentinel' in dir()", Duration::from_secs(30), None).unwrap();
    assert_eq!(ep2, 2);
    assert_eq!(w.live_epoch(), Some(2));
    assert_eq!(r2["value"], "False");
    assert_eq!(w.spawn_count(), 2);

    let second_pid = w.worker_pid().expect("second host pid");
    drop(w);
    assert!(process_is_gone(second_pid, 5000), "worker pid {second_pid} survived drop");
}
