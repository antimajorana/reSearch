//! Incremental session projection fold trait and bounded per-session cache (`H3`).

use std::collections::HashMap;
use std::sync::Mutex;

use rusqlite::{params, OptionalExtension};

use crate::{legacy_translate, Event, Ledger, Result};

/// Default maximum number of per-session entries retained by [`ProjectionCache`].
pub const DEFAULT_CACHE_CAPACITY: usize = 256;

/// Pure, deterministic fold over a single session's ordered [`Event`] stream.
///
/// Implementations MUST perform zero I/O and read zero clocks/env state inside [`SessionProjection::apply`].
/// Any non-event runtime context (session metadata, active-turn booleans, filesystem blobs) must be
/// combined *after* retrieving the projection.
pub trait SessionProjection: Clone + Send + Sync + 'static {
    /// Empty initial state (zero events).
    fn empty() -> Self;

    /// Fold one event onto `self`.
    fn apply(&mut self, event: &Event);
}

/// Convenience helper: fold an entire ordered slice using [`SessionProjection`].
pub fn fold_events<P: SessionProjection>(events: &[Event]) -> P {
    let mut state = P::empty();
    for ev in events {
        state.apply(ev);
    }
    state
}

/// Counters tracking cache efficiency and invalidation behavior (useful in tests & diagnostics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectionStats {
    pub hits: u64,
    pub incremental_updates: u64,
    pub rebuilds: u64,
    pub empty_hits: u64,
}

#[derive(Debug, Clone)]
struct CacheEntry<P> {
    last_seq: u64,
    last_event_hash: String,
    last_access_tick: u64,
    state: P,
}

struct CacheInner<P> {
    entries: HashMap<String, CacheEntry<P>>,
    next_tick: u64,
    stats: ProjectionStats,
}

impl<P> Default for CacheInner<P> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            next_tick: 0,
            stats: ProjectionStats::default(),
        }
    }
}

/// Thread-safe, bounded per-session cache for any [`SessionProjection`].
///
/// Validates hash-chain continuity against the backing [`Ledger`] so stale caches on truncation,
/// replacement, or tampered chains rebuild transparently from `seq = 1`. Legacy unchained databases
/// (where `event_hash` is empty) are always rebuilt from `seq = 1`.
pub struct ProjectionCache<P: SessionProjection> {
    capacity: usize,
    inner: Mutex<CacheInner<P>>,
}

impl<P: SessionProjection> Default for ProjectionCache<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: SessionProjection> ProjectionCache<P> {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CACHE_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            inner: Mutex::new(CacheInner::default()),
        }
    }

    pub fn stats(&self) -> ProjectionStats {
        self.inner.lock().expect("projection cache mutex poisoned").stats
    }

    pub fn len(&self) -> usize {
        self.inner.lock().expect("projection cache mutex poisoned").entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn invalidate(&self, session_id: &str) {
        let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
        guard.entries.remove(session_id);
    }

    pub fn clear(&self) {
        let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
        guard.entries.clear();
    }

    /// Return the current projection for `session_id`, reusing cached state when the ledger head
    /// matches and applying only appended events when the hash chain links cleanly.
    pub fn get_or_update(&self, ledger: &Ledger, session_id: &str) -> Result<P> {
        let Some((head_seq, head_hash)) = ledger.session_head(session_id)? else {
            let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
            guard.entries.remove(session_id);
            guard.stats.empty_hits += 1;
            return Ok(P::empty());
        };

        // Fast path: check head match or extract base state for incremental update without holding
        // the cache mutex across SQLite I/O.
        let incremental_base: Option<(u64, String, P)> = if !head_hash.is_empty() {
            let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
            guard.next_tick = guard.next_tick.wrapping_add(1);
            let tick = guard.next_tick;
            enum Action<P> {
                Hit(P),
                Incremental(u64, String, P),
                Rebuild,
            }
            let action = match guard.entries.get_mut(session_id) {
                Some(entry) if !entry.last_event_hash.is_empty() => {
                    if entry.last_seq == head_seq && entry.last_event_hash == head_hash {
                        entry.last_access_tick = tick;
                        Action::Hit(entry.state.clone())
                    } else if head_seq > entry.last_seq {
                        entry.last_access_tick = tick;
                        Action::Incremental(
                            entry.last_seq,
                            entry.last_event_hash.clone(),
                            entry.state.clone(),
                        )
                    } else {
                        Action::Rebuild
                    }
                }
                _ => Action::Rebuild,
            };
            match action {
                Action::Hit(state) => {
                    guard.stats.hits += 1;
                    return Ok(state);
                }
                Action::Incremental(last_seq, last_hash, state) => {
                    Some((last_seq, last_hash, state))
                }
                Action::Rebuild => None,
            }
        } else {
            None
        };

        if let Some((last_seq, last_hash, mut working)) = incremental_base {
            let new_events = ledger.read_session_after(session_id, last_seq)?;
            if is_contiguous_chain(last_seq, &last_hash, &new_events)
                && new_events.last().is_some_and(|ev| ev.seq >= head_seq)
            {
                for ev in &new_events {
                    working.apply(ev);
                }
                let final_ev = new_events.last().expect("non-empty verified chain");
                self.store_entry(
                    session_id,
                    final_ev.seq,
                    final_ev.event_hash.clone(),
                    working.clone(),
                    UpdateKind::Incremental,
                );
                return Ok(working);
            }
        }

        // Full rebuild path (cold cache, truncation, hash mismatch, or legacy unchained).
        let events = ledger.read_session(session_id)?;
        if events.is_empty() {
            let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
            guard.entries.remove(session_id);
            guard.stats.rebuilds += 1;
            return Ok(P::empty());
        }
        let state = fold_events::<P>(&events);
        let final_ev = events.last().expect("non-empty events");
        if !final_ev.event_hash.is_empty() {
            self.store_entry(
                session_id,
                final_ev.seq,
                final_ev.event_hash.clone(),
                state.clone(),
                UpdateKind::Rebuild,
            );
        } else {
            // Legacy unchained tables have empty event_hash; do not cache so truncation/replacement
            // cannot go undetected.
            let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
            guard.entries.remove(session_id);
            guard.stats.rebuilds += 1;
        }
        Ok(state)
    }

    fn store_entry(
        &self,
        session_id: &str,
        last_seq: u64,
        last_event_hash: String,
        state: P,
        kind: UpdateKind,
    ) {
        let mut guard = self.inner.lock().expect("projection cache mutex poisoned");
        match kind {
            UpdateKind::Incremental => guard.stats.incremental_updates += 1,
            UpdateKind::Rebuild => guard.stats.rebuilds += 1,
        }
        if self.capacity == 0 {
            guard.entries.clear();
            return;
        }
        guard.next_tick = guard.next_tick.wrapping_add(1);
        let tick = guard.next_tick;
        let is_new_key = !guard.entries.contains_key(session_id);
        if is_new_key && guard.entries.len() >= self.capacity {
            if let Some(evict_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_access_tick)
                .map(|(k, _)| k.clone())
            {
                guard.entries.remove(&evict_key);
            }
        }
        guard.entries.insert(
            session_id.to_string(),
            CacheEntry {
                last_seq,
                last_event_hash,
                last_access_tick: tick,
                state,
            },
        );
    }
}

