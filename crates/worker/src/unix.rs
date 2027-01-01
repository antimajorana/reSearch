//! Unix helpers: CLOEXEC-safe anonymous pipes, process-group containment,
//! `PR_SET_PDEATHSIG`, `RLIMIT_AS`, and scoped FD inheritance.

use crate::sandbox::{Contained, WorkerLaunch};
use crate::{WorkerConfig, WorkerRole, DEFAULT_JOB_MEMORY_LIMIT_BYTES};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::io::{FromRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Minimum virtual address ceiling (`4 GiB`) applied on Unix when the worker
/// uses the default `2 GiB` limit, leaving headroom for OpenBLAS/NumPy virtual
/// mappings that do not represent committed RSS.
pub const MIN_UNIX_RLIMIT_AS_BYTES: usize = 4 * 1024 * 1024 * 1024;

const FALLBACK_MAX_FD_SCAN: libc::c_int = 65_536;
const SAFE_UNIX_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

pub enum Direction {
    ToChild,
    FromChild,
}

fn set_cloexec(fd: RawFd, enabled: bool) -> io::Result<()> {
    // SAFETY: `fd` is a valid open descriptor owned by the caller.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let desired = if enabled { flags | libc::FD_CLOEXEC } else { flags & !libc::FD_CLOEXEC };
    if desired != flags && unsafe { libc::fcntl(fd, libc::F_SETFD, desired) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn ensure_fd_ge_3(fd: RawFd) -> io::Result<RawFd> {
    if fd >= 3 {
        return Ok(fd);
    }
    // SAFETY: duplicates `fd` to the lowest unused descriptor >= 3 with CLOEXEC set.
    let duped = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    let dup_err = (duped < 0).then(io::Error::last_os_error);
    // SAFETY: close the original descriptor < 3 whether dup succeeded or failed.
    unsafe { libc::close(fd) };
    match dup_err {
        Some(err) => Err(err),
        None => Ok(duped),
    }
}

/// One anonymous POSIX pipe. Both ends carry `FD_CLOEXEC` in the parent so
/// unrelated concurrent spawns never inherit them; `pre_exec` clears
/// `FD_CLOEXEC` only for the target child's `inherit_handles` list.
pub struct UnixPipePair {
    ours: Option<File>,
    theirs: RawFd,
}

impl UnixPipePair {
    pub fn new(direction: Direction) -> io::Result<UnixPipePair> {
        let mut fds: [libc::c_int; 2] = [-1, -1];
        // SAFETY: `fds` points to two writable `c_int` slots.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let (raw_ours, raw_theirs) = match direction {
            Direction::ToChild => (fds[1], fds[0]),
            Direction::FromChild => (fds[0], fds[1]),
        };
        let ours_fd = match ensure_fd_ge_3(raw_ours) {
            Ok(fd) => fd,
            Err(e) => {
                // SAFETY: `raw_ours` was already closed by `ensure_fd_ge_3`.
                unsafe { libc::close(raw_theirs) };
                return Err(e);
            }
        };
        let theirs_fd = match ensure_fd_ge_3(raw_theirs) {
            Ok(fd) => fd,
            Err(e) => {
                // SAFETY: `raw_theirs` was already closed by `ensure_fd_ge_3`.
                unsafe { libc::close(ours_fd) };
                return Err(e);
            }
        };
        if let Err(e) = set_cloexec(ours_fd, true).and_then(|()| set_cloexec(theirs_fd, true)) {
            // SAFETY: both descriptors are owned locally on error.
            unsafe {
                libc::close(ours_fd);
                libc::close(theirs_fd);
            }
            return Err(e);
        }
        // SAFETY: `ours_fd` is valid and owned uniquely by `File`.
        let ours = unsafe { File::from_raw_fd(ours_fd) };
        Ok(UnixPipePair { ours: Some(ours), theirs: theirs_fd })
    }

    /// Child FD number to pass on the child's command line and in `inherit_handles`.
    pub fn their_handle_value(&self) -> usize {
        self.theirs as usize
    }

    /// Close the parent's copy of the child FD (after spawn) and return the parent stream.
    pub fn into_ours(mut self) -> File {
        self.close_theirs();
        self.ours.take().expect("our pipe end is present until taken")
    }

    fn close_theirs(&mut self) {
        if self.theirs >= 0 {
            // SAFETY: valid FD owned by `self`, closed once.
            unsafe { libc::close(self.theirs) };
            self.theirs = -1;
        }
    }
}

impl Drop for UnixPipePair {
    fn drop(&mut self) {
        self.close_theirs();
    }
}

/// Child process spawned into its own process group (`setpgid(0, 0)`), killed
/// as a process group and reaped on `kill_tree` or `Drop`.
pub struct UnixChild {
    child: Child,
    reaped: bool,
}

impl UnixChild {
    pub fn child(&mut self) -> &mut Child {
        &mut self.child
    }

    pub fn kill_tree(&mut self) {
        if self.reaped {
            return;
        }
        let pid = self.child.id() as libc::pid_t;
        if pid > 0 {
            // SAFETY: `self.child` has not been reaped yet, so `pid` cannot be
            // recycled; `pre_exec` placed it in its own process group.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
        let _ = self.child.wait();
        self.reaped = true;
    }
}

impl Contained for UnixChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn try_wait(&mut self) -> io::Result<Option<u32>> {
        match self.child.try_wait()? {
            Some(status) => {
                self.reaped = true;
                let code = status
                    .code()
                    .map(|c| c as u32)
                    .or_else(|| status.signal().map(|s| 128 + s as u32))
                    .unwrap_or(1);
                Ok(Some(code))
            }
            None => Ok(None),
        }
    }

    fn kill_tree(&mut self) {
        UnixChild::kill_tree(self);
    }
}

impl Drop for UnixChild {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

fn effective_rlimit_as(limit_bytes: Option<usize>) -> io::Result<Option<libc::rlim_t>> {
    let Some(limit) = limit_bytes else {
        return Ok(None);
    };
    if limit == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "job_memory_limit_bytes must be greater than zero",
        ));
    }
    let effective = if limit == DEFAULT_JOB_MEMORY_LIMIT_BYTES {
        limit.max(MIN_UNIX_RLIMIT_AS_BYTES)
    } else {
        limit
    };
    Ok(Some(effective as libc::rlim_t))
}

