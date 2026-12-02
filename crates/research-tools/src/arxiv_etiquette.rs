//! Cross-process single-connection arXiv API etiquette guard (`M9`).
//!
//! Enforces arXiv's published API guidelines:
//! - at most one active connection to arXiv at a time across all reSearch processes
//!   (`desktop-server`, `re-search`, and `core.exe` MCP subprocesses) via an exclusive OS
//!   advisory lock file (`std::fs::File::lock()`);
//! - at least 3 s between the completion of one arXiv response and the start of the next;
//! - automatic cooldown backoff on `/api/query` after an HTTP 403 refusal without blocking
//!   `/abs/`, `/e-print/`, or `/pdf/` endpoints.

use crate::net_rate::RateClock;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Minimum finish-to-start spacing between arXiv requests (arXiv API Terms of Use).
pub const ARXIV_MIN_GAP_MS: u64 = 3_000;

/// Default `/api/query` cooldown duration after an HTTP 403 refusal.
pub const ARXIV_API_403_BACKOFF_MS: u64 = 60_000;

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    last_completed_unix_ms: u64,
    #[serde(default)]
    api_403_until_unix_ms: u64,
}

#[derive(Debug, Default)]
struct LocalState {
    last_completed: Option<Duration>,
    api_403_until: Option<Duration>,
}

/// Shared arXiv single-connection + finish-to-start + 403-backoff coordinator owned by [`crate::net_rate::NetRateGate`].
pub struct ArxivEtiquette {
    lock_path: Option<PathBuf>,
    backoff_ms: u64,
    apply_on_loopback: bool,
    conn_lock: Mutex<()>,
    local: Mutex<LocalState>,
}

impl ArxivEtiquette {
    /// Default for isolated test gates (`NetRateGate::new`): disabled unless opted in via builder.
    pub fn disabled() -> Self {
        Self {
            lock_path: None,
            backoff_ms: 0,
            apply_on_loopback: false,
            conn_lock: Mutex::new(()),
            local: Mutex::new(LocalState::default()),
        }
    }

    /// Process-wide production coordinator (enabled on non-loopback arXiv hosts).
    pub fn process_wide() -> Self {
        Self {
            lock_path: Some(default_lock_path()),
            backoff_ms: ARXIV_API_403_BACKOFF_MS,
            apply_on_loopback: false,
            conn_lock: Mutex::new(()),
            local: Mutex::new(LocalState::default()),
        }
    }

    pub fn with_lock_path(mut self, path: PathBuf) -> Self {
        self.lock_path = Some(path);
        self.apply_on_loopback = true;
        self
    }

    pub fn with_api_403_backoff(mut self, backoff: Duration) -> Self {
        self.backoff_ms = u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX);
        self.apply_on_loopback = true;
        self
    }

    /// Acquire the single-connection guard for an arXiv request, sleeping until at least
    /// [`ARXIV_MIN_GAP_MS`] after the previous arXiv response completed.
    ///
    /// Returns `Err(reason)` if `is_api_query` is true and `/api/query` is currently in 403 backoff.
    pub fn acquire<'a>(
        &'a self,
        clock: &Arc<dyn RateClock>,
        is_loopback: bool,
        is_api_query: bool,
    ) -> Result<Option<ArxivConnectionGuard<'a>>, String> {
        if is_loopback && !self.apply_on_loopback {
            return Ok(None);
        }
        let conn_guard = self.conn_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut locked_file = self.lock_path.as_deref().and_then(open_and_lock_file);

        // 1. Check /api/query 403 backoff before waiting or hitting the network.
        if is_api_query && self.backoff_ms > 0 {
            let now_clock = clock.now();
            let local_blocked = {
                let st = self.local.lock().unwrap_or_else(|e| e.into_inner());
                st.api_403_until.is_some_and(|until| now_clock < until)
            };
            let file_blocked = locked_file.as_mut().is_some_and(|f| {
                let p = read_state(f);
                p.api_403_until_unix_ms > now_unix_ms()
            });
            if local_blocked || file_blocked {
                return Err(
                    "not sent: arXiv search API recently returned HTTP 403 (backing off); retry later"
                        .to_string(),
                );
            }
        }

        // 2. Enforce finish-to-start >= 3 s spacing (both in-process clock and cross-process file).
        let now_clock = clock.now();
        let local_wait = {
            let st = self.local.lock().unwrap_or_else(|e| e.into_inner());
            st.last_completed
                .map(|done| done.saturating_add(Duration::from_millis(ARXIV_MIN_GAP_MS)).saturating_sub(now_clock))
                .unwrap_or(Duration::ZERO)
        };
        let file_wait = locked_file
            .as_mut()
            .map(|f| {
                let p = read_state(f);
                let eligible = p.last_completed_unix_ms.saturating_add(ARXIV_MIN_GAP_MS);
                Duration::from_millis(eligible.saturating_sub(now_unix_ms()))
            })
            .unwrap_or(Duration::ZERO);
        let wait = local_wait.max(file_wait);
        if !wait.is_zero() {
            clock.sleep(wait);
        }

        Ok(Some(ArxivConnectionGuard {
            etiquette: self,
            clock: Arc::clone(clock),
            _conn_guard: conn_guard,
            file: locked_file,
            recorded_api_403: false,
        }))
    }
}