#[derive(Clone, Copy)]
enum UpdateKind {
    Incremental,
    Rebuild,
}

fn is_contiguous_chain(expected_prev_seq: u64, expected_prev_hash: &str, events: &[Event]) -> bool {
    let Some(first) = events.first() else {
        return false;
    };
    if first.seq != expected_prev_seq + 1
        || first.prev_hash != expected_prev_hash
        || first.event_hash.is_empty()
    {
        return false;
    }
    let mut prev_seq = first.seq;
    let mut prev_hash = first.event_hash.as_str();
    for ev in &events[1..] {
        if ev.seq != prev_seq + 1 || ev.prev_hash != prev_hash || ev.event_hash.is_empty() {
            return false;
        }
        prev_seq = ev.seq;
        prev_hash = ev.event_hash.as_str();
    }
    true
}

impl Ledger {
    /// Lightweight lookup of the latest `(seq, event_hash)` for `session`, or `None` if empty.
    ///
    /// Legacy unchained ledgers return `Some((seq, String::new()))`.
    pub fn session_head(&self, session: &str) -> Result<Option<(u64, String)>> {
        if self.legacy_unchained {
            let row: Option<i64> = self
                .conn
                .query_row(
                    "SELECT seq FROM event WHERE session = ?1 ORDER BY seq DESC LIMIT 1",
                    params![session],
                    |r| r.get(0),
                )
                .optional()?;
            return Ok(row.and_then(|seq| u64::try_from(seq).ok().map(|s| (s, String::new()))));
        }
        let row: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT seq, event_hash FROM event WHERE session = ?1 ORDER BY seq DESC LIMIT 1",
                params![session],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(seq, hash)| u64::try_from(seq).ok().map(|s| (s, hash))))
    }

    /// Read events for `session` strictly after `after_seq`, ordered ascending by `seq`,
    /// applying the exact same in-memory historical schema translation as [`Ledger::read_session`].
    pub fn read_session_after(&self, session: &str, after_seq: u64) -> Result<Vec<Event>> {
        let Ok(after_i64) = i64::try_from(after_seq) else {
            return Ok(Vec::new());
        };
        let sql = if self.legacy_unchained {
            "SELECT session, seq, ts_ms, kind, schema_version, payload, '', ''
             FROM event WHERE session = ?1 AND seq > ?2 ORDER BY seq ASC"
        } else {
            "SELECT session, seq, ts_ms, kind, schema_version, payload, prev_hash, event_hash
             FROM event WHERE session = ?1 AND seq > ?2 ORDER BY seq ASC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![session, after_i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        let mut raw = Vec::new();
        for row in rows {
            let (session, seq, ts_ms, kind, ver, payload, prev_hash, event_hash) = row?;
            raw.push(Event {
                session,
                seq: seq as u64,
                ts_ms,
                kind,
                schema_version: ver as u32,
                payload: serde_json::from_str(&payload)?,
                prev_hash,
                event_hash,
            });
        }
        Ok(legacy_translate::translate_legacy_events(raw, self.legacy_unchained))
    }
}