fn parse_fd_list(handles: &[usize]) -> io::Result<Vec<RawFd>> {
    let mut out = Vec::with_capacity(handles.len());
    for &raw in handles {
        let fd = RawFd::try_from(raw)
            .ok()
            .filter(|&v| v >= 3)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid inherit fd {raw}")))?;
        if !out.contains(&fd) {
            out.push(fd);
        }
    }
    Ok(out)
}

#[inline]
fn fd_in_slice(fd: RawFd, keep: &[RawFd]) -> bool {
    keep.contains(&fd)
}

#[inline]
unsafe fn close_if_inheritable(fd: RawFd) {
    // Only close FDs without FD_CLOEXEC so Rust std::process::Command's internal
    // CLOEXEC exec-error pipe remains intact to report spawn failures.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags >= 0 && (flags & libc::FD_CLOEXEC) == 0 {
        unsafe { libc::close(fd) };
    }
}

#[cfg(target_os = "linux")]
fn parse_ascii_fd(bytes: &[u8]) -> Option<RawFd> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..end];
    if slice.is_empty() {
        return None;
    }
    let mut val: u32 = 0;
    for &b in slice {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    RawFd::try_from(val).ok()
}

/// Async-signal-safe closure of all inheritable FDs >= 3 outside `keep`.
unsafe fn close_unlisted_fds(keep: &[RawFd]) {
    #[cfg(target_os = "linux")]
    {
        let dir_fd = unsafe {
            libc::open(
                c"/proc/self/fd".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if dir_fd >= 0 {
            let mut buf = [0u8; 4096];
            loop {
                let n = unsafe {
                    libc::syscall(libc::SYS_getdents64, dir_fd, buf.as_mut_ptr(), buf.len())
                };
                if n <= 0 {
                    break;
                }
                let n = n as usize;
                let mut offset = 0usize;
                while offset + 20 <= n {
                    let reclen = u16::from_ne_bytes([buf[offset + 16], buf[offset + 17]]) as usize;
                    if reclen < 20 || offset + reclen > n {
                        break;
                    }
                    if let Some(fd) = parse_ascii_fd(&buf[offset + 19..offset + reclen]) {
                        if fd >= 3 && fd != dir_fd && !fd_in_slice(fd, keep) {
                            unsafe { close_if_inheritable(fd) };
                        }
                    }
                    offset += reclen;
                }
            }
            unsafe { libc::close(dir_fd) };
            return;
        }
    }

    let mut nofile = libc::rlimit { rlim_cur: FALLBACK_MAX_FD_SCAN as libc::rlim_t, rlim_max: 0 };
    let limit = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut nofile) } == 0 {
        nofile.rlim_cur.min(FALLBACK_MAX_FD_SCAN as libc::rlim_t) as RawFd
    } else {
        FALLBACK_MAX_FD_SCAN
    };
    for fd in 3..limit {
        if !fd_in_slice(fd, keep) {
            unsafe { close_if_inheritable(fd) };
        }
    }
}