/// Active single-connection guard held across an arXiv HTTP request + body download.
/// Records response completion timestamp on `Drop`.
pub struct ArxivConnectionGuard<'a> {
    etiquette: &'a ArxivEtiquette,
    clock: Arc<dyn RateClock>,
    _conn_guard: MutexGuard<'a, ()>,
    file: Option<File>,
    recorded_api_403: bool,
}

impl ArxivConnectionGuard<'_> {
    /// Record an HTTP 403 refusal from `/api/query` to trigger backoff for subsequent search queries.
    pub fn record_api_403(&mut self) {
        self.recorded_api_403 = true;
    }
}

impl Drop for ArxivConnectionGuard<'_> {
    fn drop(&mut self) {
        let completed_clock = self.clock.now();
        let backoff = Duration::from_millis(self.etiquette.backoff_ms);
        {
            let mut st = self.etiquette.local.lock().unwrap_or_else(|e| e.into_inner());
            st.last_completed = Some(completed_clock);
            if self.recorded_api_403 && !backoff.is_zero() {
                st.api_403_until = Some(completed_clock.saturating_add(backoff));
            }
        }
        if let Some(ref mut f) = self.file {
            let now_ms = now_unix_ms();
            let mut p = read_state(f);
            p.last_completed_unix_ms = now_ms;
            if self.recorded_api_403 && self.etiquette.backoff_ms > 0 {
                p.api_403_until_unix_ms = now_ms.saturating_add(self.etiquette.backoff_ms);
            }
            write_state(f, &p);
        }
    }
}

fn default_lock_path() -> PathBuf {
    std::env::temp_dir().join("re-search-arxiv-etiquette-v1.lock")
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn open_and_lock_file(path: &Path) -> Option<File> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

fn read_state(file: &mut File) -> PersistedState {
    let mut raw = String::new();
    if file.seek(SeekFrom::Start(0)).is_ok() && file.read_to_string(&mut raw).is_ok() {
        serde_json::from_str(raw.trim()).unwrap_or_default()
    } else {
        PersistedState::default()
    }
}

fn write_state(file: &mut File, state: &PersistedState) {
    if let Ok(bytes) = serde_json::to_vec(state) {
        if file.seek(SeekFrom::Start(0)).is_ok() && file.set_len(0).is_ok() {
            let _ = file.write_all(&bytes);
            let _ = file.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_rate::FakeRateClock;
    use tempfile::TempDir;

    #[test]
    fn finish_to_start_gap_and_api_403_backoff_spare_abs_endpoint() {
        let clock = Arc::new(FakeRateClock::new());
        let dyn_clock: Arc<dyn RateClock> = clock.clone();
        let etiq = ArxivEtiquette::disabled().with_api_403_backoff(Duration::from_secs(60));

        // First /api/query completes 2 s after start; returns 403.
        {
            let mut g = etiq.acquire(&dyn_clock, true, true).unwrap().unwrap();
            clock.advance(Duration::from_secs(2));
            g.record_api_403();
        }
        // Immediate second /api/query is short-circuited by 403 backoff!
        let err = etiq.acquire(&dyn_clock, true, true).err().expect("expected 403 backoff");
        assert!(err.contains("HTTP 403") && err.contains("retry later"), "{err}");

        // /abs/ request (is_api_query = false) is NOT blocked by /api/query backoff, and waits 3 s finish-to-start!
        {
            let _g = etiq.acquire(&dyn_clock, true, false).unwrap().unwrap();
        }
        assert_eq!(clock.total_slept(), Duration::from_secs(3));

        // After 60 s backoff expires, /api/query is permitted again.
        clock.advance(Duration::from_secs(60));
        assert!(etiq.acquire(&dyn_clock, true, true).is_ok());
    }

    #[test]
    fn shared_lock_file_persists_403_backoff_across_gate_instances() {
        let tmp = TempDir::new().unwrap();
        let lock = tmp.path().join("arxiv-etiquette.lock");
        let clock = Arc::new(FakeRateClock::new());
        let dyn_clock: Arc<dyn RateClock> = clock.clone();

        let etiq_a = ArxivEtiquette::disabled()
            .with_lock_path(lock.clone())
            .with_api_403_backoff(Duration::from_secs(30));
        {
            let mut g = etiq_a.acquire(&dyn_clock, true, true).unwrap().unwrap();
            g.record_api_403();
        }

        // Second independent gate (simulating a separate MCP `core.exe` process) sees the persisted 403 backoff!
        let etiq_b = ArxivEtiquette::disabled()
            .with_lock_path(lock)
            .with_api_403_backoff(Duration::from_secs(30));
        let err = etiq_b.acquire(&dyn_clock, true, true).err().expect("second process must observe 403 backoff");
        assert!(err.contains("backing off"), "{err}");
    }
}
