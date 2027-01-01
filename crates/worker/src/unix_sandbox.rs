//! Unix worker sandboxes: Linux `bubblewrap` (`bwrap`), macOS Seatbelt
//! (`sandbox-exec`), and fallback [`ProcessGroupSandbox`].

use crate::sandbox::{Contained, Containment, Sandbox, WorkerLaunch};
use crate::unix::spawn_extended;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
const RO_SYSTEM_PATHS: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/etc/alternatives",
    "/etc/ld.so.cache",
    "/opt",
];

#[cfg(target_os = "linux")]
const BROAD_FORBIDDEN_RO_ROOTS: &[&str] = &["/", "/home", "/tmp", "/var", "/proc", "/dev"];

#[cfg(target_os = "linux")]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0).unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn find_bwrap() -> Option<PathBuf> {
    let default = PathBuf::from("/usr/bin/bwrap");
    if is_executable_file(&default) {
        return Some(default);
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("bwrap");
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn probe_bwrap() -> Option<PathBuf> {
    use std::process::{Command, Stdio};
    static CACHED: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            let bwrap = find_bwrap()?;
            let status = Command::new(&bwrap)
                .args([
                    "--ro-bind",
                    "/",
                    "/",
                    "--tmpfs",
                    "/tmp",
                    "--unshare-net",
                    "--unshare-pid",
                    "--die-with-parent",
                    "true",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .ok()?;
            status.success().then_some(bwrap)
        })
        .clone()
}

#[cfg(target_os = "linux")]
fn find_worker_script_arg(args: &[String]) -> Option<PathBuf> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-u" || arg == "-B" || arg == "-s" || arg == "-E" || arg == "-S" {
            continue;
        }
        if arg == "-c" || arg == "-m" || arg == "-W" || arg == "-X" {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        let path = PathBuf::from(arg);
        if path.is_file() {
            return Some(path);
        }
        return None;
    }
    None
}

#[cfg(target_os = "linux")]
fn push_extra_ro_mount(
    args: &mut Vec<String>,
    covered_roots: &mut Vec<PathBuf>,
    target_file: &Path,
) {
    let canonical = fs::canonicalize(target_file).unwrap_or_else(|_| target_file.to_path_buf());
    let Some(parent) = canonical.parent() else {
        return;
    };
    if covered_roots.iter().any(|root| parent.starts_with(root)) {
        return;
    }
    let bind_target = if BROAD_FORBIDDEN_RO_ROOTS.iter().any(|&r| parent == Path::new(r)) {
        canonical.as_path()
    } else {
        covered_roots.push(parent.to_path_buf());
        parent
    };
    let s = bind_target.to_string_lossy().into_owned();
    args.push("--ro-bind".into());
    args.push(s.clone());
    args.push(s);
}

#[cfg(target_os = "linux")]
fn build_bwrap_args(
    launch: &WorkerLaunch,
    scratch: &Path,
    pycache: &Path,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "--die-with-parent",
        "--new-session",
        "--unshare-net",
        "--unshare-ipc",
        "--unshare-uts",
        "--unshare-pid",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/home",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();

    let mut covered_roots = Vec::new();
    for &entry in RO_SYSTEM_PATHS {
        let path = Path::new(entry);
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if let Ok(link_target) = fs::read_link(path) {
                    args.push("--symlink".into());
                    args.push(link_target.to_string_lossy().into_owned());
                    args.push(entry.to_string());
                }
            }
            Ok(meta) => {
                args.push("--ro-bind".into());
                args.push(entry.to_string());
                args.push(entry.to_string());
                if meta.is_dir() {
                    covered_roots.push(path.to_path_buf());
                }
            }
            Err(_) => {}
        }
    }

    if launch.exe.is_absolute() && launch.exe.exists() {
        push_extra_ro_mount(&mut args, &mut covered_roots, &launch.exe);
    }
    if let Some(script_path) = find_worker_script_arg(&launch.args) {
        push_extra_ro_mount(&mut args, &mut covered_roots, &script_path);
    }

    let scratch_s = scratch.to_string_lossy().into_owned();
    args.push("--bind".into());
    args.push(scratch_s.clone());
    args.push(scratch_s.clone());

    let pycache_s = pycache.to_string_lossy().into_owned();
    if pycache != scratch {
        args.push("--bind".into());
        args.push(pycache_s.clone());
        args.push(pycache_s);
    }

    args.push("--chdir".into());
    args.push(scratch_s);
    args.push("--clearenv".into());
    for (k, v) in &launch.env {
        args.push("--setenv".into());
        args.push(k.clone());
        args.push(v.clone());
    }
    args.push("--".into());
    args.push(launch.exe.to_string_lossy().into_owned());
    args.extend(launch.args.iter().cloned());
    args
}