fn configure_pre_exec(cmd: &mut Command, keep_fds: Vec<RawFd>, rlimit_as: Option<libc::rlim_t>) {
    // SAFETY: capture parent PID before fork; the closure only invokes
    // async-signal-safe libc/syscall primitives with zero heap allocation.
    let parent_pid = unsafe { libc::getpid() };
    unsafe {
        cmd.pre_exec(move || {
            if libc::setpgid(0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            #[cfg(target_os = "linux")]
            {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0) != 0
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent_pid {
                    libc::_exit(127);
                }
            }
            #[cfg(not(target_os = "linux"))]
            let _ = parent_pid;
            if let Some(target) = rlimit_as {
                let mut cur = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                if libc::getrlimit(libc::RLIMIT_AS, &mut cur) != 0 {
                    return Err(io::Error::last_os_error());
                }
                cur.rlim_cur = target.min(cur.rlim_max);
                if libc::setrlimit(libc::RLIMIT_AS, &cur) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            close_unlisted_fds(&keep_fds);
            for &fd in &keep_fds {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 {
                    return Err(io::Error::last_os_error());
                }
                if (flags & libc::FD_CLOEXEC) != 0
                    && libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) != 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

/// Spawn an arbitrary `Command` inside a fresh process group (`setpgid(0, 0)`),
/// preserving its configured environment and stdio streams.
pub fn spawn_in_pgrp(mut cmd: Command) -> io::Result<UnixChild> {
    configure_pre_exec(&mut cmd, Vec::new(), None);
    let child = cmd.spawn()?;
    Ok(UnixChild { child, reaped: false })
}

/// Spawn a worker launch with cleared environment, redirected stdio (`/dev/null`),
/// scoped FD inheritance, process-group containment, and optional `RLIMIT_AS`.
pub fn spawn_extended(launch: &WorkerLaunch) -> io::Result<UnixChild> {
    let keep_fds = parse_fd_list(&launch.inherit_handles)?;
    let rlimit_as = effective_rlimit_as(launch.job_memory_limit_bytes)?;
    let mut cmd = Command::new(&launch.exe);
    cmd.args(&launch.args)
        .current_dir(&launch.cwd)
        .env_clear()
        .envs(&launch.env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_pre_exec(&mut cmd, keep_fds, rlimit_as);
    let child = cmd.spawn()?;
    Ok(UnixChild { child, reaped: false })
}

/// Prepare directories, pipes, environment, and [`WorkerLaunch`] for a Unix worker.
pub(crate) fn prepare_unix_launch(
    config: &WorkerConfig,
    role: WorkerRole,
) -> io::Result<(WorkerLaunch, UnixPipePair, UnixPipePair)> {
    fs::create_dir_all(&config.scratch)?;
    fs::create_dir_all(config.scratch.join("mpl"))?;
    fs::create_dir_all(&config.pycache)?;
    let scratch: PathBuf = fs::canonicalize(&config.scratch).unwrap_or_else(|_| config.scratch.clone());
    let pycache: PathBuf = fs::canonicalize(&config.pycache).unwrap_or_else(|_| config.pycache.clone());
    let script: PathBuf = fs::canonicalize(&config.script).unwrap_or_else(|_| config.script.clone());

    let to_child = UnixPipePair::new(Direction::ToChild)?;
    let from_child = UnixPipePair::new(Direction::FromChild)?;

    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut env = BTreeMap::new();
    env.insert("PATH".into(), SAFE_UNIX_PATH.into());
    env.insert("HOME".into(), s(&scratch));
    env.insert("TMPDIR".into(), s(&scratch));
    env.insert("TEMP".into(), s(&scratch));
    env.insert("TMP".into(), s(&scratch));
    env.insert("PYTHONPYCACHEPREFIX".into(), s(&pycache));
    env.insert("MPLCONFIGDIR".into(), s(&scratch.join("mpl")));
    env.insert("PYTHONNOUSERSITE".into(), "1".into());
    env.insert("PYTHONIOENCODING".into(), "utf-8".into());
    env.insert("OPENBLAS_NUM_THREADS".into(), "1".into());
    env.insert("OMP_NUM_THREADS".into(), "1".into());

    let mut args = vec![
        "-u".to_string(),
        s(&script),
        to_child.their_handle_value().to_string(),
        from_child.their_handle_value().to_string(),
    ];
    args.extend(role.cli_args().iter().map(|arg| arg.to_string()));
    let launch = WorkerLaunch {
        exe: config.python.clone(),
        args,
        cwd: scratch,
        env,
        inherit_handles: vec![to_child.their_handle_value(), from_child.their_handle_value()],
        job_memory_limit_bytes: Some(config.effective_job_memory_limit_bytes()),
    };
    Ok((launch, to_child, from_child))
}

/// True if `pid` no longer exists (or disappears within `wait_ms`).
pub fn process_is_gone(pid: u32, wait_ms: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(u64::from(wait_ms));
    loop {
        // SAFETY: signal 0 only checks process existence without delivering a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc != 0 {
            return io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
