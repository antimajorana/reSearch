//! Cheap per-session summaries for listings (`re-search sessions`): counts, last
//! timestamps and only the events of the kinds a caller asks for, without parsing
//! every payload in the ledger.

use std::collections::BTreeMap;

use rusqlite::params_from_iter;

use crate::{legacy_translate, Event, Ledger, Result};

/// One session's event count, last event time and its events of the requested kinds.
#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub session: String,
    pub event_count: u64,
    pub last_ts_ms: i64,
    /// Events whose kind was requested, in sequence order.
    pub events: Vec<Event>,
}

impl Ledger {
    /// Every session, with only the events whose kind is in `kinds`.
    pub fn session_summaries(&self, kinds: &[&str]) -> Result<Vec<SessionSummary>> {
        let mut stmt = self.conn.prepare("SELECT session, COUNT(*), MAX(ts_ms) FROM event GROUP BY session")?;
        let mut out: BTreeMap<String, SessionSummary> = stmt
            .query_map([], |r| {
                let session: String = r.get(0)?;
                Ok((
                    session.clone(),
                    SessionSummary { session, event_count: r.get::<_, i64>(1)? as u64, last_ts_ms: r.get(2)?, events: Vec::new() },
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        if self.legacy_unchained {
            // Historical kinds are translated in memory, so filter after reading.
            for summary in out.values_mut() {
                summary.events = self.read_session(&summary.session)?;
                summary.events.retain(|e| kinds.contains(&e.kind.as_str()));
            }
        } else if !kinds.is_empty() {
            let marks = vec!["?"; kinds.len()].join(",");
            let mut stmt = self.conn.prepare(&format!(
                "SELECT session, seq, ts_ms, kind, schema_version, payload, prev_hash, event_hash
                 FROM event WHERE kind IN ({marks}) ORDER BY session, seq"
            ))?;
            let rows = stmt.query_map(params_from_iter(kinds.iter()), |r| {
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
            for row in rows {
                let (session, seq, ts_ms, kind, ver, payload, prev_hash, event_hash) = row?;
                let event = Event {
                    session: session.clone(),
                    seq: seq as u64,
                    ts_ms,
                    kind,
                    schema_version: ver as u32,
                    payload: serde_json::from_str(&payload)?,
                    prev_hash,
                    event_hash,
                };
                if let Some(summary) = out.get_mut(&session) {
                    summary.events.push(event);
                }
            }
            for summary in out.values_mut() {
                let events = std::mem::take(&mut summary.events);
                summary.events = legacy_translate::translate_legacy_events(events, false);
            }
        }
        Ok(out.into_values().collect())
    }
}