#[cfg(target_os = "macos")]
fn escape_sbpl(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn build_seatbelt_profile(scratch: &Path, pycache: &Path) -> String {
    format!(
        "(version 1)(allow default)(deny network*)(deny file-write*)(allow file-write* (subpath \"{}\") (subpath \"{}\") (literal \"/dev/null\"))",
        escape_sbpl(scratch),
        escape_sbpl(pycache),
    )
}

/// OS-enforced Unix sandbox backed by `bubblewrap` on Linux or `sandbox-exec`
/// (Seatbelt) on macOS.
pub struct ContainedUnixSandbox {
    scratch: PathBuf,
    pycache: PathBuf,
    #[cfg(target_os = "linux")]
    bwrap: PathBuf,
}

impl ContainedUnixSandbox {
    pub fn is_available() -> bool {
        #[cfg(target_os = "linux")]
        {
            probe_bwrap().is_some()
        }
        #[cfg(target_os = "macos")]
        {
            Path::new("/usr/bin/sandbox-exec").is_file()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            false
        }
    }

    pub fn new(scratch: PathBuf, pycache: PathBuf) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let bwrap = probe_bwrap().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "bubblewrap (bwrap) is unavailable or cannot create unprivileged namespaces",
                )
            })?;
            Ok(ContainedUnixSandbox { scratch, pycache, bwrap })
        }
        #[cfg(target_os = "macos")]
        {
            if !Self::is_available() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "/usr/bin/sandbox-exec is unavailable",
                ));
            }
            Ok(ContainedUnixSandbox { scratch, pycache })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (scratch, pycache);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "no OS-enforced Unix sandbox backend for this platform",
            ))
        }
    }

    fn ensure_writable_dirs(&self, launch: &WorkerLaunch) -> io::Result<(PathBuf, PathBuf)> {
        fs::create_dir_all(&self.scratch)?;
        fs::create_dir_all(self.scratch.join("mpl"))?;
        fs::create_dir_all(&self.pycache)?;
        fs::create_dir_all(&launch.cwd)?;
        let scratch = fs::canonicalize(&self.scratch)?;
        let pycache = fs::canonicalize(&self.pycache)?;
        Ok((scratch, pycache))
    }
}

impl Sandbox for ContainedUnixSandbox {
    fn containment(&self) -> Containment {
        #[cfg(target_os = "linux")]
        let backend = "linux-bwrap";
        #[cfg(target_os = "macos")]
        let backend = "macos-seatbelt";
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let backend = "unix-process-group";
        Containment {
            backend,
            filesystem_restricted: cfg!(any(target_os = "linux", target_os = "macos")),
            network_restricted: cfg!(any(target_os = "linux", target_os = "macos")),
            process_tree_killed_with_core: true,
        }
    }

    fn spawn_worker(&self, launch: WorkerLaunch) -> io::Result<Box<dyn Contained>> {
        let (scratch, pycache) = self.ensure_writable_dirs(&launch)?;
        #[cfg(target_os = "linux")]
        {
            let wrapped = WorkerLaunch {
                exe: self.bwrap.clone(),
                args: build_bwrap_args(&launch, &scratch, &pycache),
                cwd: scratch,
                env: BTreeMap::new(),
                inherit_handles: launch.inherit_handles,
                job_memory_limit_bytes: launch.job_memory_limit_bytes,
            };
            Ok(Box::new(spawn_extended(&wrapped)?))
        }
        #[cfg(target_os = "macos")]
        {
            let mut args = vec![
                "-p".to_string(),
                build_seatbelt_profile(&scratch, &pycache),
                launch.exe.to_string_lossy().into_owned(),
            ];
            args.extend(launch.args);
            let wrapped = WorkerLaunch {
                exe: PathBuf::from("/usr/bin/sandbox-exec"),
                args,
                cwd: launch.cwd,
                env: launch.env,
                inherit_handles: launch.inherit_handles,
                job_memory_limit_bytes: launch.job_memory_limit_bytes,
            };
            Ok(Box::new(spawn_extended(&wrapped)?))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (scratch, pycache, BTreeMap::<String, String>::new());
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "no OS-enforced Unix sandbox backend for this platform",
            ))
        }
    }
}

/// Process-group fallback when `bwrap` / `sandbox-exec` is unavailable.
/// Kills the process tree with the core, without filesystem or network confinement.
pub struct ProcessGroupSandbox;

impl Sandbox for ProcessGroupSandbox {
    fn containment(&self) -> Containment {
        Containment {
            backend: "unix-process-group",
            filesystem_restricted: false,
            network_restricted: false,
            process_tree_killed_with_core: true,
        }
    }

    fn spawn_worker(&self, launch: WorkerLaunch) -> io::Result<Box<dyn Contained>> {
        Ok(Box::new(spawn_extended(&launch)?))
    }
}

/// Return [`ContainedUnixSandbox`] when the platform backend is available,
/// otherwise fall back to [`ProcessGroupSandbox`].
pub fn build_default_unix_sandbox(scratch: PathBuf, pycache: PathBuf) -> Box<dyn Sandbox> {
    match ContainedUnixSandbox::new(scratch, pycache) {
        Ok(contained) => Box::new(contained),
        Err(_) => Box::new(ProcessGroupSandbox),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_group_sandbox_is_not_contained() {
        let c = ProcessGroupSandbox.containment();
        assert_eq!(c.backend, "unix-process-group");
        assert!(!c.is_contained());
        assert!(c.process_tree_killed_with_core);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bwrap_args_hide_home_and_bind_scratch() {
        let launch = WorkerLaunch {
            exe: PathBuf::from("/opt/pyenv/shims/python3"),
            args: vec!["-u".into(), "/home/user/repo/python/worker.py".into()],
            cwd: PathBuf::from("/tmp/s"),
            env: BTreeMap::from([("HOME".into(), "/tmp/s".into())]),
            inherit_handles: vec![3, 4],
            job_memory_limit_bytes: None,
        };
        let args = build_bwrap_args(&launch, Path::new("/tmp/s"), Path::new("/tmp/p"));
        for flag in [
            "--die-with-parent",
            "--new-session",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-pid",
            "--clearenv",
            "/home",
            "/tmp/s",
            "/tmp/p",
        ] {
            assert!(args.iter().any(|a| a == flag), "missing {flag} in {args:?}");
        }
    }
}
